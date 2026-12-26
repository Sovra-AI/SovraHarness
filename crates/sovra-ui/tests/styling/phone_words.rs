//! What a phone leaves in a message box, and the phone's next message.
//!
//! A button such as **Try in chat** leaves an example or a shortcut's name in the
//! computer's message box. Pressed on a phone, nobody typed those words, so they do not
//! stand in the way of what the phone sends next. The same goes for what is left of a
//! message that the phone sent and Sovra did not carry out. Anything somebody typed at
//! the computer does stand in the way.

use super::code_phone::{Desk, project};
use super::knowledge_profile::settle;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, TestAppContext};
use serde_json::Value;
use sovra_core::{
    AgUiEvent, AgUiWidget, ChatMessage, Command, Event, MessageWaits, Timestamp,
    chat_history::ChatThread,
    code::CodeCommand,
    development::{PhonePhoto, UiRequest},
    models::{ModelEvent, ModelPreferences},
    remote_control::{ErrorCode, RemoteFailure},
    workflow_builder::{Plan, PlanCard, PlanId},
};

const OTHER_WORDS: &str = "Remind me to water the plants";
const CODE_BOX: &str = "Describe your next code change";

/// The words of the message box with this name.
fn held(desk: &Desk, cx: &mut TestAppContext, name: &str) -> String {
    let name = name.to_owned();
    cx.update_window(desk.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .find_by_label(&name)
            .value()
            .unwrap_or_default()
            .to_owned()
    })
    .expect("the window is open")
}

/// Somebody at the computer presses in the box and types, or presses a key there.
fn at_the_computer(desk: &Desk, cx: &mut TestAppContext, id: &'static str, words: &str, key: &str) {
    cx.update_window(desk.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press("end", cx);
        if !words.is_empty() {
            window.input(words, cx);
        }
        if !key.is_empty() {
            window.press(key, cx);
        }
        window.render_frame(cx);
    })
    .expect("the window is open");
    settle(cx);
}

fn chat(desk: &mut Desk, cx: &mut TestAppContext, text: &str) -> Result<Value, RemoteFailure> {
    let view = desk.look(cx);
    desk.phone(
        cx,
        view["revision"].as_str(),
        UiRequest::SendChat {
            chat: None,
            text: text.into(),
            expect_attachments: false,
        },
    )
}

fn code(desk: &mut Desk, cx: &mut TestAppContext, text: &str) -> Result<Value, RemoteFailure> {
    let view = desk.look(cx);
    desk.phone(
        cx,
        view["revision"].as_str(),
        UiRequest::SendCode {
            session: None,
            text: text.into(),
        },
    )
}

/// Whether the open chat took `text`: in the conversation, or waiting its turn.
fn took(desk: &Desk, cx: &mut TestAppContext, text: &str) -> bool {
    cx.update(|cx| {
        let state = desk.shell.read(cx).workspace();
        state.messages.iter().any(|message| message.text == text)
            || state.queued_prompts.iter().any(|prompt| prompt == text)
    })
}

fn refused_for_a_draft(reply: Result<Value, RemoteFailure>) {
    let failure = reply.expect_err("somebody's words are in the box");
    assert_eq!(failure.code, ErrorCode::InvalidRequest);
    assert!(failure.message.contains("draft"), "{}", failure.message);
}

/// **Try in chat** for one skill, pressed on the phone. Returns what it left in the box.
fn try_in_chat(desk: &mut Desk, cx: &mut TestAppContext, skill: &str) -> String {
    press_try_in_chat(desk, cx, skill);
    let put = held(desk, cx, "Message Sovra");
    assert!(!put.is_empty(), "{skill} left nothing in the box");
    put
}

fn press_try_in_chat(desk: &mut Desk, cx: &mut TestAppContext, skill: &str) {
    desk.press(cx, "Button", "Skills");
    desk.fill(cx, "Search skills", skill);
    desk.press(cx, "Button", &format!("Try in chat: {skill}"));
}

