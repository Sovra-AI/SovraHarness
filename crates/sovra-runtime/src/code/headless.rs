//! Drives one headless Code request through a started runtime's [`Client`]: the same
//! commands and events the Code tab uses, printed as JSON lines.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sovra_core::{
    Command, Event,
    code::{
        CallKind, CallState, CodeCommand, CodeEvent, HeadlessRequest, HeadlessStep,
        MAX_ATTACHED_FILE_BYTES, PermissionMode, attach_files, continue_session, event_session,
        headless_line, headless_step,
    },
    models::{ModelCommand, ModelEvent},
};

use crate::Client;

/// Loading saved model settings and preparing the chosen model.
const MODEL_DEADLINE: Duration = Duration::from_secs(60);
/// Opening the session list and the project folder.
const SETUP_DEADLINE: Duration = Duration::from_secs(30);
/// One whole request. Long builds and test runs fit; a stuck model does not run forever.
const TURN_DEADLINE: Duration = Duration::from_hours(1);

/// Runs `request`, writing one JSON object per line to `out`. Returns whether the
/// request finished normally; an `Err` is a failure to write the output.
pub fn run_code_headless(
    client: &Client,
    request: &HeadlessRequest,
    out: &mut dyn Write,
) -> std::io::Result<bool> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    runtime.block_on(drive(client, request, out))
}

