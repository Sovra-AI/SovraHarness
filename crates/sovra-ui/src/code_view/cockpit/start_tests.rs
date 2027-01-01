//! The box on the Cockpit when nothing is in front: a sentence starts a session
//! and the Cockpit stays; what is typed there is never taken off the screen by
//! a request or by a phone.

use super::card_tests::{arm, code, front, held, label, started};
use super::tests::{allow, asks, desk, frames, happen, open_cockpit, said, session};
use super::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use sovra_core::code::CodeEvent;

const GARDEN: &str = "/projects/garden";
const WORDS: &str = "Add a photo page";

/// An event as the shell delivers it: folded into what Code knows, then shown
/// to the page.
fn arrive(shell: &Entity<Shell>, event: &CodeEvent, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        shell.state.code.apply(event);
        let view = shell.code_view.clone();
        view.update(cx, |view, cx| {
            view.observed(event, &shell.state.code, true, cx);
        });
        cx.notify();
    });
}

/// Types in the line that starts a session.
fn say(shell: &Entity<Shell>, words: &str, window: &mut Window, cx: &mut App) {
    frames(window, cx);
    let line = code(shell, cx)
        .read(cx)
        .cockpit
        .start_line
        .as_ref()
        .map(|line| line.input.clone())
        .expect("the calm screen has the line that starts a session");
    line.read(cx).focus_handle(cx).focus(window, cx);
    frames(window, cx);
    window.input(words, cx);
    frames(window, cx);
}

fn starts(commands: &async_channel::Receiver<Command>) -> Vec<String> {
    said(commands)
        .into_iter()
        .filter_map(|command| match command {
            CodeCommand::StartAgent(start) => Some(format!("{} in {}", start.prompt, start.folder)),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_calm_box_starts_a_session_and_stays_on_the_cockpit(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_cockpit(&shell, window, cx);
        assert!(window.try_find("code-cockpit-calm").is_some());
        assert_eq!(
            label(window, "code-cockpit-start-line"),
            "Say what you want done to start a session"
        );
        say(&shell, WORDS, window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert_eq!(starts(&commands), vec![format!("{WORDS} in {GARDEN}")]);
        assert!(
            window.try_find("code-cockpit").is_some(),
            "the Cockpit stays"
        );
        assert!(window.try_find("code-new-agent-prompt").is_none());
        assert_eq!(
            label(window, "code-cockpit-starting"),
            format!("Starting: {WORDS}")
        );
        // It opened: a seat here, and the page is not left for its conversation.
        arrive(
            &shell,
            &CodeEvent::Opened(session(4, "four", WORDS, GARDEN)),
            cx,
        );
        frames(window, cx);
        assert!(window.try_find("code-cockpit").is_some());
        assert!(window.try_find("code-cockpit-seat-four").is_some());
        assert!(window.try_find("code-cockpit-starting").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_session_that_could_not_start_opens_the_form_with_the_reason(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_cockpit(&shell, window, cx);
        say(&shell, WORDS, window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert_eq!(starts(&commands).len(), 1);
        arrive(
            &shell,
            &CodeEvent::AgentNotStarted {
                title: WORDS.into(),
                message: "The disk is full.".into(),
            },
            cx,
        );
        frames(window, cx);
        assert!(window.try_find("code-cockpit").is_none());
        assert!(
            window.try_find("code-new-agent-prompt").is_some(),
            "the form says why and has the words"
        );
        let view = code(&shell, cx);
        assert_eq!(
            view.read(cx).new_agent.prompt.read(cx).value().as_ref(),
            WORDS
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_second_session_in_a_busy_folder_gets_its_own_copy(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // Someone is at work in the folder, as the form would find by itself.
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        code(&shell, cx).update(cx, |view, cx| view.cockpit_show(None, window, cx));
        say(&shell, WORDS, window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        let copies: Vec<bool> = said(&commands)
            .into_iter()
            .filter_map(|command| match command {
                CodeCommand::StartAgent(start) => Some(start.own_copy),
                _ => None,
            })
            .collect();
        assert_eq!(copies, vec![true], "two never write in one folder");
        assert!(
            window.try_find("code-cockpit").is_some(),
            "the Cockpit stays"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_request_does_not_take_the_screen_while_typing(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_cockpit(&shell, window, cx);
        say(&shell, "Add a pho", window, cx);
        happen(&shell, &asks("two", "c2"), cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx), None, "nothing came in front");
        assert!(window.try_find("code-cockpit-calm").is_some());
        assert!(
            window.try_find("code-cockpit-arrival").is_some(),
            "the request is named, and waits to be shown"
        );
        // The rest of the sentence is typed where it was begun.
        window.input("to page", cx);
        frames(window, cx);
        let view = code(&shell, cx);
        let typed = view
            .read(cx)
            .cockpit
            .start_line
            .as_ref()
            .map(|line| line.input.read(cx).value().to_string());
        assert_eq!(typed.as_deref(), Some("Add a photo page"));
        assert_eq!(said(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_phone_open_leaves_the_cockpit_for_the_conversation(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        arrive(
            &shell,
            &CodeEvent::OpenedByPhone {
                session_id: "two".into(),
            },
            cx,
        );
        arrive(
            &shell,
            &CodeEvent::Opened(session(2, "two", "Write the tests", GARDEN)),
            cx,
        );
        frames(window, cx);
        assert!(
            window.try_find("code-cockpit").is_none(),
            "the computer shows what the phone opened"
        );
        assert!(window.try_find("code-composer").is_some());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_phone_open_waits_while_a_hold_is_pending(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        window.click("code-cockpit-allow", cx);
        frames(window, cx);
        assert!(held(&shell, cx).is_some());
        let opened = [
            CodeEvent::OpenedByPhone {
                session_id: "two".into(),
            },
            CodeEvent::Opened(session(2, "two", "Write the tests", GARDEN)),
        ];
        for event in &opened {
            arrive(&shell, event, cx);
        }
        frames(window, cx);
        assert!(
            window.try_find("code-cockpit").is_some(),
            "the line with Cancel stays on the screen"
        );
        assert!(window.try_find("code-cockpit-cancel").is_some());
        assert_eq!(
            held(&shell, cx).map(|(_, commands, _)| commands),
            Some(vec![allow("one", "c1")]),
            "what is held is still held, for the session it was for"
        );
        assert_eq!(said(&commands), Vec::new());
        // Words being typed are the person's own too.
        window.click("code-cockpit-cancel", cx);
        frames(window, cx);
        message_tests::write(&shell, "half a thought", window, cx);
        for event in &opened {
            arrive(&shell, event, cx);
        }
        frames(window, cx);
        assert!(window.try_find("code-cockpit").is_some());
        assert_eq!(message_tests::draft(&shell, "one", cx), "half a thought");
    })
    .expect("the window is open");
}