const SKILL: &str = "Do things on your computer for you";

#[gpui_kit::test]
fn what_a_button_put_there_gives_way_to_the_phones_next_message(cx: &mut TestAppContext) {
    for skill in [SKILL, "Work on a software project"] {
        let mut desk = Desk::open(cx, 1280., 900.);
        try_in_chat(&mut desk, cx, skill);
        let reply = chat(&mut desk, cx, OTHER_WORDS)
            .unwrap_or_else(|failure| panic!("{skill}: {failure:?}"));
        assert_eq!(reply["delivered"], true);
        assert!(reply.get("notice").is_none(), "{reply}");
        assert!(took(&desk, cx, OTHER_WORDS), "{skill}");
        assert_eq!(held(&desk, cx, "Message Sovra"), "", "{skill}");
    }

    // A second button takes along what the first one put there: still nobody's words.
    let mut desk = Desk::open(cx, 1280., 900.);
    desk.press(cx, "Button", "Draft an email");
    let starter = held(&desk, cx, "Message Sovra");
    assert_ne!(starter, "");
    let put = try_in_chat(&mut desk, cx, SKILL);
    assert!(put.ends_with(&starter), "{put}");
    chat(&mut desk, cx, OTHER_WORDS).expect("nobody typed the starter");
    assert!(took(&desk, cx, OTHER_WORDS));
}

#[gpui_kit::test]
fn one_letter_typed_at_the_computer_makes_it_a_draft(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    let put = try_in_chat(&mut desk, cx, SKILL);
    at_the_computer(&desk, cx, "chat-composer-input", "x", "");
    refused_for_a_draft(chat(&mut desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), format!("{put}x"));

    // Taking the letter out again does not hand the box back to the phone.
    at_the_computer(&desk, cx, "chat-composer-input", "", "backspace");
    assert_eq!(held(&desk, cx, "Message Sovra"), put);
    refused_for_a_draft(chat(&mut desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), put);
    assert!(!took(&desk, cx, OTHER_WORDS));
}

/// The button takes what is already typed along, so the new text is partly theirs.
#[gpui_kit::test]
fn words_typed_before_the_press_stay_somebodys(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    at_the_computer(&desk, cx, "chat-composer-input", "tidy my downloads", "");
    let put = try_in_chat(&mut desk, cx, SKILL);
    assert!(put.ends_with("tidy my downloads"), "{put}");
    refused_for_a_draft(chat(&mut desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), put);
}

#[gpui_kit::test]
fn each_chat_keeps_apart_what_was_typed_and_what_was_put_there(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    chat(&mut desk, cx, "Hello").expect("a first message");
    let first = cx.update(|cx| desk.shell.read(cx).workspace().session_id.clone());
    let put = try_in_chat(&mut desk, cx, SKILL);

    let shell = desk.shell.clone();
    cx.update_window(desk.window, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.start_new_chat(window, cx));
    })
    .expect("the window is open");
    settle(cx);
    at_the_computer(&desk, cx, "chat-composer-input", "my own words", "");
    refused_for_a_draft(chat(&mut desk, cx, OTHER_WORDS));

    cx.update_window(desk.window, |_, _, cx| {
        shell.update(cx, |shell, cx| shell.select_thread(&first, cx));
    })
    .expect("the window is open");
    settle(cx);
    assert_eq!(held(&desk, cx, "Message Sovra"), put);
    chat(&mut desk, cx, OTHER_WORDS).expect("nobody typed what waits in this chat");
    assert!(took(&desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), "");
}

#[gpui_kit::test]
fn files_waiting_beside_the_words_still_ask_for_a_look(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    let put = try_in_chat(&mut desk, cx, SKILL);
    let view = desk.look(cx);
    let open = view["chat_session"].as_str().expect("a chat").to_owned();
    desk.phone(
        cx,
        view["revision"].as_str(),
        UiRequest::AttachPhoto {
            chat: open,
            jpeg: PhonePhoto("/9j/".into()),
        },
    )
    .expect("the photo is taken in");
    let failure = chat(&mut desk, cx, OTHER_WORDS).expect_err("a file is waiting");
    assert_eq!(failure.code, ErrorCode::InvalidRequest);
    assert!(
        failure.message.contains("attachments"),
        "{}",
        failure.message
    );
    assert_eq!(held(&desk, cx, "Message Sovra"), put);
}

