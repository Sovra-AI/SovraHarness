//! Headless Code runs for scripts and CI: `sovra --code-headless --folder <dir>
//! --prompt <text> [--mode <mode>] [--auto] [--continue | --session <id>] [--fork]
//! [--model <provider/model>] [--agent <name>] [--title <text>] [--file <path>]…`. Pure rules
//! only: argument parsing, the JSON line each event becomes (the shape `opencode run
//! --format json` prints: `type`, `timestamp`, `sessionID` and a `part`), and what the
//! driver does next. Nobody can answer an approval card in a headless run, so every card
//! is declined unless `--auto` says to allow whatever the rules don't refuse.

use std::fmt::Write as _;

use serde_json::{Value, json};

use super::{
    CallKind, CallState, CodeAnswer, CodeEvent, CodeSessionSummary, MAX_PROMPT_BYTES,
    PermissionMode,
};

/// The first argument that selects a headless run.
pub const HEADLESS_FLAG: &str = "--code-headless";

/// Most bytes one `--file` attachment may have, as `opencode run --file` bounds it.
pub const MAX_ATTACHED_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// Printed for `--help` and after a usage error.
pub const HEADLESS_USAGE: &str = "Usage: sovra --code-headless --folder <dir> --prompt <text> \
[--mode manual|accept-edits|plan|auto] [--auto] [--continue | -s <session>] [--fork] \
[-m <provider/model[#variant]>] [--agent <name>] [--title <text>] [--file <path>]...\n\
Runs one Code request without a window and prints one JSON object per line \
(text, reasoning, tool_use, step_start, step_finish, todos, committed, error), each with \
a timestamp and sessionID, the way `opencode run --format json` does. \
Approval requests are declined unless --auto allows what no rule refuses. \
--continue resumes the folder's latest session and -s a given one; --fork runs in a copy of it. \
-m and --agent choose the model and agent for this request; --title names the session. \
--file attaches a text file to the request. \
Exits 0 when the request finishes, 1 when it fails, 2 on a usage error.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessRequest {
    pub folder: String,
    pub prompt: String,
    pub mode: PermissionMode,
    /// Allow every approval card instead of declining it (`opencode run --auto`).
    pub auto: bool,
    /// Resume the folder's most recent session instead of opening a new one.
    pub continue_last: bool,
    /// Text files whose contents join the request, in order.
    pub files: Vec<String>,
    /// Resume this session (`opencode run --session`).
    pub session: Option<String>,
    /// Run in a copy of the resumed session instead of the session itself.
    pub fork: bool,
    /// `provider/model#variant` for this request.
    pub model: Option<String>,
    /// The agent this request runs as.
    pub agent: Option<String>,
    /// A name for the session.
    pub title: Option<String>,
}

impl HeadlessRequest {
    /// Parses the arguments after [`HEADLESS_FLAG`].
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Self, String> {
        let mut folder = None;
        let mut prompt = None;
        let mut mode = PermissionMode::Manual;
        let mut auto = false;
        let mut continue_last = false;
        let mut files = Vec::new();
        let (mut session, mut fork, mut model, mut agent, mut title) =
            (None, false, None, None, None);
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value."));
            match flag.as_str() {
                "--folder" => folder = Some(value()?),
                "--prompt" => prompt = Some(value()?),
                "--mode" => mode = parse_mode(&value()?)?,
                "--auto" => auto = true,
                "--continue" | "-c" => continue_last = true,
                "--session" | "-s" => session = Some(value()?),
                "--fork" => fork = true,
                "--model" | "-m" => {
                    let reference = value()?;
                    if !reference.contains('/') {
                        return Err("--model must look like provider/model.".into());
                    }
                    model = Some(reference);
                }
                "--agent" => {
                    let id = value()?;
                    if !super::agent_registry::valid_agent_id(&id) {
                        return Err(format!("--agent {id:?} isn't an agent name."));
                    }
                    agent = Some(id.trim().to_owned());
                }
                "--title" => {
                    let text = value()?;
                    title = Some(
                        super::normalize_session_title(&text)
                            .ok_or("--title must be one line of up to 200 characters.")?,
                    );
                }
                "--file" => {
                    let file = value()?;
                    if file.trim().is_empty() {
                        return Err("--file needs a path.".into());
                    }
                    files.push(file);
                }
                other => return Err(format!("Unknown option {other}.")),
            }
        }
        let folder = folder
            .filter(|folder| !folder.trim().is_empty())
            .ok_or("--folder is required.")?;
        let prompt = prompt
            .map(|prompt| prompt.trim().to_owned())
            .filter(|prompt| !prompt.is_empty())
            .ok_or("--prompt is required.")?;
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err("--prompt is too long.".into());
        }
        if continue_last && session.is_some() {
            return Err("Use --continue or --session, not both.".into());
        }
        if fork && !continue_last && session.is_none() {
            return Err("--fork needs --continue or --session to say what to copy.".into());
        }
        Ok(Self {
            folder,
            prompt,
            mode,
            auto,
            continue_last,
            files,
            session,
            fork,
            model,
            agent,
            title,
        })
    }
}

