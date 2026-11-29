//! Headless Code runs for scripts and CI: `sovra --code-headless --folder <dir>
//! --prompt <text> [--mode <mode>]`. Pure rules only: argument parsing, the JSON line
//! each event becomes, and what the driver does next. Nobody can answer an approval
//! card in a headless run, so every card is declined; pick a mode that doesn't ask.

use serde_json::{Value, json};

use super::{CallKind, CallState, CodeAnswer, CodeEvent, MAX_PROMPT_BYTES, PermissionMode};

/// The first argument that selects a headless run.
pub const HEADLESS_FLAG: &str = "--code-headless";

/// Printed for `--help` and after a usage error.
pub const HEADLESS_USAGE: &str = "Usage: sovra --code-headless --folder <dir> --prompt <text> \
[--mode manual|accept-edits|plan|auto]\n\
Runs one Code request without a window and prints one JSON object per line. \
Approval requests are declined, so choose a mode that allows what the request needs. \
Exits 0 when the request finishes, 1 when it fails, 2 on a usage error.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessRequest {
    pub folder: String,
    pub prompt: String,
    pub mode: PermissionMode,
}

impl HeadlessRequest {
    /// Parses the arguments after [`HEADLESS_FLAG`].
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Self, String> {
        let mut folder = None;
        let mut prompt = None;
        let mut mode = PermissionMode::Manual;
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value."));
            match flag.as_str() {
                "--folder" => folder = Some(value()?),
                "--prompt" => prompt = Some(value()?),
                "--mode" => mode = parse_mode(&value()?)?,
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
        Ok(Self {
            folder,
            prompt,
            mode,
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

/// What the headless driver does after an event for its session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadlessStep {
    Continue,
    /// Answer this approval card.
    Answer {
        call_id: String,
        answer: CodeAnswer,
    },
    /// The run is over; `true` when the request finished normally.
    Finish(bool),
}

/// The next step after `event`, which belongs to the headless session.
pub fn headless_step(event: &CodeEvent) -> HeadlessStep {
    match event {
        CodeEvent::Call { call, .. } if call.state == CallState::Asking => HeadlessStep::Answer {
            call_id: call.call_id.clone(),
            answer: CodeAnswer::Decline,
        },
        CodeEvent::TurnEnded { error, .. } => HeadlessStep::Finish(error.is_none()),
        CodeEvent::Error(_) => HeadlessStep::Finish(false),
        _ => HeadlessStep::Continue,
    }
}

/// The JSON line printed for `event`, or `None` for events a script has no use for.
/// Call output is printed once, when the call settles.
pub fn headless_line(event: &CodeEvent) -> Option<String> {
    let value: Value = match event {
        CodeEvent::Opened(session) => json!({
            "type": "session",
            "id": session.id,
            "folder": session.folder,
        }),
        CodeEvent::TurnStarted { prompt, .. } => json!({"type": "started", "prompt": prompt}),
        CodeEvent::Delta { thinking, text, .. } => json!({
            "type": if *thinking { "thinking" } else { "text" },
            "text": text,
        }),
        CodeEvent::Call { call, .. } => {
            let mut line = json!({
                "type": "call",
                "id": call.call_id,
                "kind": kind_name(call.kind),
                "state": state_name(call.state),
                "summary": call.summary,
            });
            if let Some(note) = &call.note {
                line["note"] = json!(note);
            }
            if call.state.settled() && !call.output.is_empty() {
                line["output"] = json!(call.output);
            }
            if let Some(change) = &call.change {
                line["change"] = json!({
                    "path": change.path,
                    "created": change.created,
                    "added": change.added,
                    "removed": change.removed,
                });
            }
            line
        }
        CodeEvent::Todos { items, .. } => json!({"type": "todos", "items": items}),
        CodeEvent::TurnEnded {
            error, undoable, ..
        } => json!({
            "type": "finished",
            "ok": error.is_none(),
            "error": error,
            "undoable": undoable,
        }),
        CodeEvent::Committed { commit, .. } => json!({"type": "committed", "commit": commit}),
        CodeEvent::GitFailed { message, .. } | CodeEvent::Error(message) => {
            json!({"type": "error", "message": message})
        }
        _ => return None,
    };
    Some(value.to_string())
}

/// The session an event belongs to, when it names one.
pub fn event_session(event: &CodeEvent) -> Option<&str> {
    match event {
        CodeEvent::Opened(session) => Some(&session.id),
        CodeEvent::Renamed { session_id, .. }
        | CodeEvent::InstructionsLoaded { session_id, .. }
        | CodeEvent::ModeChanged { session_id, .. }
        | CodeEvent::ModelChanged { session_id, .. }
        | CodeEvent::DraftSaved { session_id, .. }
        | CodeEvent::DraftFailed { session_id, .. }
        | CodeEvent::Archived { session_id }
        | CodeEvent::TurnStarted { session_id, .. }
        | CodeEvent::Delta { session_id, .. }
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
        | CodeEvent::SlashCommandsLoaded { session_id, .. } => Some(session_id),
        CodeEvent::Loaded { .. } | CodeEvent::Error(_) => None,
    }
}

fn kind_name(kind: CallKind) -> &'static str {
    match kind {
        CallKind::Look => "look",
        CallKind::Change => "change",
        CallKind::Command => "command",
        CallKind::Todos => "todos",
    }
}

fn state_name(state: CallState) -> &'static str {
    match state {
        CallState::Asking => "asking",
        CallState::Running => "running",
        CallState::Done => "done",
        CallState::Declined => "declined",
        CallState::Refused => "refused",
        CallState::Failed => "failed",
    }
}

#[cfg(test)]
mod tests {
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
        let default = HeadlessRequest::parse(args(&["--folder", "/p", "--prompt", "x"]));
        assert_eq!(default.map(|r| r.mode), Ok(PermissionMode::Manual));

        for bad in [
            &["--prompt", "x"][..],
            &["--folder", "/p"],
            &["--folder", "/p", "--prompt", "   "],
            &["--folder", "/p", "--prompt", "x", "--mode", "bypass"],
            &["--folder", "/p", "--prompt", "x", "--verbose"],
            &["--folder"],
        ] {
            assert!(HeadlessRequest::parse(args(bad)).is_err(), "{bad:?}");
        }
        let long = "x".repeat(MAX_PROMPT_BYTES + 1);
        assert!(HeadlessRequest::parse(args(&["--folder", "/p", "--prompt", &long])).is_err());
    }

    fn call(state: CallState, output: &str) -> CodeEvent {
        CodeEvent::Call {
            session_id: "s".into(),
            call: CodeCall {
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
    fn approvals_are_declined_and_the_turn_end_decides_the_exit() {
        assert_eq!(
            headless_step(&call(CallState::Asking, "")),
            HeadlessStep::Answer {
                call_id: "c1".into(),
                answer: CodeAnswer::Decline
            }
        );
        assert_eq!(
            headless_step(&call(CallState::Done, "")),
            HeadlessStep::Continue
        );
        let ended = |error: Option<&str>| CodeEvent::TurnEnded {
            session_id: "s".into(),
            error: error.map(str::to_owned),
            undoable: false,
        };
        assert_eq!(headless_step(&ended(None)), HeadlessStep::Finish(true));
        assert_eq!(
            headless_step(&ended(Some("Model failed"))),
            HeadlessStep::Finish(false)
        );
        assert_eq!(
            headless_step(&CodeEvent::Error("No storage".into())),
            HeadlessStep::Finish(false)
        );
    }

    #[test]
    fn lines_are_json_with_output_only_once_settled() {
        let running: Value =
            serde_json::from_str(&headless_line(&call(CallState::Running, "partial")).unwrap())
                .unwrap();
        assert_eq!(running["type"], "call");
        assert_eq!(running["state"], "running");
        assert!(running.get("output").is_none());
        assert_eq!(running["change"]["added"], 1);

        let done: Value =
            serde_json::from_str(&headless_line(&call(CallState::Done, "ok")).unwrap()).unwrap();
        assert_eq!(done["output"], "ok");

        let text: Value = serde_json::from_str(
            &headless_line(&CodeEvent::Delta {
                session_id: "s".into(),
                thinking: false,
                text: "line\nwith \"quotes\"".into(),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(text["text"], "line\nwith \"quotes\"");
        let finished: Value = serde_json::from_str(
            &headless_line(&CodeEvent::TurnEnded {
                session_id: "s".into(),
                error: None,
                undoable: true,
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            (finished["ok"].clone(), finished["undoable"].clone()),
            (json!(true), json!(true))
        );
        assert!(
            headless_line(&CodeEvent::DraftSaved {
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
}