#[gpui_kit::test]
fn the_same_holds_for_the_box_on_code(cx: &mut TestAppContext) {
    const GOAL: &str = "Keep working toward a coding goal";
    let open = |cx: &mut TestAppContext| {
        let mut desk = Desk::open(cx, 1280., 900.);
        desk.load(cx, &[project("one", "Garden site", "/tmp/garden")]);
        press_try_in_chat(&mut desk, cx, GOAL);
        let put = held(&desk, cx, CODE_BOX);
        assert!(put.starts_with("/goal"), "{put:?}");
        let _ = desk.sent();
        (desk, put)
    };

    let (mut desk, _) = open(cx);
    let reply = code(&mut desk, cx, "Run the tests").expect("nobody typed /goal");
    assert_eq!(reply["delivered"], true);
    assert!(
        desk.sent().contains(&CodeCommand::Send {
            session_id: "one".into(),
            prompt: "Run the tests".into(),
        }),
        "the message went to the helper"
    );
    assert_eq!(held(&desk, cx, CODE_BOX), "");

    let (mut desk, put) = open(cx);
    at_the_computer(&desk, cx, "code-draft", "x", "");
    refused_for_a_draft(code(&mut desk, cx, "Run the tests"));
    assert_eq!(held(&desk, cx, CODE_BOX), format!("{put}x"));
    at_the_computer(&desk, cx, "code-draft", "", "backspace");
    refused_for_a_draft(code(&mut desk, cx, "Run the tests"));
}

/// What a phone sent and Sovra did not carry out stays in the box. Nobody at the
/// computer typed that either, so it gives way too, and the phone hears about it.
#[gpui_kit::test]
fn a_message_that_was_not_carried_out_gives_way_too(cx: &mut TestAppContext) {
    let cases = [
        (
            "/goal pause",
            "/goal pause",
            "“/goal pause” is in the message box on Code",
        ),
        (
            "/code-review",
            "/code-review",
            "“/review” is in the message box on Code",
        ),
        (
            "/knowledge garden",
            "garden",
            "Nothing was sent. “garden” is still in the message box",
        ),
        ("/review", "/review", "Unknown skill /review"),
        (
            "@project Missing: hello",
            "@project Missing: hello",
            "couldn’t find that project",
        ),
        (
            "/project-task buy milk",
            "@ Add todo to buy milk",
            "Choose a project",
        ),
    ];
    for (sent, left, told) in cases {
        let mut desk = Desk::open(cx, 1280., 900.);
        let reply =
            chat(&mut desk, cx, sent).unwrap_or_else(|failure| panic!("{sent}: {failure:?}"));
        let notice = reply["notice"].as_str().unwrap_or_default();
        assert!(notice.contains(told), "{sent}: {reply}");
        let shell = desk.shell.clone();
        cx.update(|cx| {
            shell.update(cx, |shell, cx| {
                shell.select_tab(sovra_core::NavTab::Chat, cx);
            });
        });
        assert_eq!(held(&desk, cx, "Message Sovra"), left, "{sent}");

        let reply = chat(&mut desk, cx, OTHER_WORDS)
            .unwrap_or_else(|failure| panic!("after {sent}: {failure:?}"));
        assert!(reply.get("notice").is_none(), "after {sent}: {reply}");
        assert!(took(&desk, cx, OTHER_WORDS), "after {sent}");
        assert_eq!(held(&desk, cx, "Message Sovra"), "", "after {sent}");
    }
}