async fn drive(
    client: &Client,
    request: &HeadlessRequest,
    out: &mut dyn Write,
) -> std::io::Result<bool> {
    let events = client.events();
    let fail = |out: &mut dyn Write, message: &str| -> std::io::Result<bool> {
        let line =
            headless_line(&CodeEvent::Error(message.to_owned()), now_ms()).unwrap_or_default();
        writeln!(out, "{line}")?;
        out.flush()?;
        Ok(false)
    };
    let goal_input = match sovra_core::code::goal::slash_input(&request.prompt)
        .map(sovra_core::code::goal::parse_input)
        .transpose()
    {
        Ok(input) => input,
        Err(message) => return fail(out, &message),
    };
    if goal_input.is_some() && !request.files.is_empty() {
        return fail(
            out,
            "Use file paths in the goal objective so the helper can read them. --file cannot be combined with /goal.",
        );
    }
    let goal_runs = matches!(
        goal_input,
        Some(sovra_core::code::goal::GoalInput::Set(_) | sovra_core::code::goal::GoalInput::Resume)
    );
    let send = |command: Command| client.send(command).map_err(|error| error.to_string());

    // The window normally asks for model settings; without it, this run does.
    if let Err(message) = send(Command::Models(ModelCommand::Load)) {
        return fail(out, &message);
    }
    let ready = wait(&events, MODEL_DEADLINE, |event| match event {
        Event::Models(ModelEvent::ActiveModelStatus { problem }) => {
            Some(problem.clone().map_or(Ok(()), Err))
        }
        Event::Models(ModelEvent::Error(message)) => Some(Err(message.clone())),
        _ => None,
    })
    .await;
    // No chosen model: the request still runs and reports the model problem itself.
    if let Some(Err(problem)) = ready
        && (goal_input.is_none() || goal_runs)
    {
        return fail(out, &problem);
    }

    let code = |command: CodeCommand| send(Command::Code(command));
    let setup = |event: &Event, want: fn(&CodeEvent) -> bool| match event {
        Event::Code(CodeEvent::Error(message)) => Some(Err(message.clone())),
        Event::Code(event) if want(event) => Some(Ok(event.clone())),
        _ => None,
    };
    // The files travel with the request, so a missing one fails before anything opens.
    let prompt = match attached_prompt(request) {
        Ok(prompt) => prompt,
        Err(message) => return fail(out, &message),
    };
    if let Err(message) = code(CodeCommand::Load) {
        return fail(out, &message);
    }
    let sessions = match wait(&events, SETUP_DEADLINE, |event| {
        setup(event, |event| matches!(event, CodeEvent::Loaded { .. }))
    })
    .await
    {
        Some(Ok(CodeEvent::Loaded { sessions, .. })) => sessions,
        Some(Ok(_)) => Vec::new(),
        Some(Err(message)) => return fail(out, &message),
        None => return fail(out, "Code sessions did not load in time."),
    };
    // `--continue` resumes the folder's latest session; sessions store the folder's
    // canonical path, so the request's spelling is canonicalized to match.
    let resume = request.continue_last.then(|| {
        let canonical = std::fs::canonicalize(&request.folder).map_or_else(
            |_| request.folder.clone(),
            |p| p.to_string_lossy().into_owned(),
        );
        continue_session(&sessions, &canonical).map(|session| session.id.clone())
    });
    let resume = match &request.session {
        Some(wanted) => match sessions.iter().find(|session| session.id == *wanted) {
            Some(session) => Some(Some(session.id.clone())),
            None => return fail(out, &format!("There is no Code session {wanted}.")),
        },
        None => resume,
    };
    let open = match resume.flatten() {
        Some(session_id) => CodeCommand::Resume { session_id },
        None => CodeCommand::Open {
            folder: request.folder.clone(),
        },
    };
    if let Err(message) = code(open) {
        return fail(out, &message);
    }
    let session = match wait(&events, SETUP_DEADLINE, |event| {
        setup(event, |event| matches!(event, CodeEvent::Opened(_)))
    })
    .await
    {
        Some(Ok(CodeEvent::Opened(session))) => session,
        Some(Err(message)) => return fail(out, &message),
        _ => return fail(out, "The project folder did not open in time."),
    };
    // `--fork` runs in a copy, which opens as a new session.
    let session = if request.fork {
        if let Err(message) = code(CodeCommand::Fork {
            session_id: session.id.clone(),
            entry: None,
        }) {
            return fail(out, &message);
        }
        match wait(&events, SETUP_DEADLINE, |event| {
            setup(event, |event| matches!(event, CodeEvent::Opened(_)))
        })
        .await
        {
            Some(Ok(CodeEvent::Opened(copy))) => copy,
            Some(Err(message)) => return fail(out, &message),
            _ => return fail(out, "The copy of the session did not open in time."),
        }
    } else {
        session
    };
    if let Some(line) = headless_line(&CodeEvent::Opened(session.clone()), now_ms()) {
        writeln!(out, "{line}")?;
    }
    let id = session.id;
    if let Some(title) = &request.title
        && let Err(message) = code(CodeCommand::Rename {
            session_id: id.clone(),
            title: title.clone(),
        })
    {
        return fail(out, &message);
    }
    if (request.agent.is_some() || request.model.is_some())
        && let Err(message) = code(CodeCommand::ChooseNext {
            session_id: id.clone(),
            agent: request.agent.clone(),
            model: request.model.clone(),
        })
    {
        return fail(out, &message);
    }
    if request.mode != PermissionMode::Manual {
        if let Err(message) = code(CodeCommand::SetMode {
            session_id: id.clone(),
            mode: request.mode,
        }) {
            return fail(out, &message);
        }
        let changed = wait(&events, SETUP_DEADLINE, |event| match event {
            Event::Code(CodeEvent::ModeChanged { session_id, .. }) if *session_id == id => {
                Some(Ok(()))
            }
            Event::Code(CodeEvent::Error(message)) => Some(Err(message.clone())),
            _ => None,
        })
        .await;
        match changed {
            Some(Ok(())) => {}
            Some(Err(message)) => return fail(out, &message),
            None => return fail(out, "The permission mode did not change in time."),
        }
    }

    if let Err(message) = code(CodeCommand::Send {
        session_id: id.clone(),
        prompt,
    }) {
        return fail(out, &message);
    }
    let turn = async {
        let mut goal_accepted = false;
        let mut background = HashSet::new();
        let mut failed_commands = HashSet::new();
        loop {
            let Ok(event) = events.recv().await else {
                return fail(out, "Sovra stopped before the request finished.");
            };
            let Event::Code(event) = event else {
                continue;
            };
            let ours = event_session(&event).is_none_or(|session| session == id);
            if !ours {
                continue;
            }
            if let CodeEvent::Call { call, .. } = &event
                && call.kind == CallKind::Command
            {
                match call.state {
                    CallState::Background => {
                        background.insert(call.call_id.clone());
                    }
                    CallState::Failed => {
                        failed_commands.insert(call.call_id.clone());
                    }
                    CallState::Asking
                    | CallState::Running
                    | CallState::Done
                    | CallState::Declined
                    | CallState::Refused => {}
                }
            }
            if let Some(line) = headless_line(&event, now_ms()) {
                writeln!(out, "{line}")?;
                out.flush()?;
            }
            if goal_input.is_some() {
                match &event {
                    CodeEvent::GoalAccepted { .. } => {
                        if !goal_runs {
                            return Ok(true);
                        }
                        goal_accepted = true;
                    }
                    CodeEvent::GoalChanged {
                        goal: Some(goal), ..
                    } if goal_runs && goal_accepted => match goal.status {
                        sovra_core::code::goal::GoalStatus::Complete => return Ok(true),
                        sovra_core::code::goal::GoalStatus::Paused => return Ok(false),
                        sovra_core::code::goal::GoalStatus::Active => {}
                    },
                    // A goal can have many worker turns before it settles.
                    CodeEvent::TurnEnded { error: None, .. } if goal_runs => continue,
                    _ => {}
                }
            }
            match headless_step(&event, request.auto) {
                HeadlessStep::Continue => {}
                HeadlessStep::Answer { call_id, answer } => {
                    if let Err(message) = code(CodeCommand::Answer {
                        session_id: id.clone(),
                        call_id,
                        answer,
                    }) {
                        return fail(out, &message);
                    }
                }
                HeadlessStep::AnswerQuestion { call_id, reply } => {
                    if let Err(message) = code(CodeCommand::AnswerQuestion {
                        session_id: id.clone(),
                        call_id,
                        reply,
                    }) {
                        return fail(out, &message);
                    }
                }
                HeadlessStep::Finish(ok) => {
                    if ok && !background.is_disjoint(&failed_commands) {
                        return fail(
                            out,
                            "A background command failed. Its output is included above.",
                        );
                    }
                    return Ok(ok);
                }
            }
        }
    };
    if let Ok(result) = tokio::time::timeout(TURN_DEADLINE, turn).await {
        result
    } else {
        let _ = code(CodeCommand::Stop { session_id: id });
        fail(out, "The request took longer than an hour and was stopped.")
    }
}