/// Bypass is not accepted: it needs the OS sandbox, which a headless run can't confirm
/// the developer meant to rely on.
fn parse_mode(value: &str) -> Result<PermissionMode, String> {
    match value {
        "manual" => Ok(PermissionMode::Manual),
        "accept-edits" => Ok(PermissionMode::AcceptEdits),
        "plan" => Ok(PermissionMode::Plan),
        "auto" => Ok(PermissionMode::Auto),
        other => Err(format!(
            "Unknown mode {other}. Use manual, accept-edits, plan or auto."
        )),
    }
}

/// The request text with each `--file` appended the way `opencode run` appends it:
/// `<file name="…">` blocks after the prompt, separated by blank lines. The whole
/// message is still bounded by [`MAX_PROMPT_BYTES`].
pub fn attach_files(prompt: &str, files: &[(String, String)]) -> Result<String, String> {
    let mut message = prompt.to_owned();
    for (name, text) in files {
        let _ = write!(message, "\n\n<file name=\"{name}\">\n{text}\n</file>");
    }
    if message.len() > MAX_PROMPT_BYTES {
        return Err(format!(
            "The request with its files is longer than {MAX_PROMPT_BYTES} bytes."
        ));
    }
    Ok(message)
}

/// The session `--continue` resumes: the most recent one (archived or not) whose
/// project folder is `folder`. Sessions are listed newest first.
pub fn continue_session<'a>(
    sessions: &'a [CodeSessionSummary],
    folder: &str,
) -> Option<&'a CodeSessionSummary> {
    sessions.iter().find(|session| session.folder == folder)
}

/// What the headless driver does after an event for its session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadlessStep {
    Continue,
    /// Answer this approval card.
    Answer {
        call_id: String,
        answer: CodeAnswer,
    },
    /// Answer this question card.
    AnswerQuestion {
        call_id: String,
        reply: super::question::QuestionReply,
    },
    /// The run is over; `true` when the request finished normally.
    Finish(bool),
}

/// What a headless run says when the helper asks a question and no one is there.
const NO_ONE_TO_ASK: &str = "No one is available to answer questions in this run. \
    Continue with your best judgement, or stop and say what you need decided.";

/// The next step after `event`, which belongs to the headless session. With `auto`,
/// cards are allowed (rules that refuse never produce a card); otherwise declined.
pub fn headless_step(event: &CodeEvent, auto: bool) -> HeadlessStep {
    match event {
        CodeEvent::Call { call, .. } if call.state == CallState::Asking => HeadlessStep::Answer {
            call_id: call.call_id.clone(),
            answer: if auto {
                CodeAnswer::Allow
            } else {
                CodeAnswer::Decline
            },
        },
        // With `auto`, each question takes its first option, which `OpenCode` asks
        // the helper to make the recommended one.
        CodeEvent::Question {
            call_id,
            questions: Some(questions),
            ..
        } => HeadlessStep::AnswerQuestion {
            call_id: call_id.clone(),
            reply: if auto {
                super::question::QuestionReply::Answered(
                    questions
                        .iter()
                        .map(|question| {
                            question
                                .options
                                .first()
                                .map(|option| vec![option.label.clone()])
                                .unwrap_or_default()
                        })
                        .collect(),
                )
            } else {
                super::question::QuestionReply::Dismissed {
                    note: Some(NO_ONE_TO_ASK.to_owned()),
                }
            },
        },
        CodeEvent::TurnEnded { error: Some(_), .. } | CodeEvent::Error(_) => {
            HeadlessStep::Finish(false)
        }
        CodeEvent::SessionIdle { .. } => HeadlessStep::Finish(true),
        _ => HeadlessStep::Continue,
    }
}