#[gpui_kit::test]
fn one_letter_typed_after_a_sent_message_makes_it_a_draft(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    chat(&mut desk, cx, "/review").expect("the desktop handled it");
    at_the_computer(&desk, cx, "chat-composer-input", "x", "");
    refused_for_a_draft(chat(&mut desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), "/reviewx");

    // The same words, typed at the computer first, were somebody's all along.
    let mut desk = Desk::open(cx, 1280., 900.);
    at_the_computer(&desk, cx, "chat-composer-input", "/review ", "");
    chat(&mut desk, cx, "/review ").expect("the phone sends the very same words");
    refused_for_a_draft(chat(&mut desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), "/review ");
}

/// The other way round: these words were sent, so nothing waits and nothing is said.
#[gpui_kit::test]
fn a_message_that_was_sent_leaves_the_box(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    let reply = chat(
        &mut desk,
        cx,
        "/browse-the-web opening hours of the library",
    )
    .expect("the desktop takes it");
    assert!(reply.get("notice").is_none(), "{reply}");
    assert!(took(&desk, cx, "opening hours of the library"));
    assert_eq!(held(&desk, cx, "Message Sovra"), "");
}

/// Words that stay behind in the chat the phone just left are told to it as well.
#[gpui_kit::test]
fn words_left_in_the_chat_before_are_told_too(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    chat(&mut desk, cx, "Hello").expect("a first message");
    let first = cx.update(|cx| desk.shell.read(cx).workspace().session_id.clone());
    let reply = chat(&mut desk, cx, "/new-chat plan the party").expect("the desktop takes it");
    assert_eq!(
        reply["notice"],
        "Nothing was sent. “plan the party” is still in the message box on your computer. Finish it and send it there."
    );
    assert_ne!(reply["chat_session"], first.as_str());

    let shell = desk.shell.clone();
    cx.update_window(desk.window, |_, _, cx| {
        shell.update(cx, |shell, cx| shell.select_thread(&first, cx));
    })
    .expect("the window is open");
    settle(cx);
    assert_eq!(held(&desk, cx, "Message Sovra"), "plan the party");
    chat(&mut desk, cx, OTHER_WORDS).expect("nobody here typed it");
    assert!(took(&desk, cx, OTHER_WORDS));
}

/// The two buttons on Workflows that go to chat, pressed on the phone.
#[gpui_kit::test]
fn the_buttons_on_workflows_do_not_block_the_phone_either(cx: &mut TestAppContext) {
    const DESCRIBE: &str = "Describe a task in chat";
    let mut desk = Desk::open(cx, 1280., 900.);
    desk.press(cx, "Button", "Workflows");
    desk.press(cx, "Button", DESCRIBE);
    assert_eq!(held(&desk, cx, "Message Sovra"), "/workflows ");
    chat(&mut desk, cx, OTHER_WORDS).expect("nobody here typed it");
    assert!(took(&desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), "");

    // A letter typed at the computer, and it is somebody's.
    desk.press(cx, "Button", "Workflows");
    desk.press(cx, "Button", DESCRIBE);
    at_the_computer(&desk, cx, "chat-composer-input", "x", "");
    refused_for_a_draft(chat(&mut desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), "/workflows x");
}

/// **Ask for it again** on a plan that was there before Sovra was closed.
#[gpui_kit::test]
fn asking_for_a_plan_again_does_not_block_the_phone_either(cx: &mut TestAppContext) {
    const AGAIN: &str = "Show me the plan for this again.";
    let mut desk = Desk::open(cx, 1280., 900.);
    let mut thread = ChatThread::new("chat-old".to_owned(), Timestamp(1));
    thread.messages.push(ChatMessage::assistant(
        "m1",
        "The plan is on the card.",
        "Earlier",
        vec![AgUiWidget::WorkflowPlan(PlanCard::new(
            PlanId::new("a"),
            Plan::checked(
                &["Read the invoices", "Count them", "Say how many"].map(str::to_owned),
                &[],
            )
            .expect("a plan"),
        ))],
    ));
    desk.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .expect("the shell receives events");
    settle(cx);
    let shell = desk.shell.clone();
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread("chat-old", cx)));
    settle(cx);
    desk.press(cx, "Button", "Ask for it again");
    assert_eq!(held(&desk, cx, "Message Sovra"), AGAIN);
    chat(&mut desk, cx, OTHER_WORDS).expect("nobody here typed it");
    assert!(took(&desk, cx, OTHER_WORDS));
    assert_eq!(held(&desk, cx, "Message Sovra"), "");
}

