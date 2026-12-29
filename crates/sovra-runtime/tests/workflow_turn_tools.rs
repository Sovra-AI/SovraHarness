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
use sovra_core::workflow_builder::{
    ASK_AGAIN, AssumptionAnswer, BUILD_IT, PlanCommand, PlanStanding,
};
use sovra_core::{Command, Event};

use crate::http::Request;
use crate::workflow_chat_tools::{
    Chat, FILLING, ORDINARY_TOOLS, PLAN_ONLY, Says, WRITING, change, offered_in,
};
use crate::workflow_plan_card::{Window, create, plan, read_by_the_model};

const CHAT: &str = "chat-1";
const COMMAND: &str = "run_terminal_command";
/// How a reply ends that was asked for a plan and shows one. Sovra says it itself.
const ON_THE_CARD: &str = "The plan is on the card. Press Build it to start.";

/// Asks for a workflow and to see the plan of it first. Without that it is built at once.
const ASKED: &str = "/workflows Count my invoices. Show me the plan for this again.";

fn the_ordinary() -> BTreeSet<String> {
    ORDINARY_TOOLS
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

fn plan_only() -> BTreeSet<String> {
    PLAN_ONLY.iter().map(|name| (*name).to_owned()).collect()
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

fn actions() -> Says {
    Says::Call("workflow_actions", json!({}))
}

/// The person says `words`, and the helper tries the command tool and then
/// says `script`. It has only the planning tool, and sees nothing of the folder.
async fn with_plan_only(window: &mut Window, chat: &Chat, words: &str, script: Vec<Says>) {
    let before = chat.requests().len();
    let script = std::iter::once(look()).chain(script).collect();
    window.says(chat, words, script).await;
    for request in asked_since(chat, before) {
        assert_eq!(offered_in(&request), plan_only(), "{words}");
        let read = read_by_the_model(&request);
        assert!(!read.contains("rhubarb"), "{words}: it saw the folder");
    }
}

/// The same with every tool, and it does see the folder.
async fn with_every_tool(window: &mut Window, chat: &Chat, words: &str) {
    let before = chat.requests().len();
    window
        .says(chat, words, vec![look(), Says::Words("There is 1.")])
        .await;
    let asked = asked_since(chat, before);
    for request in &asked {
        let offered = offered_in(request);
        assert!(offered.is_superset(&the_ordinary()), "{words}: {offered:?}");
        assert!(offered.contains(COMMAND), "{words}: {offered:?}");
    }
    if cfg!(unix) {
        let last = asked.last().unwrap().body["messages"].to_string();
        assert!(last.contains("rhubarb"), "{words}: {last}");
    }
}

/// The last reply, as the person reads it.
fn read_last(window: &Window) -> &str {
    &window.state.messages.last().unwrap().text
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
    assert!(ordinary.is_superset(&the_ordinary()));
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
                &format!("{shortcut} {task}. {ASK_AGAIN}"),
                vec![look(), plan()],
            )
            .await;
        assert!(told[0].to_string().contains("not found"), "{told:?}");
        // The plan is on its card, and Sovra says so without another request.
        let _ = chat.plan_in(chat_id);
        let asked = asked_since(&chat, before);
        assert_eq!(asked.len(), 2);
        for request in &asked {
            assert_eq!(offered_in(request), plan_only());
            let read = read_by_the_model(request);
            assert!(!read.contains("rhubarb"), "it saw the folder: {read}");
        }
        // Nor is it told of a tool that is not there.
        let read = read_by_the_model(&asked[0]);
        for missing in ordinary.difference(&plan_only()) {
            assert!(!read.contains(missing.as_str()), "{missing} in {read}");
        }
    }
    assert_eq!(chat.workflows().await, Vec::new());
    chat.stop().await;
}

