use super::*;
use crate::Timestamp;
use crate::code::board::tests::{call, ended, session, started};
use crate::code::question::{QuestionOption, QuestionPrompt};
use crate::code::{CallState, CodeEvent, CodeSessionSummary};

/// One agent waits for an OK, one asks a question, one works in its own copy and one
/// finished: what the phone apps test their readers against.
fn board() -> AgentBoard {
    let mut board = AgentBoard::default();
    let copy = |number: u32, id: &str, title: &str, engine: Option<&str>| CodeSessionSummary {
        number: Some(number),
        title: title.into(),
        project: Some("/home/me/shop".into()),
        worktree_root: Some(format!("/trees/{id}")),
        engine: engine.map(str::to_owned),
        ..session(id, &format!("/trees/{id}"))
    };
    let main = CodeSessionSummary {
        number: Some(4),
        title: "Write the tests".into(),
        ..session("tests", "/home/me/shop")
    };
    let events = [
        CodeEvent::Loaded {
            sessions: vec![
                copy(1, "login", "Fix the login page", Some("claude")),
                copy(2, "prices", "Add prices", Some("codex")),
                CodeSessionSummary {
                    feature: Some(crate::code::feature::Feature {
                        id: "shop-search".into(),
                        goal: "Let people find things in the shop".into(),
                    }),
                    ..copy(3, "search", "Search box", None)
                },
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
        // One message waits for its turn to end; one from another agent is held
        // for the person to pass on.
        CodeEvent::Inbox {
            session_id: "search".into(),
            messages: vec![
                QueuedMessage {
                    id: 4,
                    text: "Use the new colours".into(),
                    delivery: Delivery::Queue,
                },
                QueuedMessage {
                    id: 7,
                    text: "From agent 1: the login box moved".into(),
                    delivery: Delivery::Held,
                },
            ],
        },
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
fn a_phone_sends_only_the_waiting_message_it_showed() {
    let board = board();
    let send = |agent: &str, message: u64| {
        AgentOperation::SendWaiting {
            agent: agent.into(),
            message,
        }
        .command(&board)
    };
    // The row shows the held message first, in full, before it can be sent.
    let shown = agents(&board, None);
    let row = &shown["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "search")
        .unwrap()["next"];
    assert_eq!(
        row,
        &json!({ "id": 7, "held": true, "text": "From agent 1: the login box moved" })
    );
    assert_eq!(
        send("search", 7),
        Ok(CodeCommand::SendQueued {
            session_id: "search".into(),
            id: 7,
        })
    );
    // Any other message, even one that is waiting, is not what the phone showed.
    assert_eq!(
        send("search", 4),
        Err("The messages waiting for that agent changed. Look at them again, then send.")
    );
    assert_eq!(
        send("login", 7),
        Err("Nothing is waiting to be sent to that agent.")
    );
    assert!(send("ghost", 7).is_err());
    let act: AgentOperation =
        serde_json::from_value(json!({ "act": "send_waiting", "agent": "search", "message": 7 }))
            .unwrap();
    assert_eq!(act.validate(), Ok(()));
    assert!(
        serde_json::from_value::<AgentOperation>(
            json!({ "act": "send_waiting", "agent": "search" })
        )
        .is_err(),
        "the message it showed is named"
    );
    assert!(
        AgentOperation::SendWaiting {
            agent: String::new(),
            message: 7,
        }
        .validate()
        .is_err()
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
fn agents_started_from_a_phone_ask_first() {
    let board = board();
    let start = |project: &str, helper: Option<&str>| AgentOperation::Start {
        project: project.into(),
        new_folder: None,
        text: "Tidy up".into(),
        helper: helper.map(str::to_owned),
        own_copy: true,
    };
    assert!(
        start("/home/me/shop", Some("grok"))
            .command(&board)
            .is_err(),
        "only a helper this computer has"
    );
    let Ok(CodeCommand::StartAgent(asked)) = start("/home/me/shop", Some("codex")).command(&board)
    else {
        panic!("starts");
    };
    assert_eq!(asked.mode, PermissionMode::Manual);
    assert_eq!(asked.engine.as_deref(), Some("codex"));
    assert!(start("/home/me/shop", Some("rm")).validate().is_err());
    assert!(start("", None).validate().is_err());
}

#[test]
fn helpers_that_are_not_ready_are_listed_apart_and_cannot_be_started() {
    let mut board = board();
    let shown = agents(&board, None);
    assert_eq!(
        shown["helpers"],
        json!([
            { "id": null, "name": "Sovra" },
            { "id": "claude", "name": "Claude" },
            { "id": "codex", "name": "Codex" },
        ])
    );
    assert_eq!(
        shown["helpers_to_set_up"],
        json!([
            { "id": "grok", "name": "Grok", "state": "not_installed", "label": "Not on this computer" },
            { "id": "opencode", "name": "OpenCode", "state": "not_installed", "label": "Not on this computer" },
        ])
    );
    // Codex says nobody is signed in: an app that shipped before the new field
    // must not offer it, so it leaves `helpers`.
    board.apply(
        &CodeEvent::EngineSignIn {
            engine: "codex".into(),
            sign_in: Some(engine::EngineSignIn::Needed),
        },
        Timestamp(1),
    );
    let shown = agents(&board, None);
    assert_eq!(
        shown["helpers"],
        json!([{ "id": null, "name": "Sovra" }, { "id": "claude", "name": "Claude" }])
    );
    assert_eq!(
        shown["helpers_to_set_up"][0],
        json!({ "id": "codex", "name": "Codex", "state": "needs_sign_in", "label": "Needs sign-in" })
    );
    let start = AgentOperation::Start {
        project: "/home/me/shop".into(),
        new_folder: None,
        text: "Tidy up".into(),
        helper: Some("codex".into()),
        own_copy: false,
    };
    assert_eq!(
        start.command(&board),
        Err("That helper is not signed in on the computer yet. Sign in to it there first.")
    );
    board.apply(
        &CodeEvent::EngineSignIn {
            engine: "codex".into(),
            sign_in: None,
        },
        Timestamp(2),
    );
    assert!(start.command(&board).is_ok(), "signed in: it starts");
}

#[test]
fn a_project_says_whether_an_agent_can_have_its_own_copy_once_that_is_known() {
    let mut board = AgentBoard::default();
    board.apply(
        &CodeEvent::Loaded {
            sessions: vec![session("new", "/home/me/garden")],
            sandboxed: false,
        },
        Timestamp(1),
    );
    let project = |board: &AgentBoard| agents(board, None)["projects"][0].clone();
    assert_eq!(
        project(&board),
        json!({ "folder": "/home/me/garden", "name": "garden", "busy": false }),
        "not looked yet: the field is left out, as older computers leave it out"
    );
    let own_copy = |board: &AgentBoard| {
        AgentOperation::Start {
            project: "/home/me/garden".into(),
            new_folder: None,
            text: "Plant".into(),
            helper: None,
            own_copy: true,
        }
        .command(board)
    };
    let Ok(CodeCommand::StartAgent(asked)) = own_copy(&board) else {
        panic!("not known yet: the computer decides");
    };
    assert_eq!(
        asked.starting_point,
        StartingPoint::Never,
        "nobody at a phone can be asked"
    );
    // Not a folder with any history.
    board.apply(
        &CodeEvent::Git {
            session_id: "new".into(),
            status: None,
        },
        Timestamp(2),
    );
    assert_eq!(project(&board)["can_copy"], false);
    let refused = own_copy(&board).expect_err("nothing to copy from");
    assert!(refused.contains("no starting point saved yet"), "{refused}");
    assert!(!refused.to_lowercase().contains("commit"));
    // History with nothing saved in it yet is the same.
    board.apply(
        &CodeEvent::Git {
            session_id: "new".into(),
            status: Some(crate::code::GitStatus::default()),
        },
        Timestamp(3),
    );
    assert_eq!(project(&board)["can_copy"], false);
    board.apply(
        &CodeEvent::StartingPointSaved {
            folder: "/home/me/garden".into(),
            files: 3,
        },
        Timestamp(4),
    );
    assert_eq!(project(&board)["can_copy"], true);
    assert!(own_copy(&board).is_ok());
}

#[cfg(unix)]
#[test]
fn a_phone_chooses_any_folder_or_names_a_new_one() {
    let board = board();
    let start = |new_folder: Option<&str>, own_copy: bool| AgentOperation::Start {
        project: "/home/me/code".into(),
        new_folder: new_folder.map(str::to_owned),
        text: "Make a shop".into(),
        helper: None,
        own_copy,
    };
    let new = start(Some("My shop"), false);
    assert!(new.validate().is_ok());
    assert_eq!(new.folder(), Some(("/home/me/code", Some("My shop"))));
    let Ok(CodeCommand::StartAgent(asked)) = new.command(&board) else {
        panic!("starts");
    };
    assert_eq!(asked.folder, "/home/me/code/My shop");
    assert!(start(None, true).validate().is_ok());
    assert!(start(Some("My shop"), true).validate().is_err());
    assert!(start(Some("../x"), false).validate().is_err());
    let open = AgentOperation::OpenProject {
        folder: "/home/me/code/shop".into(),
        new_folder: None,
    };
    assert!(open.validate().is_ok());
    assert_eq!(
        open.command(&board),
        Ok(CodeCommand::Open {
            folder: "/home/me/code/shop".into()
        })
    );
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

#[test]
fn a_phone_is_sent_the_whole_step_it_can_allow() {
    let mut board = board();
    let mut asking = match call("login", "npm install", CallState::Asking, None) {
        CodeEvent::Call { call, .. } => call,
        other => panic!("{other:?}"),
    };
    let summary = |board: &AgentBoard| {
        agents(board, None)["agents"][0]["asks"][0]["summary"]
            .as_str()
            .expect("words")
            .to_owned()
    };
    let command = format!("Run one\n\n{}last", "    two\n".repeat(500));
    asking.ask_about(&command);
    let see = |board: &mut AgentBoard, call: &crate::code::CodeCall| {
        board.apply(
            &CodeEvent::Call {
                session_id: "login".into(),
                call: call.clone(),
            },
            Timestamp(1),
        );
    };
    see(&mut board, &asking);
    assert_eq!(summary(&board), command);

    asking.ask_about(&"x".repeat(MAX_REQUEST_BYTES * 2));
    see(&mut board, &asking);
    assert!(summary(&board).contains("more characters are not shown"));
}

#[test]
fn a_phone_is_told_exactly_how_much_is_missing_and_that_a_change_is_not_shown() {
    let mut board = board();
    let mut asking = match call("login", "npm install", CallState::Asking, None) {
        CodeEvent::Call { call, .. } => call,
        other => panic!("{other:?}"),
    };
    let summary = |board: &mut AgentBoard, call: &crate::code::CodeCall| {
        board.apply(
            &CodeEvent::Call {
                session_id: "login".into(),
                call: call.clone(),
            },
            Timestamp(1),
        );
        agents(board, None)["agents"][0]["asks"][0]["summary"]
            .as_str()
            .expect("words")
            .to_owned()
    };
    asking.ask_about(&"x".repeat(900_000));
    let words = summary(&mut board, &asking);
    let shown = words.chars().filter(|c| *c == 'x').count();
    assert!(
        words.contains(&format!(
            "{} more characters are not shown",
            900_000 - shown
        )),
        "{}",
        &words[words.len() - 200..]
    );

    asking.change = Some(crate::code::FileChange::between(
        "deploy.sh",
        None,
        &"line\n".repeat(80),
    ));
    asking.ask_about("Write deploy.sh");
    let words = summary(&mut board, &asking);
    assert!(words.starts_with("Write deploy.sh\n\n"), "{words}");
    assert!(words.contains("deploy.sh (+80 −0)"), "{words}");
    assert!(words.contains("not shown here"), "{words}");
}