/// Milliseconds since the Unix epoch, as `opencode run --format json` stamps lines.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The request with its `--file` texts attached. Paths are taken relative to the
/// project folder; a folder, special file, file over the limit or non-UTF-8 file fails.
fn attached_prompt(request: &HeadlessRequest) -> Result<String, String> {
    let mut files = Vec::with_capacity(request.files.len());
    for file in &request.files {
        let path = Path::new(&request.folder).join(file);
        let metadata = std::fs::metadata(&path)
            .map_err(|_| format!("Cannot attach {file}: it doesn't exist."))?;
        if !metadata.is_file() || metadata.len() > MAX_ATTACHED_FILE_BYTES {
            return Err(format!(
                "Cannot attach a directory, special file, or file larger than 10 MiB: {file}"
            ));
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|_| format!("Cannot attach {file}: it isn't UTF-8 text."))?;
        let name = path
            .file_name()
            .map_or_else(|| file.clone(), |name| name.to_string_lossy().into_owned());
        files.push((name, text));
    }
    attach_files(&request.prompt, &files)
}

/// The first answer `pick` gives within `deadline`, or `None` on timeout or shutdown.
async fn wait<T>(
    events: &async_channel::Receiver<Event>,
    deadline: Duration,
    mut pick: impl FnMut(&Event) -> Option<T>,
) -> Option<T> {
    tokio::time::timeout(deadline, async {
        while let Ok(event) = events.recv().await {
            if let Some(found) = pick(&event) {
                return Some(found);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests;