/// Checks an answer against the example the phone apps test their readers with, or writes
/// it. The name of the chat is another one each time.
fn is_the_example(name: &str, reply: &Value) {
    let mut reply = reply.clone();
    reply["chat_session"] = "chat-1".into();
    let written = format!("{}\n", serde_json::to_string_pretty(&reply).expect("JSON"));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/phone")
        .join(name);
    if std::env::var_os("SOVRA_WRITE_PHONE_FIXTURES").is_some() {
        std::fs::write(&path, &written).expect("the example is written");
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(kept, written, "{name}: write it anew");
}

/// The messages the helper was asked to answer since this was last asked.
fn asked_of_the_helper(desk: &Desk) -> Vec<String> {
    std::iter::from_fn(|| desk.commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::RunPrompt { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect()
}

/// A phone that hears nothing takes its message for lost, and the person sends it again.
#[gpui_kit::test]
fn a_message_that_waits_for_the_reply_says_so_and_goes_out_once(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    let first = chat(&mut desk, cx, "Hello").expect("a first message");
    assert!(first.get("notice").is_none(), "{first}");
    let reply = chat(&mut desk, cx, OTHER_WORDS).expect("it waits its turn");
    assert_eq!(reply["delivered"], true);
    assert_eq!(reply["notice"], MessageWaits::ForTheReply.words());
    assert_eq!(held(&desk, cx, "Message Sovra"), "");
    is_the_example("chat-message-waits-for-the-reply.json", &reply);

    let _ = asked_of_the_helper(&desk);
    let session = first["chat_session"].as_str().expect("a chat").to_owned();
    desk.events
        .send_blocking(Event::AgUi {
            session_id: session,
            event: AgUiEvent::RunFinished {
                run_id: "run-1".into(),
            },
        })
        .expect("the shell receives events");
    settle(cx);
    assert_eq!(asked_of_the_helper(&desk), [OTHER_WORDS]);
}

#[gpui_kit::test]
fn a_message_that_waits_for_an_ai_says_so_and_what_to_do(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    desk.events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: Vec::new(),
            preferences: ModelPreferences::default(),
        }))
        .expect("the shell receives events");
    settle(cx);
    // The second one waits behind the first, for the same thing.
    for words in [OTHER_WORDS, "And the lemon tree"] {
        let reply = chat(&mut desk, cx, words).expect("it waits for an AI");
        assert_eq!(reply["delivered"], true);
        assert_eq!(reply["notice"], MessageWaits::ForAnAi.words());
        assert!(took(&desk, cx, words));
        assert_eq!(held(&desk, cx, "Message Sovra"), "");
        if words == OTHER_WORDS {
            is_the_example("chat-message-waits-for-an-ai.json", &reply);
        }
    }

    // A task for a workflow is not sent at all: it stands in the message box.
    let reply = chat(&mut desk, cx, "/workflows File my invoices").expect("the desktop takes it");
    let notice = reply["notice"].as_str().unwrap_or_default();
    assert!(notice.starts_with("Nothing was sent"), "{reply}");
    assert!(notice.contains("on your computer"), "{reply}");
    assert_eq!(
        held(&desk, cx, "Message Sovra"),
        "/workflows File my invoices"
    );
    is_the_example("chat-message-not-sent.json", &reply);
    // And nobody typed it there, so what the phone sends next takes its place.
    chat(&mut desk, cx, "Never mind").expect("nobody here typed it");
    assert!(took(&desk, cx, "Never mind"));
}
