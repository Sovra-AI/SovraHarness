//! The headless driver against a scripted runtime: it loads models, opens the folder,
//! sets the mode, declines approval cards and reports the outcome as JSON lines.

use std::sync::mpsc;

use sovra_core::{
    Command, Event,
    code::{
        CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEvent, CodeSessionSummary,
        HeadlessRequest, PermissionMode,
    },
    models::{ModelCommand, ModelEvent},
};

use super::run_code_headless;
use crate::Client;

fn session() -> CodeSessionSummary {
    CodeSessionSummary {
        id: "h1".into(),
        title: "Project".into(),
        folder: "/work/project".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
    }
}

/// Runs the driver on its own thread so the test can answer its commands.
fn start(
    request: HeadlessRequest,
) -> (
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
    mpsc::Receiver<(bool, String)>,
) {
    let (client, commands, events) = Client::loopback();
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let ok = run_code_headless(&client, &request, &mut out).expect("writes to memory");
        done.send((ok, String::from_utf8(out).expect("JSON is UTF-8")))
            .expect("test is waiting");
    });
    (commands, events, finished)
}

fn next(commands: &async_channel::Receiver<Command>) -> Command {
    commands
        .recv_blocking()
        .expect("the driver sends its next command")
}

fn lines(output: &str) -> Vec<serde_json::Value> {
    output
        .lines()
        .map(|line| serde_json::from_str(line).expect("each line is JSON"))
        .collect()
}

#[test]
fn a_request_runs_to_the_end_declining_approvals() {
    let (commands, events, finished) = start(HeadlessRequest {
        folder: "/work/project".into(),
        prompt: "Run the tests".into(),
        mode: PermissionMode::AcceptEdits,
    });
    assert!(matches!(
        next(&commands),
        Command::Models(ModelCommand::Load)
    ));
    events
        .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
            problem: None,
        }))
        .unwrap();
    assert!(matches!(next(&commands), Command::Code(CodeCommand::Load)));
    events
        .send_blocking(Event::Code(CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        }))
        .unwrap();
    assert_eq!(
        next(&commands),
        Command::Code(CodeCommand::Open {
            folder: "/work/project".into()
        })
    );
    events
        .send_blocking(Event::Code(CodeEvent::Opened(session())))
        .unwrap();
    assert_eq!(
        next(&commands),
        Command::Code(CodeCommand::SetMode {
            session_id: "h1".into(),
            mode: PermissionMode::AcceptEdits
        })
    );
    events
        .send_blocking(Event::Code(CodeEvent::ModeChanged {
            session_id: "h1".into(),
            mode: PermissionMode::AcceptEdits,
        }))
        .unwrap();
    assert_eq!(
        next(&commands),
        Command::Code(CodeCommand::Send {
            session_id: "h1".into(),
            prompt: "Run the tests".into()
        })
    );
    let send = |event: CodeEvent| events.send_blocking(Event::Code(event)).unwrap();
    send(CodeEvent::TurnStarted {
        session_id: "h1".into(),
        prompt: "Run the tests".into(),
    });
    // Another session's output is not this run's.
    send(CodeEvent::Delta {
        session_id: "other".into(),
        thinking: false,
        text: "not ours".into(),
    });
    send(CodeEvent::Delta {
        session_id: "h1".into(),
        thinking: false,
        text: "Running".into(),
    });
    let asking = CodeCall {
        call_id: "c1".into(),
        kind: CallKind::Command,
        summary: "Run the tests: cargo test".into(),
        state: CallState::Asking,
        note: Some("Commands ask in Accept edits.".into()),
        output: String::new(),
        change: None,
    };
    send(CodeEvent::Call {
        session_id: "h1".into(),
        call: asking.clone(),
    });
    assert_eq!(
        next(&commands),
        Command::Code(CodeCommand::Answer {
            session_id: "h1".into(),
            call_id: "c1".into(),
            answer: CodeAnswer::Decline
        })
    );
    send(CodeEvent::Call {
        session_id: "h1".into(),
        call: CodeCall {
            state: CallState::Declined,
            ..asking
        },
    });
    send(CodeEvent::TurnEnded {
        session_id: "h1".into(),
        error: None,
        undoable: false,
    });
    let (ok, output) = finished.recv().expect("the driver finishes");
    assert!(ok);
    let types: Vec<_> = lines(&output)
        .iter()
        .map(|line| line["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        ["session", "started", "text", "call", "call", "finished"]
    );
    assert!(!output.contains("not ours"));
}

#[test]
fn a_model_problem_or_a_failed_turn_fails_the_run() {
    let request = HeadlessRequest {
        folder: "/work/project".into(),
        prompt: "Hi".into(),
        mode: PermissionMode::Manual,
    };
    let (commands, events, finished) = start(request.clone());
    next(&commands);
    events
        .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
            problem: Some("The chosen model left the catalog.".into()),
        }))
        .unwrap();
    let (ok, output) = finished.recv().unwrap();
    assert!(!ok);
    assert_eq!(lines(&output)[0]["type"], "error");
    assert!(output.contains("left the catalog"));

    let (commands, events, finished) = start(request);
    next(&commands);
    events
        .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
            problem: None,
        }))
        .unwrap();
    next(&commands);
    events
        .send_blocking(Event::Code(CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        }))
        .unwrap();
    next(&commands);
    events
        .send_blocking(Event::Code(CodeEvent::Opened(session())))
        .unwrap();
    // Manual is the default, so no SetMode: the next command is Send.
    assert!(matches!(
        next(&commands),
        Command::Code(CodeCommand::Send { .. })
    ));
    events
        .send_blocking(Event::Code(CodeEvent::TurnEnded {
            session_id: "h1".into(),
            error: Some("The model stopped answering.".into()),
            undoable: false,
        }))
        .unwrap();
    let (ok, output) = finished.recv().unwrap();
    assert!(!ok);
    let last = lines(&output).pop().unwrap();
    assert_eq!(last["type"], "finished");
    assert_eq!(last["ok"], false);
    assert_eq!(last["error"], "The model stopped answering.");
}

#[test]
fn a_folder_that_cannot_open_fails_the_run() {
    let (commands, events, finished) = start(HeadlessRequest {
        folder: "/nowhere".into(),
        prompt: "Hi".into(),
        mode: PermissionMode::Manual,
    });
    next(&commands);
    events
        .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
            problem: None,
        }))
        .unwrap();
    next(&commands);
    events
        .send_blocking(Event::Code(CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        }))
        .unwrap();
    next(&commands);
    events
        .send_blocking(Event::Code(CodeEvent::Error(
            "That folder doesn't exist.".into(),
        )))
        .unwrap();
    let (ok, output) = finished.recv().unwrap();
    assert!(!ok);
    assert!(output.contains("doesn't exist"));
}