/// The JSON line printed for `event` at `timestamp` (milliseconds since the Unix
/// epoch), or `None` for events a script has no use for. Shapes follow `opencode run
/// --format json`: every line has `type`, `timestamp` and `sessionID`; text, reasoning,
/// tool and step lines carry a `part`. A tool call is printed once, when it settles.
pub fn headless_line(event: &CodeEvent, timestamp: u64) -> Option<String> {
    let session_id = event_session(event);
    let (kind, body): (&str, Value) = match event {
        CodeEvent::GoalChanged { goal, .. } => ("goal", json!({ "goal": goal })),
        CodeEvent::Opened(session) => (
            "session",
            json!({ "folder": session.folder, "title": session.title }),
        ),
        CodeEvent::TurnStarted { prompt, .. } => (
            "step_start",
            json!({ "part": { "type": "step-start", "prompt": prompt } }),
        ),
        CodeEvent::Delta { thinking, text, .. } => {
            let kind = if *thinking { "reasoning" } else { "text" };
            (kind, json!({ "part": { "type": kind, "text": text } }))
        }
        CodeEvent::Call { call, .. } => {
            if !call.state.settled() {
                return None;
            }
            let mut state = json!({
                "status": if call.state == CallState::Done { "completed" } else { "error" },
                "input": { "summary": call.summary },
                "metadata": { "kind": kind_name(call.kind), "state": state_name(call.state) },
            });
            if call.state == CallState::Done {
                state["output"] = json!(call.output);
            } else {
                let error = call
                    .note
                    .clone()
                    .unwrap_or_else(|| format!("The call was {}.", state_name(call.state)));
                state["error"] = json!(error);
                if !call.output.is_empty() {
                    state["output"] = json!(call.output);
                }
            }
            if let Some(note) = &call.note {
                state["metadata"]["note"] = json!(note);
            }
            let summary = |change: &crate::code::FileChange| {
                json!({
                    "path": change.path,
                    "created": change.created,
                    "added": change.added,
                    "removed": change.removed,
                })
            };
            if let Some(change) = &call.change {
                state["metadata"]["change"] = summary(change);
            }
            if !call.more_changes.is_empty() {
                state["metadata"]["moreChanges"] =
                    call.more_changes.iter().map(summary).collect::<Value>();
            }
            (
                "tool_use",
                json!({ "part": {
                    "type": "tool",
                    "id": call.call_id,
                    "tool": kind_name(call.kind),
                    "state": state,
                } }),
            )
        }
        CodeEvent::Todos { items, .. } => ("todos", json!({ "items": items })),
        CodeEvent::Preparing { .. } => ("preparing", json!({})),
        CodeEvent::TurnEnded {
            error, undoable, ..
        } => (
            "step_finish",
            json!({ "part": {
                "type": "step-finish",
                "reason": if error.is_some() { "error" } else { "stop" },
                "ok": error.is_none(),
                "error": error,
                "undoable": undoable,
            } }),
        ),
        CodeEvent::Committed { commit, .. } => ("committed", json!({ "commit": commit })),
        // Retries print as `opencode run`'s `retry` lines; other notes as `notice`.
        CodeEvent::Notice { text, .. } => (
            if text.starts_with("Attempt ") {
                "retry"
            } else {
                "notice"
            },
            json!({ "message": text }),
        ),
        CodeEvent::CompactionStarted { .. } => (
            "notice",
            json!({ "message": "Summarising older messages…" }),
        ),
        CodeEvent::ContinuationStarted { .. } => (
            "notice",
            json!({ "message": "Continuing after a background command finished…" }),
        ),
        CodeEvent::SessionIdle { .. } => ("session_idle", json!({})),
        CodeEvent::GitFailed { message, .. } => (
            "error",
            json!({ "error": { "type": "git", "message": message } }),
        ),
        CodeEvent::Error(message) => (
            "error",
            json!({ "error": { "type": "unknown", "message": message } }),
        ),
        _ => return None,
    };
    let mut line = json!({
        "type": kind,
        "timestamp": timestamp,
        "sessionID": session_id,
    });
    if let (Value::Object(line), Value::Object(body)) = (&mut line, body) {
        line.extend(body);
    }
    Some(line.to_string())
}

