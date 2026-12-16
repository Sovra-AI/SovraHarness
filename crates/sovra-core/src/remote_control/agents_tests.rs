use super::*;
use crate::Timestamp;
use crate::code::board::tests::{call, ended, session, started};
use crate::code::question::{QuestionOption, QuestionPrompt};
use crate::code::{CallState, CodeEvent, CodeSessionSummary};

/// One agent waits for an OK, one asks a question, one works in its own copy and one
/// finished: what the phone apps test their readers against.
fn board() -> AgentBoard {
    let mut board = AgentBoard::default();
    let copy = |id: &str, title: &str, engine: Option<&str>| CodeSessionSummary {
        title: title.into(),
        project: Some("/home/me/shop".into()),
        worktree_root: Some(format!("/trees/{id}")),
        engine: engine.map(str::to_owned),
        ..session(id, &format!("/trees/{id}"))
    };
    let main = CodeSessionSummary {
        title: "Write the tests".into(),
        ..session("tests", "/home/me/shop")
    };
    let events = [
        CodeEvent::Loaded {
            sessions: vec![
                copy("login", "Fix the login page", Some("claude")),
                copy("prices", "Add prices", Some("codex")),
                copy("search", "Search box", None),
                main,
            ],
            sandboxed: false,
        },
        CodeEvent::EnginesFound {
            engines: vec!["claude".into(), "codex".into()],
        },
        started("login"),
        started("prices"),
        started("search"),
        started("tests"),
        CodeEvent::Todos {
            session_id: "search".into(),
            items: vec![
                crate::code::TodoItem {
                    content: "Build the box".into(),
                    status: crate::code::TodoStatus::Completed,
                },
                crate::code::TodoItem {
                    content: "Connect it".into(),
                    status: crate::code::TodoStatus::InProgress,
                },
            ],
        },
        call("search", "edit", CallState::Done, Some("src/search.rs")),
        call("search", "npm test", CallState::Running, None),
        call("login", "npm install", CallState::Asking, None),
        CodeEvent::Question {
            session_id: "prices".into(),
            call_id: "q1".into(),
            questions: Some(vec![QuestionPrompt {
                question: "Which currency should prices use?".into(),
                header: "Currency".into(),
                options: vec![
                    QuestionOption {
                        label: "Dirham".into(),
                        description: "AED".into(),
                    },
                    QuestionOption {
                        label: "Dollar".into(),
                        description: "USD".into(),
                    },
                ],
                multiple: false,
            }]),
        },
        CodeEvent::Delta {
            session_id: "tests".into(),
            thinking: false,
            text: "All 12 tests pass.".into(),
        },
        ended("tests", None),
    ];
    for (minute, event) in (0..).zip(&events) {
        board.apply(event, Timestamp(1_765_340_000_000 + minute * 60_000));
    }
    board
}

#[test]
fn the_agents_match_the_published_phone_fixture() {
    let expected: Value = serde_json::from_str(include_str!("fixtures/agents-response.json"))
        .expect("fixture is JSON");
    let shown = agents(&board(), None);
    assert_eq!(
        shown,
        expected,
        "{}",
        serde_json::to_string_pretty(&shown).unwrap_or_default()
    );
    assert_eq!(agents(&AgentBoard::default(), None)["loading"], true);
    assert_eq!(
        agents(&board(), Some(1))["agents"].as_array().map(Vec::len),
        Some(1)
    );
}

#[test]
fn a_phone_answers_only_what_is_still_asked() {
    let board = board();
    let answer = |agent: &str, call: &str| {
        AgentOperation::Answer {
            agent: agent.into(),
            call: call.into(),
            allow: true,
        }
        .command(&board)
    };
    assert_eq!(
        answer("login", "npm install"),
        Ok(CodeCommand::Answer {
            session_id: "login".into(),
            call_id: "npm install".into(),
            answer: CodeAnswer::Allow,
        })
    );
    for (agent, call) in [
        ("login", "rm"),
        ("prices", "npm install"),
        ("prices", "q1"),
        ("ghost", "npm install"),
    ] {
        assert!(answer(agent, call).is_err(), "{agent} {call}");
    }
    let reply = |answers: Vec<Vec<String>>| {
        AgentOperation::Reply {
            agent: "prices".into(),
            call: "q1".into(),
            answers,
        }
        .command(&board)
    };
    assert!(reply(vec![vec!["Dirham".into()]]).is_ok());
    assert!(reply(vec![vec!["Dirham".into()], vec!["x".into()]]).is_err());
    assert!(matches!(
        reply(Vec::new()),
        Ok(CodeCommand::AnswerQuestion {
            reply: QuestionReply::Dismissed { .. },
            ..
        })
    ));
}

#[test]
fn a_phone_starts_agents_only_in_known_projects_and_they_ask_first() {
    let mut board = board();
    let start = |project: &str, helper: Option<&str>| AgentOperation::Start {
        project: project.into(),
        text: "Tidy up".into(),
        helper: helper.map(str::to_owned),
        own_copy: true,
    };
    assert!(
        start("/home/me/shop", Some("codex"))
            .command(&board)
            .is_err(),
        "only a helper this computer has"
    );
    board.helpers = vec!["codex".into()];
    let Ok(CodeCommand::StartAgent(asked)) = start("/home/me/shop", Some("codex")).command(&board)
    else {
        panic!("starts");
    };
    assert_eq!(asked.mode, PermissionMode::Manual);
    assert_eq!(asked.engine.as_deref(), Some("codex"));
    assert!(start("/etc", None).command(&board).is_err());
    assert!(start("/home/me/shop", Some("rm")).validate().is_err());
    assert!(start("", None).validate().is_err());
}

#[test]
fn operations_are_bounded_and_strict() {
    let send = |agent: &str, text: &str| AgentOperation::Send {
        agent: agent.into(),
        text: text.into(),
    };
    assert!(send("a", "hi").validate().is_ok());
    for bad in [
        send("", "hi"),
        send("a\n", "hi"),
        send("a", "  "),
        send("a", &"x".repeat(MAX_TEXT_BYTES + 1)),
    ] {
        assert!(bad.validate().is_err());
    }
    assert!(
        serde_json::from_str::<AgentOperation>(
            r#"{"act":"answer","agent":"a","call":"b","allow":true,"always":true}"#
        )
        .is_err()
    );
    assert!(serde_json::from_str::<AgentOperation>(r#"{"act":"set_mode","agent":"a"}"#).is_err());
}