#[tokio::test]
async fn an_ai_that_only_talks_is_asked_once_more_for_its_plan() {
    let (chat, _folder) = beside_a_folder().await;
    let mut window = Window::new(20);
    window
        .says(
            &chat,
            "/workflows Count my invoices, and ask me whether the number is right. Show me the \
             plan for this again.",
            vec![Says::Words("There are 12 files. Is that right?"), plan()],
        )
        .await;
    // What a workflow can do was in front of it, and Sovra asked again. The
    // person sees the plan and nothing of what came before it.
    let asked = chat.requests();
    assert_eq!(asked.len(), 2);
    assert!(read_by_the_model(&asked[0]).contains("What a workflow can do:"));
    assert!(read_by_the_model(&asked[1]).contains("nobody has seen a plan yet"));
    assert_eq!(window.cards().len(), 1);
    assert_eq!(read_last(&window), ON_THE_CARD);
    assert!(
        window
            .state
            .messages
            .iter()
            .all(|message| !message.text.contains("12 files"))
    );

    // It may ask the person something in place of a plan, also then. Nothing was
    // approved or made by it.
    let before = chat.requests().len();
    let told = chat
        .person_says(
            "chat-2",
            ASKED,
            vec![
                Says::Words("Sure!"),
                Says::Words("Which folder holds your invoices?"),
            ],
        )
        .await;
    assert!(told.is_empty(), "{told:?}");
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
    chat.person_says(CHAT, ASKED, vec![plan()]).await;
    let approved = chat
        .person_presses_build(CHAT, vec![AssumptionAnswer::AsItWas; 2])
        .await;
    assert_eq!(approved.standing, PlanStanding::Approved);

    // The press on Build it. Sovra has made the workflow, and the helper has
    // what fills it: no tool to make another or to plan again. It breaks off
    // after the first step.
    let writing: BTreeSet<String> = WRITING.map(str::to_owned).into();
    let before = chat.requests().len();
    *chat.script.lock().unwrap() = [
        look(),
        create("Another one"),
        plan(),
        change(json!({ "steps": [{ "do": "chat.say", "text": "Counting" }] })),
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
    assert_eq!(asked.len(), 5);
    assert!(asked.iter().all(|request| offered_in(request) == writing));
    let rows = chat.workflows().await;
    assert_eq!((rows.len(), rows[0].steps), (1, Some(1)), "{rows:?}");

    // And the press on Carry on. A reply in words is left as it is: this is
    // not a message that asks for a plan.
    let before = chat.requests().len();
    let told = chat
        .person_says(CHAT, BUILD_IT, vec![Says::Words("It is finished.")])
        .await;
    assert!(told.is_empty(), "{told:?}");
    let asked = asked_since(&chat, before);
    assert_eq!(asked.len(), 1);
    let filling: BTreeSet<String> = FILLING.map(str::to_owned).into();
    assert_eq!(offered_in(&asked[0]), filling);
    assert_eq!(chat.workflows().await.len(), 1);

    // The next message is an ordinary one again.
    let before = chat.requests().len();
    chat.person_says(CHAT, "Thank you.", vec![Says::Words("You're welcome.")])
        .await;
    assert!(offered_in(&asked_since(&chat, before)[0]).contains(COMMAND));
    chat.stop().await;
}

#[tokio::test]
async fn the_answer_to_a_question_has_the_workflow_tools_alone_until_there_is_a_plan() {
    // Also when Sovra was closed between the question and the answer.
    for closed in [false, true] {
        let (mut chat, mut folder) = beside_a_folder().await;
        let mut window = Window::new(21);
        window
            .says(
                &chat,
                ASKED,
                vec![actions(), Says::Words("Which folder holds them?")],
            )
            .await;
        if closed {
            chat.stop().await;
            (chat, folder) = beside_a_folder().await;
            window = window.opened_again(22);
        }
        // The full location of a folder begins as a shortcut does.
        let place = folder.path().display().to_string();
        let asks_again = vec![Says::Words("Only the PDF files?")];
        with_plan_only(&mut window, &chat, &place, asks_again).await;
        with_plan_only(&mut window, &chat, "Yes, only those", vec![plan()]).await;
        assert_eq!(window.cards().len(), 1);

        // The plan is there, and the next message is an ordinary one.
        with_every_tool(&mut window, &chat, "What is in that folder now?").await;
        with_every_tool(&mut window, &chat, "And now?").await;
        chat.stop().await;
    }
}

#[tokio::test]
async fn a_change_of_the_plan_has_the_workflow_tools_alone_until_there_is_another() {
    let (chat, _folder) = beside_a_folder().await;
    let mut window = Window::new(23);
    // The plan came from an explicit plan request.
    window
        .says(
            &chat,
            &format!("Every weekday morning, tell me how many invoices I have. {ASK_AGAIN}"),
            vec![plan()],
        )
        .await;
    with_every_tool(&mut window, &chat, "How many are there now?").await;

    let asks = || vec![Says::Words("At ten in the morning?")];
    with_plan_only(&mut window, &chat, "Change the plan: at ten", asks()).await;
    with_plan_only(&mut window, &chat, "In the morning, yes", vec![plan()]).await;
    assert_eq!(window.cards().len(), 2);
    with_every_tool(&mut window, &chat, "How many are there now?").await;

    // Not now leaves it, between the question and an answer to it.
    with_plan_only(&mut window, &chat, "Change the plan: at ten", asks()).await;
    let told = chat
        .answers_plan(PlanCommand::NotNow {
            session_id: window.session(),
            plan: window.cards().pop().unwrap().plan,
        })
        .await;
    assert_eq!(told.standing, PlanStanding::Declined);
    window.state.apply_event(&Event::WorkflowPlan(told));
    with_every_tool(&mut window, &chat, "How many are there now?").await;
    chat.stop().await;
}

#[tokio::test]
async fn another_shortcut_and_a_new_chat_leave_the_planning() {
    let (chat, _folder) = beside_a_folder().await;
    let mut window = Window::new(24);
    let asks = || vec![actions(), Says::Words("Which folder holds them?")];
    window.says(&chat, ASKED, asks()).await;
    with_every_tool(&mut window, &chat, "/terminal count my invoices").await;
    with_every_tool(&mut window, &chat, "How many are there now?").await;

    window.says(&chat, ASKED, asks()).await;
    let _ = window.state.start_new_chat();
    with_every_tool(&mut window, &chat, "How many are there now?").await;
    chat.stop().await;
}

#[tokio::test]
async fn a_reply_with_neither_a_plan_nor_a_question_says_that_there_is_no_plan() {
    const NO_PLAN: &str = "Note: No plan was made yet. Say more about what the workflow should \
                           do, or start a new chat for something else.";
    const NO_CHANGE: &str = "Note: The plan was not changed. Say more about what should be \
                             different, or start a new chat for something else.";
    let (chat, _folder) = beside_a_folder().await;
    let mut window = Window::new(25);
    // It is asked once more when it says that, and says it again.
    let says = |words: &'static str| {
        let mut script = vec![actions(), Says::Words(words)];
        if !words.ends_with('?') {
            script.push(Says::Words(words));
        }
        script
    };
    window.says(&chat, ASKED, says("I can count them.")).await;
    assert_eq!(
        read_last(&window),
        format!("I can count them.\n\n{NO_PLAN}")
    );
    // A question is a reply to go on from, and so is a plan.
    let which = "Which folder holds them?";
    window.says(&chat, "My invoices, please", says(which)).await;
    assert_eq!(read_last(&window), which);
    window
        .says(&chat, "The usual one", says("All right."))
        .await;
    assert_eq!(read_last(&window), format!("All right.\n\n{NO_PLAN}"));
    window.says(&chat, "~/Invoices", vec![plan()]).await;
    assert_eq!(read_last(&window), ON_THE_CARD);

    window
        .says(&chat, "Change the plan: at ten", says("All right."))
        .await;
    assert_eq!(read_last(&window), format!("All right.\n\n{NO_CHANGE}"));

    // Nobody waits for a plan after an ordinary message.
    let _ = window.state.start_new_chat();
    window
        .says(&chat, "Good morning", vec![Says::Words("Good morning.")])
        .await;
    assert_eq!(read_last(&window), "Good morning.");
    chat.stop().await;
}
