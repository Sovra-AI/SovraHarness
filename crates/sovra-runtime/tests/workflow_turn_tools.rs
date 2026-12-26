//! What Sovra's helper is given for a message that asks for a workflow, and
//! for the press that builds one: the workflow tools and nothing else. Read
//! from what is sent to the model, by the real runtime, after everything that
//! adds a tool has had its turn.
//!
//! Seen live with a local model: asked to plan "count the files in this
//! folder", it was told not to do the task itself, ran `ls` and answered.

#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design"
)]

use std::collections::BTreeSet;

use serde_json::json;
use sovra_core::workflow_builder::{AssumptionAnswer, BUILD_IT, PlanStanding};
use sovra_core::{Command, Event};

use crate::http::Request;
use crate::workflow_chat_tools::{Chat, Says, TOOLS, edits, offered_in, top};
use crate::workflow_plan_card::{create, plan, read_by_the_model, say_step};

const CHAT: &str = "chat-1";
const COMMAND: &str = "run_terminal_command";

fn the_six() -> BTreeSet<String> {
    TOOLS.iter().map(|name| (*name).to_owned()).collect()
}

/// A chat on a computer with a terminal, and a folder with one file in it.
async fn beside_a_folder() -> (Chat, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("rhubarb.pdf"), "1").unwrap();
    let chat = Chat::start_with_terminal(sovra_runtime::TerminalConfig {
        settings_path: folder.path().join("settings/terminal.json"),
        working_dir: folder.path().to_owned(),
        login_shell: None,
        search_path: std::env::var_os("PATH"),
        use_login_env: false,
    })
    .await;
    (chat, folder)
}

fn look() -> Says {
    Says::Call(
        COMMAND,
        json!({"command": "ls", "description": "Look at the files"}),
    )
}

fn asked_since(chat: &Chat, before: usize) -> Vec<Request> {
    chat.requests()[before..].to_vec()
}

#[tokio::test]
async fn a_message_that_asks_for_a_workflow_is_answered_with_the_workflow_tools_alone() {
    let (chat, folder) = beside_a_folder().await;
    let task = format!("Count the files in {}", folder.path().display());

    // An ordinary message keeps every tool, also when it sounds like a
    // workflow, and the command tool works.
    let told = chat
        .person_says(CHAT, &task, vec![look(), Says::Words("There is 1.")])
        .await;
    if cfg!(unix) {
        assert!(told[0].to_string().contains("rhubarb.pdf"), "{told:?}");
    }
    let ordinary = offered_in(&chat.requests()[0]);
    assert!(ordinary.is_superset(&the_six()));
    for name in [COMMAND, "WebSearchAgent", "load_skill", "save_artifact"] {
        assert!(ordinary.contains(name), "{name} in {ordinary:?}");
    }

    // The same words after the shortcut. A model that tries the command tool
    // finds none, and goes on with what it has.
    for (chat_id, shortcut) in [("chat-2", "/workflows"), ("chat-3", "/automate")] {
        let before = chat.requests().len();
        let told = chat
            .person_says(
                chat_id,
                &format!("{shortcut} {task}"),
                vec![look(), plan(), Says::Words("The plan is on the card.")],
            )
            .await;
        assert!(told[0].to_string().contains("not found"), "{told:?}");
        assert_eq!(told[1]["result"], "plan_noted");
        let asked = asked_since(&chat, before);
        assert_eq!(asked.len(), 3);
        for request in &asked {
            assert_eq!(offered_in(request), the_six());
            let read = read_by_the_model(request);
            assert!(!read.contains("rhubarb"), "it saw the folder: {read}");
        }
        // Nor is it told of a tool that is not there.
        let read = read_by_the_model(&asked[0]);
        for missing in ordinary.difference(&the_six()) {
            assert!(!read.contains(missing.as_str()), "{missing} in {read}");
        }
    }
    assert_eq!(chat.workflows().await, Vec::new());
    chat.stop().await;
}

#[tokio::test]
async fn an_ai_that_only_talks_is_first_shown_what_a_workflow_can_do() {
    let (chat, _folder) = beside_a_folder().await;
    let told = chat
        .person_says(
            CHAT,
            "/workflows Count my invoices, and ask me whether the number is right",
            vec![
                Says::Words("There are 12 files. Is that right?"),
                plan(),
                Says::Words("The plan is on the card."),
            ],
        )
        .await;
    // Sovra made the call. The model went on from its answer.
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[0]["result"], "actions");
    assert_eq!(told[1]["result"], "plan_noted");
    assert!(
        chat.requests()[1..]
            .iter()
            .all(|request| !read_by_the_model(request).contains("12 files")),
        "what it said in place of looking is gone"
    );

    // After that it may ask. Only the opening is made up for, and nothing was
    // approved or made by it.
    let before = chat.requests().len();
    let told = chat
        .person_says(
            "chat-2",
            "/workflows Count my invoices",
            vec![
                Says::Words("Sure!"),
                Says::Words("Which folder holds your invoices?"),
            ],
        )
        .await;
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["result"], "actions");
    assert_eq!(asked_since(&chat, before).len(), 2);
    assert_eq!(chat.workflows().await, Vec::new());

    // An ordinary message in words is answered in words.
    let before = chat.requests().len();
    let told = chat
        .person_says(
            "chat-3",
            "Every weekday morning, tell me how many invoices I have.",
            vec![Says::Words("Shall I build a workflow for that?")],
        )
        .await;
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(asked_since(&chat, before).len(), 1);
    chat.stop().await;
}

#[tokio::test]
async fn a_plan_is_built_and_gone_on_with_by_the_workflow_tools_alone() {
    let (chat, _folder) = beside_a_folder().await;
    chat.person_says(
        CHAT,
        "/workflows Count my invoices",
        vec![plan(), Says::Words("The plan is on the card.")],
    )
    .await;
    let approved = chat
        .person_presses_build(CHAT, vec![AssumptionAnswer::AsItWas; 2])
        .await;
    assert_eq!(approved.standing, PlanStanding::Approved);

    // The press on Build it. It breaks off after the first step.
    let before = chat.requests().len();
    *chat.script.lock().unwrap() = [
        look(),
        create("Count my invoices"),
        edits(json!([{"add_step": {"at": top(0), "step": say_step("one", "Counting")}}])),
        Says::Fails,
    ]
    .into();
    let press = || {
        chat.client
            .send(Command::RunPrompt {
                context: None,
                session_id: CHAT.into(),
                prompt: BUILD_IT.into(),
            })
            .unwrap();
    };
    press();
    chat.event(|event| matches!(event, Event::AgentError { .. }))
        .await;
    let asked = asked_since(&chat, before);
    assert_eq!(asked.len(), 4);
    assert!(asked.iter().all(|request| offered_in(request) == the_six()));

    // And the press on Carry on. A reply in words is left as it is: this is
    // not a message that asks for a plan.
    let before = chat.requests().len();
    let told = chat
        .person_says(CHAT, BUILD_IT, vec![Says::Words("It is finished.")])
        .await;
    assert!(told.is_empty(), "{told:?}");
    let asked = asked_since(&chat, before);
    assert_eq!(asked.len(), 1);
    assert_eq!(offered_in(&asked[0]), the_six());
    assert_eq!(chat.workflows().await.len(), 1);

    // The next message is an ordinary one again.
    let before = chat.requests().len();
    chat.person_says(CHAT, "Thank you.", vec![Says::Words("You're welcome.")])
        .await;
    assert!(offered_in(&asked_since(&chat, before)[0]).contains(COMMAND));
    chat.stop().await;
}
