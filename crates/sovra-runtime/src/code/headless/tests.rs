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
        feature: None,
        last_active: None,
        number: None,
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
        id: "h1".into(),
        title: "Project".into(),
        folder: "/work/project".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        surface: sovra_core::code::Surface::Transcript,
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
        auto: false,
        continue_last: false,
        files: Vec::new(),
        session: None,
        fork: false,
        model: None,
        agent: None,
        title: None,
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
        request: None,
        more_changes: Vec::new(),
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
    send(CodeEvent::SessionIdle {
        session_id: "h1".into(),
    });
    let (ok, output) = finished.recv().expect("the driver finishes");
    assert!(ok);
    let types: Vec<_> = lines(&output)
        .iter()
        .map(|line| line["type"].as_str().unwrap().to_owned())
        .collect();
    // Asking is not printed; the call appears once it settles, as OpenCode prints it.
    assert_eq!(
        types,
        [
            "session",
            "step_start",
            "text",
            "tool_use",
            "step_finish",
            "session_idle"
        ]
    );
    let all = lines(&output);
    assert!(
        all.iter()
            .all(|line| line["sessionID"] == "h1" && line["timestamp"].is_u64())
    );
    assert_eq!(all[3]["part"]["state"]["status"], "error");
    assert!(!output.contains("not ours"));
}

#[test]
fn continue_resumes_the_folders_session_and_auto_allows_cards() {
    let folder = std::env::temp_dir().join(format!("sovra-headless-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("notes.md"), "remember the footer").unwrap();
    let canonical = std::fs::canonicalize(&folder)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (commands, events, finished) = start(HeadlessRequest {
        folder: folder.to_string_lossy().into_owned(),
        prompt: "Finish it".into(),
        mode: PermissionMode::Manual,
        auto: true,
        continue_last: true,
        files: vec!["notes.md".into()],
        session: None,
        fork: false,
        model: None,
        agent: None,
        title: None,
    });
    next(&commands);
    events
        .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
            problem: None,
        }))
        .unwrap();
    next(&commands);
    let mut earlier = session();
    earlier.folder = canonical;
    events
        .send_blocking(Event::Code(CodeEvent::Loaded {
            sessions: vec![earlier.clone()],
            sandboxed: false,
        }))
        .unwrap();
    assert_eq!(
        next(&commands),
        Command::Code(CodeCommand::Resume {
            session_id: "h1".into()
        })
    );
    events
        .send_blocking(Event::Code(CodeEvent::Opened(earlier)))
        .unwrap();
    let Command::Code(CodeCommand::Send { prompt, .. }) = next(&commands) else {
        panic!("expected Send");
    };
    assert_eq!(
        prompt,
        "Finish it\n\n<file name=\"notes.md\">\nremember the footer\n</file>"
    );
    let send = |event: CodeEvent| events.send_blocking(Event::Code(event)).unwrap();
    send(CodeEvent::Call {
        session_id: "h1".into(),
        call: CodeCall {
            request: None,
            more_changes: Vec::new(),
            call_id: "c1".into(),
            kind: CallKind::Command,
            summary: "Run the tests: cargo test".into(),
            state: CallState::Asking,
            note: None,
            output: String::new(),
            change: None,
        },
    });
    assert_eq!(
        next(&commands),
        Command::Code(CodeCommand::Answer {
            session_id: "h1".into(),
            call_id: "c1".into(),
            answer: CodeAnswer::Allow
        })
    );
    send(CodeEvent::TurnEnded {
        session_id: "h1".into(),
        error: None,
        undoable: true,
    });
    send(CodeEvent::SessionIdle {
        session_id: "h1".into(),
    });
    let (ok, _) = finished.recv().unwrap();
    assert!(ok);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn background_completion_waits_for_delivery_and_failure_changes_the_exit_status() {
    for failed in [false, true] {
        let (commands, events, finished) = start(HeadlessRequest {
            folder: "/work/project".into(),
            prompt: "Build".into(),
            mode: PermissionMode::Manual,
            auto: true,
            continue_last: false,
            files: Vec::new(),
            session: None,
            fork: false,
            model: None,
            agent: None,
            title: None,
        });
        next(&commands);
        events
            .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
                problem: None,
            }))
            .unwrap();
        next(&commands);
        let send = |event| events.send_blocking(Event::Code(event)).unwrap();
        send(CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        });
        next(&commands);
        send(CodeEvent::Opened(session()));
        next(&commands);
        let call = |id: &str, state| CodeEvent::Call {
            session_id: "h1".into(),
            call: CodeCall {
                request: None,
                more_changes: Vec::new(),
                call_id: id.into(),
                kind: CallKind::Command,
                summary: "Build".into(),
                state,
                note: None,
                output: "Build result".into(),
                change: None,
            },
        };
        send(call("build", CallState::Background));
        send(CodeEvent::TurnEnded {
            session_id: "h1".into(),
            error: None,
            undoable: false,
        });
        // A later card proves the driver still consumes events after the first reply.
        send(call("barrier", CallState::Asking));
        assert!(
            matches!(next(&commands), Command::Code(CodeCommand::Answer { call_id, .. }) if call_id == "barrier")
        );
        assert!(finished.try_recv().is_err());
        send(call(
            "build",
            if failed {
                CallState::Failed
            } else {
                CallState::Done
            },
        ));
        send(CodeEvent::ContinuationStarted {
            session_id: "h1".into(),
        });
        send(CodeEvent::Delta {
            session_id: "h1".into(),
            thinking: false,
            text: "Checked the build result.".into(),
        });
        send(CodeEvent::TurnEnded {
            session_id: "h1".into(),
            error: None,
            undoable: false,
        });
        send(CodeEvent::SessionIdle {
            session_id: "h1".into(),
        });
        let (ok, output) = finished
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(ok, !failed);
        assert!(output.contains("Checked the build result."));
        assert_eq!(output.contains("A background command failed"), failed);
    }
}

