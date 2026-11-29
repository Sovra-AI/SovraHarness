//! Drives one headless Code request through a started runtime's [`Client`]: the same
//! commands and events the Code tab uses, printed as JSON lines.

use std::io::Write;
use std::time::Duration;

use sovra_core::{
    Command, Event,
    code::{
        CodeCommand, CodeEvent, HeadlessRequest, HeadlessStep, PermissionMode, event_session,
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
        let line = headless_line(&CodeEvent::Error(message.to_owned())).unwrap_or_default();
        writeln!(out, "{line}")?;
        out.flush()?;
        Ok(false)
    };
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
    if let Some(Err(problem)) = ready {
        return fail(out, &problem);
    }

    let code = |command: CodeCommand| send(Command::Code(command));
    let setup = |event: &Event, want: fn(&CodeEvent) -> bool| match event {
        Event::Code(CodeEvent::Error(message)) => Some(Err(message.clone())),
        Event::Code(event) if want(event) => Some(Ok(event.clone())),
        _ => None,
    };
    if let Err(message) = code(CodeCommand::Load) {
        return fail(out, &message);
    }
    match wait(&events, SETUP_DEADLINE, |event| {
        setup(event, |event| matches!(event, CodeEvent::Loaded { .. }))
    })
    .await
    {
        Some(Ok(_)) => {}
        Some(Err(message)) => return fail(out, &message),
        None => return fail(out, "Code sessions did not load in time."),
    }
    if let Err(message) = code(CodeCommand::Open {
        folder: request.folder.clone(),
    }) {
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
    if let Some(line) = headless_line(&CodeEvent::Opened(session.clone())) {
        writeln!(out, "{line}")?;
    }
    let id = session.id;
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
        prompt: request.prompt.clone(),
    }) {
        return fail(out, &message);
    }
    let turn = async {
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
            if let Some(line) = headless_line(&event) {
                writeln!(out, "{line}")?;
                out.flush()?;
            }
            match headless_step(&event) {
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
                HeadlessStep::Finish(ok) => return Ok(ok),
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
