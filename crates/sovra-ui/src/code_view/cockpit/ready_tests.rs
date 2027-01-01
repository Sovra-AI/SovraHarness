//! The card of a finished session: a save that fails or cannot be made says
//! why, its last words are read to their end, and work brought into the project
//! stays dealt with.

use super::card_tests::{arm, code, due, ended, front, held, label, started, unsaved};
use super::tests::{asks, desk, frames, happen, open_cockpit, sent};
use super::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, TestAppContext};
use sovra_core::code::cockpit::SETTLE_MS;
use sovra_core::code::{CodeEvent, FileState, GitFile, GitStatus};

/// `one` finished what it was asked, with one file changed and not saved.
fn finished_unsaved(shell: &Entity<Shell>, cx: &mut App) {
    happen(
        shell,
        &[
            started("one", "Add a soup page to the menu"),
            ended("one", None),
            unsaved("one"),
        ],
        cx,
    );
}

#[gpui_kit::test]
fn a_save_that_fails_says_why_and_keeps_the_message(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        finished_unsaved(&shell, cx);
        open_cockpit(&shell, window, cx);
        assert!(window.try_find("code-cockpit-save-failed").is_none());
        let typed = |cx: &App| {
            let view = code(&shell, cx).read(cx);
            view.cockpit
                .save_message
                .as_ref()
                .map(|saving| saving.input.read(cx).value().to_string())
        };
        let input = code(&shell, cx)
            .read(cx)
            .cockpit
            .save_message
            .as_ref()
            .map(|saving| saving.input.clone())
            .expect("the message to save under");
        input.update(cx, |input, cx| {
            input.set_value("Soup page, first draft", window, cx);
        });
        arm(&shell, cx);
        window.click("code-cockpit-save", cx);
        frames(window, cx);
        due(&shell, window, cx);
        assert_eq!(
            sent(&commands),
            vec![CodeCommand::GitCommit {
                session_id: "one".into(),
                message: "Soup page, first draft".into(),
            }]
        );

        // It did not work: the card says why and what to do, a screen reader
        // hears it, and what was typed is still there to save again.
        happen(
            &shell,
            &[CodeEvent::GitFailed {
                session_id: "one".into(),
                message: "Your name is not set for saving".into(),
            }],
            cx,
        );
        frames(window, cx);
        let failed = label(window, "code-cockpit-save-failed");
        assert_eq!(
            failed,
            "That did not work: Your name is not set for saving. Nothing is lost, and the \
             message is kept: press Save changes to try again."
        );
        assert_eq!(label(window, "code-cockpit-said"), failed);
        assert_eq!(typed(cx).as_deref(), Some("Soup page, first draft"));
        assert_eq!(
            label(window, "code-cockpit-save"),
            "Save the changes of #1 Claude",
            "and it can be pressed again"
        );
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));

        // The next report of its changes clears it.
        happen(&shell, &[unsaved("one")], cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-save-failed").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn save_changes_says_why_it_cannot_be_pressed(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // Not looked yet: the first line says so, and so does the button.
        happen(
            &shell,
            &[started("one", "Add a soup page"), ended("one", None)],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(
            label(window, "code-cockpit-card-about"),
            "Checking whether its changes are saved…"
        );
        assert_eq!(
            label(window, "code-cockpit-save"),
            "Save changes, not available: Sovra is still checking whether there is anything \
             to save."
        );
        assert!(window.try_find("code-cockpit-save-message").is_none());

        // Clashing changes: unsaved work beside a button that cannot be
        // pressed says why in sight, with the way on.
        happen(
            &shell,
            &[CodeEvent::Git {
                session_id: "one".into(),
                status: Some(GitStatus {
                    files: vec![GitFile {
                        path: "menu.html".into(),
                        original: None,
                        staged: FileState::Conflicted,
                        unstaged: FileState::Conflicted,
                    }],
                    ..Default::default()
                }),
            }],
            cx,
        );
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-card-about"),
            "Not saved yet: 1 file changed"
        );
        let why = label(window, "code-cockpit-save-why-not");
        assert_eq!(why, rules::files::CLASHING);
        assert_eq!(
            label(window, "code-cockpit-save"),
            format!("Save changes, not available: {why}")
        );
        arm(&shell, cx);
        window.click("code-cockpit-save", cx);
        frames(window, cx);
        assert_eq!((held(&shell, cx), sent(&commands)), (None, Vec::new()));

        // Settled: it can be saved, and the reason is gone.
        happen(&shell, &[unsaved("one")], cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-save-why-not").is_none());
        assert!(window.try_find("code-cockpit-save-message").is_some());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn long_last_words_are_read_to_their_end_in_a_room(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // The board keeps the start of a reply, so what overflows the room is
        // many short lines (or large text in a narrow window).
        let lines: Vec<String> = (1..=60).map(|n| format!("{n}.")).collect();
        happen(
            &shell,
            &[
                started("one", "Add a soup page"),
                CodeEvent::Delta {
                    session_id: "one".into(),
                    thinking: false,
                    text: lines.join("\n"),
                },
                ended("one", None),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        let said = window.find("code-cockpit-it-said");
        assert!(
            said.label().unwrap_or_default().ends_with("\n60."),
            "all of it is there to read: {:?}",
            said.label()
        );
        assert!(window.try_find("code-cockpit-it-said-cut").is_none());
        let room = said.bounds();
        let page = window.find("code-cockpit").bounds();
        assert!(
            room.size.height < page.size.height,
            "it scrolls in a room of its own: {room:?} in {page:?}"
        );
        assert_eq!(label(window, "code-cockpit-it-said-more"), waiting::MORE);
        // The keyboard stops there, since there is something to scroll.
        let stop = code(&shell, cx)
            .read(cx)
            .cockpit
            .it_said
            .as_ref()
            .map(|room| room.focus.clone())
            .expect("the room of what it said");
        stop.focus(window, cx);
        frames(window, cx);
        assert!(stop.is_focused(window));
        window.dispatch_action(Box::new(PanePageDown), cx);
    })
    .expect("the window is open");
    // The key is taken once the window is let go of.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        let scrolled = code(&shell, cx)
            .read(cx)
            .cockpit
            .it_said
            .as_ref()
            .map(|room| room.scroll.offset().y);
        assert!(
            scrolled.is_some_and(|y| y < Pixels::ZERO),
            "Page Down reads on: {scrolled:?}"
        );
        // The header above stays its few lines, so the card is still in sight.
        let page = window.find("code-cockpit").bounds();
        let room = window.find("code-cockpit-it-said").bounds();
        assert!(
            room.top() >= page.top() && room.bottom() <= page.bottom(),
            "many short lines do not push the card off the page: {room:?} in {page:?}"
        );
        // Read to its end, it no longer says there is more.
        window.scroll(
            "code-cockpit-it-said",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                Pixels::ZERO,
                -Pixels::from(100_000_u32),
            )),
            cx,
        );
        frames(window, cx);
        assert!(window.try_find("code-cockpit-it-said-more").is_none());

        // A reply longer than the card keeps says so, and where the rest is.
        happen(
            &shell,
            &[
                started("one", "Add a soup page"),
                CodeEvent::Delta {
                    session_id: "one".into(),
                    thinking: false,
                    text: "I looked at the menu again. ".repeat(40),
                },
                ended("one", None),
            ],
            cx,
        );
        frames(window, cx);
        assert!(
            label(window, "code-cockpit-it-said-cut").contains("full conversation"),
            "{}",
            label(window, "code-cockpit-it-said-cut")
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_question_before_bringing_in_closes_when_another_is_in_front(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go"), ended("one", None)], cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        let view = code(&shell, cx);
        // Bring into project was pressed on its card: the question stands open.
        view.update(cx, |view, cx| {
            view.confirm_bring = Some("one".into());
            cx.notify();
        });
        frames(window, cx);
        assert_eq!(view.read(cx).confirm_bring.as_deref(), Some("one"));

        // They step away to all sessions without answering it.
        view.update(cx, |view, cx| view.cockpit_show(None, window, cx));
        frames(window, cx);
        assert_eq!(
            view.read(cx).confirm_bring,
            None,
            "it is not left open behind what is on screen"
        );

        // So a new request takes the clear screen, as it does with nothing open.
        happen(&shell, &asks("two", "c2"), cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));

        // And back on the first, nothing stands one press from going in.
        view.update(cx, |view, cx| {
            view.cockpit_show(Some("one".into()), window, cx);
        });
        frames(window, cx);
        assert!(window.try_find("code-bring-question-one").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn work_brought_into_the_project_does_not_come_back_as_waiting(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                ended("one", None),
                started("two", "Go"),
                ended("two", None),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        let view = code(&shell, cx);
        // Its work went into the project, in the moment after the screen moved:
        // the person confirmed that themselves, so it still counts.
        let into_project = CodeEvent::BroughtIn {
            session_id: "one".into(),
            into: "main".into(),
        };
        happen(&shell, std::slice::from_ref(&into_project), cx);
        view.update(cx, |view, cx| {
            view.cockpit.brought_in.push("one".into());
            cx.notify();
        });
        frames(window, cx);
        let seen = CodeCommand::Seen {
            session_id: "one".into(),
        };
        assert_eq!(
            sent(&commands),
            vec![seen],
            "it is marked as looked at, as Leave it for now does"
        );
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));

        // The runtime answers, and long after the moment the Cockpit keeps
        // something back by itself, it still does not wait.
        happen(
            &shell,
            &[CodeEvent::Seen {
                session_id: "one".into(),
            }],
            cx,
        );
        frames(window, cx);
        let waits = view.update(cx, |view, cx| {
            let later = Timestamp(crate::notifications_view::now().millis() + SETTLE_MS + 1_000);
            let shell = view.shell.upgrade().expect("the shell");
            let code = &shell.read(cx).state.code;
            let cards = here(code);
            view.cockpit
                .state
                .step(Input::Tick, &cards, Busy::default(), later);
            view.cockpit
                .state
                .queue(&cards)
                .into_iter()
                .map(|waiting| match waiting.item {
                    Item::Session(id) => id,
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(waits, vec!["two".to_owned()]);
        assert_eq!(view.read(cx).cockpit.state.arrival, None);
    })
    .expect("the window is open");
}