#[test]
fn a_missing_attachment_fails_before_anything_opens() {
    let (commands, events, finished) = start(HeadlessRequest {
        folder: "/nowhere".into(),
        prompt: "Hi".into(),
        mode: PermissionMode::Manual,
        auto: false,
        continue_last: false,
        files: vec!["missing.md".into()],
        session: None,
        fork: false,
        model: None,
        agent: None,
        title: None,
    });
    next(&commands);
    events
        .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
            problem: None,
        }))
        .unwrap();
    let (ok, output) = finished.recv().unwrap();
    assert!(!ok);
    assert!(output.contains("Cannot attach missing.md"), "{output}");
}

#[test]
fn a_model_problem_or_a_failed_turn_fails_the_run() {
    let request = HeadlessRequest {
        folder: "/work/project".into(),
        prompt: "Hi".into(),
        mode: PermissionMode::Manual,
        auto: false,
        continue_last: false,
        files: Vec::new(),
        session: None,
        fork: false,
        model: None,
        agent: None,
        title: None,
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
    assert_eq!(last["type"], "step_finish");
    assert_eq!(last["part"]["ok"], false);
    assert_eq!(last["part"]["error"], "The model stopped answering.");
}

#[test]
fn a_folder_that_cannot_open_fails_the_run() {
    let (commands, events, finished) = start(HeadlessRequest {
        folder: "/nowhere".into(),
        prompt: "Hi".into(),
        mode: PermissionMode::Manual,
        auto: false,
        continue_last: false,
        files: Vec::new(),
        session: None,
        fork: false,
        model: None,
        agent: None,
        title: None,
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

#[test]
fn goal_headless_waits_for_the_review_and_controls_finish_without_a_turn() {
    use sovra_core::code::goal::{GoalState, GoalStatus};
    for (input, runs) in [
        ("Read the project twice", true),
        ("resume", true),
        ("continue", true),
        ("pause", false),
        ("clear", false),
        ("", false),
    ] {
        let (commands, events, finished) = start(HeadlessRequest {
            folder: "/work/project".into(),
            prompt: format!("/goal {input}"),
            mode: PermissionMode::Manual,
            auto: false,
            continue_last: false,
            files: vec![],
            session: None,
            fork: false,
            model: None,
            agent: None,
            title: None,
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
                sessions: vec![],
                sandboxed: false,
            }))
            .unwrap();
        assert!(matches!(
            next(&commands),
            Command::Code(CodeCommand::Open { .. })
        ));
        events
            .send_blocking(Event::Code(CodeEvent::Opened(session())))
            .unwrap();
        assert!(matches!(
            next(&commands),
            Command::Code(CodeCommand::Send { .. })
        ));
        let send = |event| events.send_blocking(Event::Code(event)).unwrap();
        let prior = GoalState::new(1, "Previous goal".into())
            .unwrap()
            .pause("Restarted");
        send(CodeEvent::GoalChanged {
            session_id: "h1".into(),
            goal: Some(prior),
        });
        send(CodeEvent::GoalAccepted {
            session_id: "h1".into(),
            input: input.into(),
        });
        if runs {
            for _ in 0..2 {
                send(CodeEvent::TurnEnded {
                    session_id: "h1".into(),
                    error: None,
                    undoable: false,
                });
            }
            let mut goal = GoalState::new(1, input.into()).unwrap();
            goal.status = GoalStatus::Complete;
            send(CodeEvent::GoalChanged {
                session_id: "h1".into(),
                goal: Some(goal),
            });
        }
        let (ok, output) = finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(ok);
        if runs {
            assert!(lines(&output).iter().any(|line| line["type"] == "goal"));
        }
    }
}
