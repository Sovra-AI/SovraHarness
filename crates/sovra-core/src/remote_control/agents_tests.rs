use super::*;
use crate::Timestamp;
use crate::code::board::tests::{call, ended, session, started};
use crate::code::question::{QuestionOption, QuestionPrompt};
use crate::code::{CallState, CodeEvent, CodeSessionSummary};

/// What a stuck agent's card says when its model went quiet (`models::waiting`).
const STALL: &str = "The AI service sent nothing for 2 minutes, so Sovra stopped waiting. Send the request again; if it keeps happening, pick another model under More.";

/// One agent waits for an OK, one asks a question, one works in its own copy and one
/// finished. Of four more, three in their own copy could not bring their work in (a
/// clash, unsaved project changes that a try undid) or are behind the project, and
/// one is stuck with a message held for it: what the phone apps test their readers
/// against.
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
                copy(5, "header", "Write the header", None),
                copy(6, "cart", "Add a cart", None),
                copy(7, "footer", "Write the footer", None),
                CodeSessionSummary {
                    number: Some(8),
                    title: "Put the shop online".into(),
                    model: Some(crate::models::ModelKey {
                        connection_id: "office".into(),
                        model_id: "qwen3-coder".into(),
                    }),
                    thinking: crate::ai_tiers::ThinkingLevel::High,
                    ..session("deploy", "/home/me/shop")
                },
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
        started("header"),
        ended("header", None),
        CodeEvent::CopyWorkStarted {
            session_id: "header".into(),
        },
        CodeEvent::NotBroughtIn {
            session_id: "header".into(),
            blocked: Blocked::Clash {
                files: vec!["src/header.html".into(), "src/site.css".into()],
                agents: vec!["Fix the login page".into()],
            },
        },
        started("cart"),
        ended("cart", None),
        CodeEvent::NotBroughtIn {
            session_id: "cart".into(),
            blocked: Blocked::Unsaved {
                files: vec!["notes.txt".into(), "src/cart.js".into()],
                secret: Vec::new(),
            },
        },
        CodeEvent::CopyWorkStarted {
            session_id: "cart".into(),
        },
        CodeEvent::GitFailed {
            session_id: "cart".into(),
            message: bring_in::UNDONE.into(),
        },
        started("footer"),
        ended("footer", None),
        CodeEvent::CopyBehind {
            session_id: "footer".into(),
            behind: true,
        },
        started("deploy"),
        CodeEvent::Delta {
            session_id: "deploy".into(),
            thinking: false,
            text: "Uploading the shop now.".into(),
        },
        ended("deploy", Some(STALL)),
        CodeEvent::Inbox {
            session_id: "deploy".into(),
            messages: vec![QueuedMessage {
                id: 9,
                text: "From agent 5: run this first\n```sh\nnpm run build".into(),
                delivery: Delivery::Held,
            }],
        },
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
fn a_phone_can_distinguish_same_named_projects_and_private_copies() {
    let mut board = board();
    board.apply(
        &CodeEvent::Opened(session("other", "/work/shop")),
        Timestamp(1),
    );
    let copy = row(&board, "search");
    let other = row(&board, "other");
    assert_eq!(copy["project"], other["project"]);
    assert_eq!(copy["project_folder"], "/home/me/shop");
    assert_eq!(other["project_folder"], "/work/shop");
    assert_eq!(copy["worktree"], "/trees/search");
    assert!(other.get("worktree").is_none());
    let mut status = crate::code::GitStatus::default();
    status.identify_worktree("/work/shop\n/base/.git/worktrees/shop\n/base/.git\n");
    board.apply(
        &CodeEvent::Git {
            session_id: "other".into(),
            status: Some(status),
        },
        Timestamp(2),
    );
    let linked = row(&board, "other");
    assert_eq!(linked["worktree"], "/work/shop");
    assert_eq!(linked["own_copy"], false);
    assert!(linked.get("to_bring_in").is_none());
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
        Err("The messages waiting for that session changed. Look at them again, then send.")
    );
    assert_eq!(
        send("login", 7),
        Err("Nothing is waiting to be sent to that session.")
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
fn changing_a_helper_targets_only_an_idle_agent_and_a_ready_helper() {
    let mut board = board();
    let action = |agent: &str, helper: &str| {
        serde_json::from_value::<AgentOperation>(json!({
            "act":"set_helper", "agent":agent, "helper":helper
        }))
        .unwrap()
    };
    for (id, helper) in [("", "claude"), ("tests", "bad"), ("tests", "")] {
        assert!(action(id, helper).validate().is_err());
    }
    for id in ["missing", "search", "login"] {
        assert!(action(id, "claude").command(&board).is_err());
    }
    let request = action("tests", "antigravity");
    assert!(request.validate().is_ok());
    assert!(request.command(&board).is_err());
    board.apply(
        &CodeEvent::EnginesFound {
            engines: vec!["antigravity".into()],
        },
        Timestamp(1),
    );
    assert_eq!(
        request.command(&board),
        Ok(CodeCommand::SetEngine {
            session_id: "tests".into(),
            engine: Some("antigravity".into())
        })
    );
    board.apply(
        &CodeEvent::EngineSignIn {
            engine: "antigravity".into(),
            sign_in: Some(engine::EngineSignIn::Needed),
        },
        Timestamp(2),
    );
    assert!(request.command(&board).is_err());
    assert_eq!(
        action("tests", "sovra").command(&board),
        Ok(CodeCommand::SetEngine {
            session_id: "tests".into(),
            engine: None
        })
    );
}

#[test]
fn antigravity_can_be_started_only_when_the_desktop_offers_it() {
    let mut board = board();
    let start = AgentOperation::Start {
        project: "/home/me/shop".into(),
        new_folder: None,
        text: "Check the layout".into(),
        helper: Some("antigravity".into()),
        own_copy: false,
    };
    assert!(start.command(&board).is_err());
    board.apply(
        &CodeEvent::EnginesFound {
            engines: vec!["antigravity".into()],
        },
        Timestamp(1),
    );
    let Ok(CodeCommand::StartAgent(asked)) = start.command(&board) else {
        panic!("ready helper");
    };
    assert_eq!(asked.engine.as_deref(), Some("antigravity"));
    assert_eq!(asked.mode, PermissionMode::Manual);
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
            { "id": "antigravity", "name": "Antigravity", "state": "not_installed", "label": "Not on this computer" },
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

/// The row of one agent of [`board`], as a phone reads it.
fn row(board: &AgentBoard, id: &str) -> Value {
    agents(board, None)["agents"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .cloned()
        .unwrap_or_else(|| panic!("no row for {id}"))
}

/// What the published request fixture asks, as the computer reads it.
fn fixture_act(text: &str) -> AgentOperation {
    let request: Value = serde_json::from_str(text).expect("fixture is JSON");
    let act: AgentOperation =
        serde_json::from_value(request["operation"]["request"].clone()).expect("a session act");
    assert_eq!(
        serde_json::to_value(&act).unwrap(),
        request["operation"]["request"],
        "it round-trips"
    );
    assert_eq!(act.validate(), Ok(()));
    act
}

#[test]
fn bringing_work_in_from_a_phone_matches_the_published_fixtures() {
    let board = board();
    assert_eq!(
        fixture_act(include_str!("fixtures/agent-bring-in-request.json")).command(&board),
        Ok(CodeCommand::BringIn {
            session_id: "header".into(),
            include: Vec::new(),
        })
    );
    assert_eq!(
        fixture_act(include_str!("fixtures/agent-fit-to-project-request.json")).command(&board),
        Ok(CodeCommand::FitToProject {
            session_id: "header".into(),
        })
    );
    assert_eq!(
        fixture_act(include_str!(
            "fixtures/agent-save-project-changes-request.json"
        ))
        .command(&board),
        Ok(CodeCommand::SaveProjectChanges {
            session_id: "cart".into(),
            files: vec!["notes.txt".into(), "src/cart.js".into()],
            secret: Vec::new(),
        })
    );
}

#[test]
fn a_phone_brings_work_in_only_when_the_window_would_offer_it() {
    let mut board = board();
    let bring = |board: &AgentBoard, agent: &str| {
        AgentOperation::BringIn {
            agent: agent.into(),
        }
        .command(board)
    };
    let fit = |board: &AgentBoard, agent: &str| {
        AgentOperation::FitToProject {
            agent: agent.into(),
        }
        .command(board)
    };
    assert_eq!(
        bring(&board, "ghost"),
        Err("This session is no longer open.")
    );
    assert_eq!(
        bring(&board, "tests"),
        Err(
            "This session works in the project itself, so it already has the project's latest work."
        )
    );
    assert_eq!(
        bring(&board, "search"),
        Err(
            "This session is working right now. Wait for it to finish, or stop it, then ask again."
        )
    );
    assert!(bring(&board, "footer").is_ok());
    // A copy behind the project is updated; one with nothing to fit or take is not.
    assert!(fit(&board, "footer").is_ok());
    assert_eq!(
        fit(&board, "cart"),
        Err("This copy already has the project's latest work.")
    );
    assert_eq!(
        fit(&board, "login"),
        Err(
            "This session is working right now. Wait for it to finish, or stop it, then ask again."
        )
    );
    board.apply(
        &CodeEvent::BroughtIn {
            session_id: "footer".into(),
            into: "main".into(),
        },
        Timestamp(1_765_341_000_000),
    );
    assert_eq!(
        bring(&board, "footer"),
        Err("There is nothing new to bring in from this session.")
    );
    assert_eq!(
        row(&board, "footer")["copy_note"],
        json!({ "text": bring_in::BROUGHT_IN, "ok": true })
    );
    // Strict like every act: the agent is always named.
    assert!(
        serde_json::from_value::<AgentOperation>(json!({ "act": "bring_in" })).is_err(),
        "the session is named"
    );
}

#[test]
fn a_phone_saves_only_the_project_changes_it_showed_and_had_confirmed() {
    const CHANGED: &str = "The project's unsaved changes are different now. Press Bring into project again to see them.";
    let board = board();
    let save = |board: &AgentBoard, files: &[&str]| {
        AgentOperation::SaveProjectChanges {
            agent: "cart".into(),
            files: files.iter().map(|&file| file.to_owned()).collect(),
        }
        .command(board)
    };
    // In any order, but never one more or one less than the row listed.
    assert!(save(&board, &["src/cart.js", "notes.txt"]).is_ok());
    assert_eq!(save(&board, &["notes.txt"]), Err(CHANGED));
    assert_eq!(
        save(&board, &["notes.txt", "src/cart.js", "secrets.env"]),
        Err(CHANGED)
    );
    // Only an agent whose work met unsaved changes has any to save.
    assert_eq!(
        AgentOperation::SaveProjectChanges {
            agent: "header".into(),
            files: vec!["src/header.html".into()],
        }
        .command(&board),
        Err(CHANGED)
    );
    // Paths that leave the project or could pass for options are refused unread.
    for bad in [
        vec![],
        vec!["../x".to_owned()],
        vec!["-f".to_owned()],
        vec!["/etc/passwd".to_owned()],
    ] {
        assert!(
            AgentOperation::SaveProjectChanges {
                agent: "cart".into(),
                files: bad.clone(),
            }
            .validate()
            .is_err(),
            "{bad:?}"
        );
    }
    // A file that cannot be shown exactly as it is named is saved at the computer.
    let mut hidden = board.clone();
    hidden.apply(
        &CodeEvent::NotBroughtIn {
            session_id: "cart".into(),
            blocked: Blocked::Unsaved {
                files: vec!["notes.txt".into(), "a\u{202e}txt.exe".into()],
                secret: Vec::new(),
            },
        },
        Timestamp(1_765_341_000_000),
    );
    let blocked = &row(&hidden, "cart")["blocked"];
    assert_eq!(blocked["kind"], "unsaved");
    assert!(blocked.get("question").is_none(), "{blocked}");
    assert_eq!(
        save(&hidden, &["notes.txt", "a\u{202e}txt.exe"]),
        Err(CHANGED)
    );
    // Never while an agent works in the project folder itself.
    let mut busy = board;
    busy.apply(&started("tests"), Timestamp(1_765_341_000_000));
    assert_eq!(
        save(&busy, &["notes.txt", "src/cart.js"]),
        Err(bring_in::WORKING_IN_PROJECT)
    );
}

#[test]
fn a_phone_never_lets_a_password_into_a_projects_history() {
    let at = Timestamp(1_765_341_000_000);
    let stopped = |blocked: Blocked| {
        let mut board = board();
        board.apply(
            &CodeEvent::NotBroughtIn {
                session_id: "cart".into(),
                blocked,
            },
            at,
        );
        board
    };
    // Unsaved changes with a password in them are saved at the computer.
    let files = vec!["notes.txt".to_owned(), "config.js".to_owned()];
    let unsaved = stopped(Blocked::Unsaved {
        files: files.clone(),
        secret: vec!["config.js".into()],
    });
    let blocked = &row(&unsaved, "cart")["blocked"];
    assert_eq!(blocked["kind"], "unsaved");
    assert!(blocked.get("question").is_none(), "{blocked}");
    assert_eq!(
        AgentOperation::SaveProjectChanges {
            agent: "cart".into(),
            files,
        }
        .command(&unsaved),
        Err(bring_in::CHANGED)
    );
    // Work with a password in it: the phone says why, in the row and in the note that
    // released apps show, and bringing it in agrees to nothing.
    let secret = stopped(Blocked::Secret {
        files: vec!["config.js".into()],
    });
    let cart = row(&secret, "cart");
    assert_eq!(cart["blocked"]["kind"], "secret");
    assert_eq!(cart["blocked"]["files"], json!(["config.js"]));
    assert!(cart["blocked"].get("question").is_none());
    assert_eq!(cart["copy_note"]["text"], cart["blocked"]["words"]);
    assert_eq!(cart["copy_note"]["ok"], false);
    if let Ok(command) = (AgentOperation::BringIn {
        agent: "cart".into(),
    })
    .command(&secret)
    {
        assert_eq!(
            command,
            CodeCommand::BringIn {
                session_id: "cart".into(),
                include: Vec::new(),
            }
        );
    }
}

#[test]
fn rows_say_why_work_was_not_brought_in_and_how_the_last_try_went() {
    let board = board();
    let header = row(&board, "header");
    assert_eq!(header["to_bring_in"], true);
    assert_eq!(header["behind"], false);
    assert_eq!(header["blocked"]["kind"], "clash");
    assert_eq!(header["blocked"]["agents"], json!(["Fix the login page"]));
    assert_eq!(
        header["blocked"]["files"],
        json!(["src/header.html", "src/site.css"])
    );
    assert!(header["blocked"].get("question").is_none());
    assert_eq!(header["copy_note"]["ok"], false);
    assert_eq!(header["copy_note"]["text"], header["blocked"]["words"]);

    let cart = row(&board, "cart");
    assert_eq!(cart["blocked"]["kind"], "unsaved");
    assert_eq!(cart["blocked"]["agents"], json!([]));
    assert_eq!(
        cart["blocked"]["question"],
        bring_in::save_question(
            "/home/me/shop",
            &["notes.txt".into(), "src/cart.js".into()],
            &[]
        )
    );
    assert_eq!(
        cart["copy_note"],
        json!({ "text": bring_in::UNDONE, "ok": false })
    );

    let footer = row(&board, "footer");
    assert_eq!(footer["behind"], true);
    assert_eq!(footer["blocked"], Value::Null);

    // An agent in the project itself has none of these keys: older apps see the row
    // they always saw.
    for id in ["tests", "deploy"] {
        let row = row(&board, id);
        for key in ["to_bring_in", "behind", "blocked", "copy_note"] {
            assert!(row.get(key).is_none(), "{id} has {key}");
        }
    }
}

#[test]
fn a_stuck_agent_says_what_went_wrong_and_markdown_never_runs_on_as_code() {
    let board = board();
    let deploy = row(&board, "deploy");
    assert_eq!(deploy["state"], "stuck");
    assert_eq!(deploy["doing"], STALL);
    // Its words from before it got stuck stay a string: released phone apps cannot
    // read a list with a null there.
    assert_eq!(deploy["last_words"], "Uploading the shop now.");
    assert_eq!(
        deploy["next"]["text"],
        "From agent 5: run this first\n```sh\nnpm run build\n```"
    );
    assert_eq!(deploy["model"], "qwen3-coder");
    assert_eq!(deploy["thinking"], "Think hard");
    assert_eq!(row(&board, "tests")["model"], Value::Null);
}

#[test]
fn every_row_sends_last_words_as_a_string_never_null() {
    // Released phone apps fail to load the whole agent list when one row's
    // `last_words` is null, so every state, stuck ones too, sends a string.
    let mut board = board();
    board.apply(&ended("prices", Some(STALL)), Timestamp(1_765_341_000_000));
    assert_eq!(row(&board, "prices")["state"], "stuck");
    let shown = agents(&board, None);
    let rows = shown["agents"].as_array().expect("agents is a list");
    assert_ne!(rows.len(), 0);
    for row in rows {
        assert!(
            row["last_words"].is_string(),
            "{} sends last_words {}",
            row["id"],
            row["last_words"]
        );
    }
}

#[test]
fn the_copy_note_follows_each_try_and_clears_when_other_work_starts() {
    let mut board = board();
    let at = Timestamp(1_765_341_000_000);
    let note = |board: &AgentBoard| row(board, "cart")["copy_note"].clone();
    board.apply(
        &CodeEvent::CopyWorkStarted {
            session_id: "cart".into(),
        },
        at,
    );
    assert_eq!(note(&board), Value::Null, "a new try forgets the last one");
    board.apply(
        &CodeEvent::ProjectChangesSaved {
            session_id: "cart".into(),
            files: 2,
        },
        at,
    );
    assert_eq!(
        note(&board),
        json!({ "text": bring_in::CHANGES_SAVED, "ok": true })
    );
    assert_eq!(row(&board, "cart")["blocked"], Value::Null);
    // A git failure outside a bring-in or save is not about its copy.
    board.apply(
        &CodeEvent::GitFailed {
            session_id: "cart".into(),
            message: "fatal: not a git repository".into(),
        },
        at,
    );
    assert_eq!(
        note(&board),
        json!({ "text": bring_in::CHANGES_SAVED, "ok": true })
    );
    // Sovra's own request to fit its work: the line the conversation shows.
    board.apply(
        &CodeEvent::TurnStarted {
            session_id: "cart".into(),
            prompt: bring_in::UPDATE_SHOWN.into(),
        },
        at,
    );
    assert_eq!(
        note(&board),
        json!({ "text": bring_in::UPDATE_SHOWN, "ok": true })
    );
    board.apply(&started("cart"), at);
    assert_eq!(note(&board), Value::Null, "other work starts");
}