/// The session an event belongs to, when it names one.
pub fn event_session(event: &CodeEvent) -> Option<&str> {
    match event {
        CodeEvent::Opened(session) => Some(&session.id),
        CodeEvent::Seen { session_id }
        | CodeEvent::Unfinished { session_id, .. }
        | CodeEvent::Leftovers { session_id, .. }
        | CodeEvent::BroughtIn { session_id, .. }
        | CodeEvent::NotBroughtIn { session_id, .. }
        | CodeEvent::CopyBehind { session_id, .. }
        | CodeEvent::CopyWorkStarted { session_id }
        | CodeEvent::ProjectChangesSaved { session_id, .. }
        | CodeEvent::CopyChanges { session_id, .. }
        | CodeEvent::ConversationRestored { session_id, .. }
        | CodeEvent::Peeked { session_id, .. }
        | CodeEvent::Renamed { session_id, .. }
        | CodeEvent::GoalChanged { session_id, .. }
        | CodeEvent::GoalAccepted { session_id, .. }
        | CodeEvent::InstructionsLoaded { session_id, .. }
        | CodeEvent::ModeChanged { session_id, .. }
        | CodeEvent::LanguageChanged { session_id, .. }
        | CodeEvent::ThinkingChanged { session_id, .. }
        | CodeEvent::ModelChanged { session_id, .. }
        | CodeEvent::ModelInUse { session_id, .. }
        | CodeEvent::EngineChanged { session_id, .. }
        | CodeEvent::AgentChanged { session_id, .. }
        | CodeEvent::Redone { session_id, .. }
        | CodeEvent::Attached { session_id, .. }
        | CodeEvent::Reviewed { session_id, .. }
        | CodeEvent::Changes { session_id, .. }
        | CodeEvent::ChangesUnread { session_id }
        | CodeEvent::Shipping { session_id, .. }
        | CodeEvent::SuggestedServices { session_id, .. }
        | CodeEvent::Console { session_id, .. }
        | CodeEvent::LiveOutput { session_id, .. }
        | CodeEvent::RedoAvailable { session_id, .. }
        | CodeEvent::AgentsListed { session_id, .. }
        | CodeEvent::EngineOptions { session_id, .. }
        | CodeEvent::ChoicesHeld { session_id, .. }
        | CodeEvent::DraftSaved { session_id, .. }
        | CodeEvent::DraftFailed { session_id, .. }
        | CodeEvent::Archived { session_id }
        | CodeEvent::TurnStarted { session_id, .. }
        | CodeEvent::CompactionStarted { session_id }
        | CodeEvent::ContinuationStarted { session_id }
        | CodeEvent::SessionIdle { session_id }
        | CodeEvent::Inbox { session_id, .. }
        | CodeEvent::Usage { session_id, .. }
        | CodeEvent::Steered { session_id, .. }
        | CodeEvent::Delta { session_id, .. }
        | CodeEvent::Preparing { session_id }
        | CodeEvent::Call { session_id, .. }
        | CodeEvent::Todos { session_id, .. }
        | CodeEvent::TurnEnded { session_id, .. }
        | CodeEvent::Undone { session_id, .. }
        | CodeEvent::DeviceChanged { session_id, .. }
        | CodeEvent::Git { session_id, .. }
        | CodeEvent::Committed { session_id, .. }
        | CodeEvent::GitFailed { session_id, .. }
        | CodeEvent::ApprovalSaved { session_id, .. }
        | CodeEvent::ApprovalsCleared { session_id }
        | CodeEvent::SlashCommandsLoaded { session_id, .. }
        | CodeEvent::Question { session_id, .. }
        | CodeEvent::Folder { session_id, .. }
        | CodeEvent::FileOpened { session_id, .. }
        | CodeEvent::FileSaved { session_id, .. }
        | CodeEvent::FileClosed { session_id, .. }
        | CodeEvent::FilesFound { session_id, .. }
        | CodeEvent::FileFailed { session_id, .. }
        | CodeEvent::Notice { session_id, .. } => Some(session_id),
        CodeEvent::Loaded { .. }
        | CodeEvent::Integration(_)
        | CodeEvent::TerminalAgents(_)
        | CodeEvent::GitMap(_)
        | CodeEvent::SubagentCounts(_)
        | CodeEvent::Projects(_)
        | CodeEvent::FolderMissing { .. }
        | CodeEvent::FolderSuggested { .. }
        | CodeEvent::BoardAccess { .. }
        | CodeEvent::EnginesFound { .. }
        | CodeEvent::UnusedSettings { .. }
        | CodeEvent::EngineInstall { .. }
        | CodeEvent::EngineSignIn { .. }
        | CodeEvent::AgentFolderMissing { .. }
        | CodeEvent::StartingPointNeeded { .. }
        | CodeEvent::CopyNotPossible { .. }
        | CodeEvent::StartingPointSaved { .. }
        | CodeEvent::AgentNotStarted { .. }
        | CodeEvent::AgentsTold { .. }
        | CodeEvent::AskedByPhone
        | CodeEvent::OpenedByPhone { .. }
        | CodeEvent::PullRequests { .. }
        | CodeEvent::Error(_) => None,
    }
}

fn kind_name(kind: CallKind) -> &'static str {
    match kind {
        // Keep the existing command-line event contract for delegated tools.
        CallKind::Look | CallKind::Subagent => "look",
        CallKind::Change => "change",
        CallKind::Command => "command",
        CallKind::Todos => "todos",
        CallKind::Service => "service",
    }
}

fn state_name(state: CallState) -> &'static str {
    match state {
        CallState::Asking => "asking",
        CallState::Running => "running",
        CallState::Background => "background",
        CallState::Done => "done",
        CallState::Declined => "declined",
        CallState::Refused => "refused",
        CallState::Failed => "failed",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_session_model_agent_and_title_flags_parse() {
        let request = HeadlessRequest::parse(
            [
                "--folder",
                "/w",
                "--prompt",
                "Hi",
                "-s",
                "abc",
                "--fork",
                "-m",
                "anthropic/claude#high",
                "--agent",
                "reviewer",
                "--title",
                "Night run",
            ]
            .map(str::to_owned),
        )
        .expect("valid");
        assert_eq!(request.session.as_deref(), Some("abc"));
        assert!(request.fork);
        assert_eq!(request.model.as_deref(), Some("anthropic/claude#high"));
        assert_eq!(request.agent.as_deref(), Some("reviewer"));
        assert_eq!(request.title.as_deref(), Some("Night run"));
        let parse =
            |args: &[&str]| HeadlessRequest::parse(args.iter().map(|arg| (*arg).to_owned()));
        assert!(parse(&["--folder", "/w", "--prompt", "Hi", "--fork"]).is_err());
        assert!(parse(&["--folder", "/w", "--prompt", "Hi", "-c", "-s", "x"]).is_err());
        assert!(parse(&["--folder", "/w", "--prompt", "Hi", "-m", "claude"]).is_err());
        assert!(parse(&["--folder", "/w", "--prompt", "Hi", "--agent", "two words"]).is_err());
        assert!(parse(&["--folder", "/w", "--prompt", "Hi", "-c", "--fork"]).is_ok());
    }

    use super::*;
    use crate::code::{CodeCall, FileChange};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn arguments_need_a_folder_and_prompt_and_accept_safe_modes() {
        let request = HeadlessRequest::parse(args(&[
            "--folder",
            "/p",
            "--prompt",
            " Run the tests ",
            "--mode",
            "accept-edits",
        ]))
        .expect("valid");
        assert_eq!(request.folder, "/p");
        assert_eq!(request.prompt, "Run the tests");
        assert_eq!(request.mode, PermissionMode::AcceptEdits);
        assert!(!request.auto && !request.continue_last && request.files.is_empty());
        let default = HeadlessRequest::parse(args(&["--folder", "/p", "--prompt", "x"]));
        assert_eq!(default.map(|r| r.mode), Ok(PermissionMode::Manual));

        for bad in [
            &["--prompt", "x"][..],
            &["--folder", "/p"],
            &["--folder", "/p", "--prompt", "   "],
            &["--folder", "/p", "--prompt", "x", "--mode", "bypass"],
            &["--folder", "/p", "--prompt", "x", "--verbose"],
            &["--folder", "/p", "--prompt", "x", "--file", " "],
            &["--folder", "/p", "--prompt", "x", "--file"],
            &["--folder"],
        ] {
            assert!(HeadlessRequest::parse(args(bad)).is_err(), "{bad:?}");
        }
        let long = "x".repeat(MAX_PROMPT_BYTES + 1);
        assert!(HeadlessRequest::parse(args(&["--folder", "/p", "--prompt", &long])).is_err());
    }

    #[test]
    fn auto_continue_and_files_are_parsed_like_opencode_run() {
        let request = HeadlessRequest::parse(args(&[
            "--folder",
            "/p",
            "--auto",
            "--file",
            "notes.md",
            "--continue",
            "--prompt",
            "Do it",
            "--file",
            "spec/api.md",
        ]))
        .expect("valid");
        assert!(request.auto && request.continue_last);
        assert_eq!(request.files, ["notes.md", "spec/api.md"]);
        assert_eq!(
            attach_files("Do it", &[("notes.md".into(), "a\nb".into())]).unwrap(),
            "Do it\n\n<file name=\"notes.md\">\na\nb\n</file>"
        );
        let big = "x".repeat(MAX_PROMPT_BYTES);
        assert!(attach_files("Do it", &[("big.txt".into(), big)]).is_err());
    }

    #[test]
    fn continue_picks_the_folders_latest_session() {
        let session = |id: &str, folder: &str, archived: bool| CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            thinking: crate::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            id: id.into(),
            title: id.into(),
            folder: folder.into(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
        };
        let sessions = [
            session("newest-other", "/other", false),
            session("latest", "/p", true),
            session("older", "/p", false),
        ];
        assert_eq!(
            continue_session(&sessions, "/p").map(|s| &*s.id),
            Some("latest")
        );
        assert_eq!(continue_session(&sessions, "/none"), None);
    }

    fn call(state: CallState, output: &str) -> CodeEvent {
        CodeEvent::Call {
            session_id: "s".into(),
            call: CodeCall {
                request: None,
                more_changes: Vec::new(),
                call_id: "c1".into(),
                kind: CallKind::Change,
                summary: "Edit src/lib.rs".into(),
                state,
                note: None,
                output: output.into(),
                change: Some(FileChange::between("src/lib.rs", Some("a\n"), "b\n")),
            },
        }
    }

    #[test]
    fn approvals_are_declined_unless_auto_and_the_turn_end_decides_the_exit() {
        assert_eq!(
            headless_step(&call(CallState::Asking, ""), false),
            HeadlessStep::Answer {
                call_id: "c1".into(),
                answer: CodeAnswer::Decline
            }
        );
        assert_eq!(
            headless_step(&call(CallState::Asking, ""), true),
            HeadlessStep::Answer {
                call_id: "c1".into(),
                answer: CodeAnswer::Allow
            }
        );
        assert_eq!(
            headless_step(&call(CallState::Done, ""), false),
            HeadlessStep::Continue
        );
        let ended = |error: Option<&str>| CodeEvent::TurnEnded {
            session_id: "s".into(),
            error: error.map(str::to_owned),
            undoable: false,
        };
        assert_eq!(headless_step(&ended(None), false), HeadlessStep::Continue);
        assert_eq!(
            headless_step(
                &CodeEvent::SessionIdle {
                    session_id: "s".into()
                },
                false
            ),
            HeadlessStep::Finish(true)
        );
        assert_eq!(
            headless_step(&ended(Some("Model failed")), true),
            HeadlessStep::Finish(false)
        );
        assert_eq!(
            headless_step(&CodeEvent::Error("No storage".into()), false),
            HeadlessStep::Finish(false)
        );
    }

    fn line(event: &CodeEvent) -> Option<Value> {
        headless_line(event, 1_700_000_000_000)
            .map(|line| serde_json::from_str(&line).expect("json"))
    }

    #[test]
    fn lines_follow_opencodes_json_shapes() {
        // A tool call is printed once it settles, as OpenCode prints tool_use.
        assert!(line(&call(CallState::Running, "partial")).is_none());
        assert!(line(&call(CallState::Asking, "")).is_none());
        let done = line(&call(CallState::Done, "ok")).expect("line");
        assert_eq!(done["type"], "tool_use");
        assert_eq!(done["timestamp"], 1_700_000_000_000_u64);
        assert_eq!(done["sessionID"], "s");
        assert_eq!(done["part"]["type"], "tool");
        assert_eq!(done["part"]["tool"], "change");
        assert_eq!(done["part"]["state"]["status"], "completed");
        assert_eq!(done["part"]["state"]["output"], "ok");
        assert_eq!(done["part"]["state"]["metadata"]["change"]["added"], 1);
        let declined = line(&call(CallState::Declined, "")).expect("line");
        assert_eq!(declined["part"]["state"]["status"], "error");
        assert_eq!(declined["part"]["state"]["error"], "The call was declined.");

        let text = line(&CodeEvent::Delta {
            session_id: "s".into(),
            thinking: false,
            text: "line\nwith \"quotes\"".into(),
        })
        .expect("line");
        assert_eq!(text["type"], "text");
        assert_eq!(text["part"]["text"], "line\nwith \"quotes\"");
        let reasoning = line(&CodeEvent::Delta {
            session_id: "s".into(),
            thinking: true,
            text: "hmm".into(),
        })
        .expect("line");
        assert_eq!(reasoning["type"], "reasoning");
        assert_eq!(reasoning["part"]["type"], "reasoning");

        let started = line(&CodeEvent::TurnStarted {
            session_id: "s".into(),
            prompt: "Do it".into(),
        })
        .expect("line");
        assert_eq!(started["type"], "step_start");
        assert_eq!(started["part"]["type"], "step-start");
        let finished = line(&CodeEvent::TurnEnded {
            session_id: "s".into(),
            error: None,
            undoable: true,
        })
        .expect("line");
        assert_eq!(finished["type"], "step_finish");
        assert_eq!(finished["part"]["reason"], "stop");
        assert_eq!(
            (
                finished["part"]["ok"].clone(),
                finished["part"]["undoable"].clone()
            ),
            (json!(true), json!(true))
        );
        let error = line(&CodeEvent::Error("No storage".into())).expect("line");
        assert_eq!(error["type"], "error");
        assert_eq!(error["sessionID"], Value::Null);
        assert_eq!(error["error"]["type"], "unknown");
        assert_eq!(error["error"]["message"], "No storage");
        assert!(
            line(&CodeEvent::DraftSaved {
                session_id: "s".into(),
                draft: String::new()
            })
            .is_none()
        );
    }

    #[test]
    fn events_name_their_session() {
        assert_eq!(event_session(&call(CallState::Done, "")), Some("s"));
        assert_eq!(event_session(&CodeEvent::Error("x".into())), None);
    }

    #[test]
    fn questions_are_dismissed_unless_auto_picks_each_first_option() {
        use crate::code::question::{QuestionOption, QuestionPrompt, QuestionReply};

        let option = |label: &str| QuestionOption {
            label: label.to_owned(),
            description: String::new(),
        };
        let event = CodeEvent::Question {
            session_id: "s1".into(),
            call_id: "q1".into(),
            questions: Some(vec![
                QuestionPrompt {
                    question: "Which database?".into(),
                    header: "Database".into(),
                    options: vec![option("SQLite (Recommended)"), option("Postgres")],
                    multiple: false,
                },
                QuestionPrompt {
                    question: "Project name?".into(),
                    header: "Name".into(),
                    options: Vec::new(),
                    multiple: false,
                },
            ]),
        };
        assert_eq!(
            headless_step(&event, true),
            HeadlessStep::AnswerQuestion {
                call_id: "q1".into(),
                reply: QuestionReply::Answered(vec![
                    vec!["SQLite (Recommended)".into()],
                    Vec::new()
                ]),
            }
        );
        assert_eq!(
            headless_step(&event, false),
            HeadlessStep::AnswerQuestion {
                call_id: "q1".into(),
                reply: QuestionReply::Dismissed {
                    note: Some(NO_ONE_TO_ASK.into())
                },
            }
        );
        let closed = CodeEvent::Question {
            session_id: "s1".into(),
            call_id: "q1".into(),
            questions: None,
        };
        assert_eq!(headless_step(&closed, true), HeadlessStep::Continue);
    }
}
