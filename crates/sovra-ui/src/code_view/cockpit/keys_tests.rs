//! The Cockpit from the keyboard: a letter answers the card only while the card
//! itself has the keyboard, never while something is typed, and never in the
//! moment after the screen moved.

use super::card_tests::{arm, code, ended, front, held, label, started, unsaved};
use super::message_tests::{draft, in_box, show, write};
use super::tests::{allow, asks, desk, frames, happen, open_cockpit, said};
use super::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use sovra_core::code::question::{QuestionOption, QuestionPrompt};
use sovra_core::code::{CodeAnswer, CodeEvent};

/// Gives the card the keyboard, as a decision made on it does.
fn on_card(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    let view = code(shell, cx);
    let card = view.read(cx).cockpit.card_focus.clone();
    card.focus(window, cx);
    frames(window, cx);
    assert!(view.read(cx).cockpit.card_focus.is_focused(window));
}

fn part(header: &str, question: &str) -> QuestionPrompt {
    QuestionPrompt {
        header: header.into(),
        question: question.into(),
        options: vec![
            QuestionOption {
                label: "Green".into(),
                description: String::new(),
            },
            QuestionOption {
                label: "Blue".into(),
                description: String::new(),
            },
        ],
        multiple: false,
    }
}

#[gpui_kit::test]
fn a_key_allows_the_step_in_front(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        on_card(&shell, window, cx);
        window.press("a", cx);
        frames(window, cx);
        assert_eq!(said(&commands), Vec::new(), "held, not sent");
        assert_eq!(
            held(&shell, cx),
            Some((
                "Allow once for #1 Claude".to_owned(),
                vec![allow("one", "c1")],
                false
            ))
        );
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        // Z takes it back at once: that is what the moment is for.
        window.press("z", cx);
        frames(window, cx);
        assert_eq!(held(&shell, cx), None);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        // D says no, J and K step through what waits.
        arm(&shell, cx);
        on_card(&shell, window, cx);
        window.press("j", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        window.press("k", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        arm(&shell, cx);
        on_card(&shell, window, cx);
        window.press("d", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx).map(|(label, commands, _)| (label, commands)),
            Some((
                "Deny for #1 Claude".to_owned(),
                vec![CodeCommand::Answer {
                    session_id: "one".into(),
                    call_id: "c1".into(),
                    answer: CodeAnswer::Decline,
                }]
            ))
        );
        assert_eq!(said(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_number_picks_an_answer(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                CodeEvent::Question {
                    session_id: "one".into(),
                    call_id: "q1".into(),
                    questions: Some(vec![part("Colour", "Which colour?")]),
                },
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        on_card(&shell, window, cx);
        // There is no ninth answer: the key does nothing.
        window.press("9", cx);
        frames(window, cx);
        assert_eq!(held(&shell, cx), None);
        window.press("2", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx).map(|(label, _, _)| label).as_deref(),
            Some("Answer “Blue” for #1 Claude")
        );
        assert_eq!(said(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn letters_typed_in_the_box_decide_nothing(cx: &mut TestAppContext) {
    const LETTERS: &str = "adi1jkrzensb A";
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        write(&shell, LETTERS, window, cx);
        assert_eq!(draft(&shell, "one", cx), LETTERS, "every letter is typed");
        assert_eq!(held(&shell, cx), None);
        assert_eq!(said(&commands), Vec::new());
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert!(
            window.try_find("code-cockpit").is_some(),
            "N opened nothing"
        );
        assert!(in_box(&shell, "one", window, cx));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn letters_typed_in_the_question_reply_box_decide_nothing(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                CodeEvent::Question {
                    session_id: "one".into(),
                    call_id: "q1".into(),
                    questions: Some(vec![
                        part("Colour", "Which colour?"),
                        part("Size", "How big?"),
                    ]),
                },
            ],
            cx,
        );
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        // The box for an own answer is among the card's words.
        window.click("code-question-0-own", cx);
        frames(window, cx);
        window.input("ad12jkzn", cx);
        frames(window, cx);
        let view = code(&shell, cx);
        assert_eq!(
            view.read(cx).reply.read(cx).value().as_ref(),
            "ad12jkzn",
            "every letter is typed"
        );
        assert_eq!(held(&shell, cx), None);
        assert_eq!(said(&commands), Vec::new());
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        // With the keyboard on that card itself, no letter is taken either:
        // a box stands inside it.
        on_card(&shell, window, cx);
        window.press("j", cx);
        window.press("1", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(held(&shell, cx), None);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn letters_typed_in_saves_as_decide_nothing(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[started("one", "Go"), ended("one", None), unsaved("one")],
            cx,
        );
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        code(&shell, cx).update(cx, |view, cx| {
            view.cockpit_show(Some("one".into()), window, cx);
        });
        frames(window, cx);
        arm(&shell, cx);
        window.click("code-cockpit-save-message", cx);
        frames(window, cx);
        window.input(" sbjkzn", cx);
        frames(window, cx);
        assert_eq!(held(&shell, cx), None, "S in the message saves nothing");
        assert_eq!(said(&commands), Vec::new());
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert!(window.try_find("code-bring-question-one").is_none());
        assert!(window.try_find("code-cockpit").is_some());
        // On the card itself S is Save changes, held like the button.
        on_card(&shell, window, cx);
        window.press("s", cx);
        frames(window, cx);
        assert!(
            matches!(
                held(&shell, cx),
                Some((label, commands, true))
                    if label == "Save changes for #1 Claude"
                        && matches!(commands.as_slice(), [CodeCommand::GitCommit { .. }])
            ),
            "{:?}",
            held(&shell, cx)
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn enter_on_a_focused_deny_button_denies(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        on_card(&shell, window, cx);
        // Enter on the card itself is no shortcut: it answers nothing.
        window.press("enter", cx);
        frames(window, cx);
        assert_eq!(held(&shell, cx), None);
        // Tab goes through the answers in reading order; Deny is the last.
        for _ in 0..4 {
            window.press("tab", cx);
        }
        // A letter with the keyboard on a button is not the card's.
        window.press("a", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx),
            None,
            "A on a focused button allows nothing"
        );
        window.press("enter", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx).map(|(label, commands, _)| (label, commands)),
            Some((
                "Deny for #1 Claude".to_owned(),
                vec![CodeCommand::Answer {
                    session_id: "one".into(),
                    call_id: "c1".into(),
                    answer: CodeAnswer::Decline,
                }]
            ))
        );
        assert_eq!(said(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_key_pressed_straight_after_an_advance_is_ignored(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        on_card(&shell, window, cx);
        window.press("a", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        // A second A, meant for the first session, lands on the second.
        on_card(&shell, window, cx);
        window.press("a", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx).map(|(label, _, _)| label).as_deref(),
            Some("Allow once for #1 Claude"),
            "only the first is held"
        );
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert_eq!(label(window, "code-cockpit-said"), decide::TOO_SOON);
        assert_eq!(said(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn escape_returns_from_the_box_to_the_card(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        on_card(&shell, window, cx);
        // I: what to do instead. The box takes the keyboard for the words.
        window.press("i", cx);
        frames(window, cx);
        assert!(in_box(&shell, "one", window, cx));
        assert_eq!(
            label(window, "code-cockpit-target"),
            "Instead of this step, for #1"
        );
        window.input("Use the", cx);
        window.press("escape", cx);
        frames(window, cx);
        let view = code(&shell, cx);
        assert!(
            view.read(cx).cockpit.card_focus.is_focused(window),
            "the keyboard is back on the card"
        );
        assert_eq!(view.read(cx).cockpit.mode, BoxMode::Message);
        assert_eq!(
            label(window, "code-cockpit-target"),
            "To #1 Fix the login page"
        );
        assert_eq!(draft(&shell, "one", cx), "Use the", "what was typed stays");
        assert_eq!(said(&commands), Vec::new());
        // R goes back to the box, for a message.
        window.press("r", cx);
        frames(window, cx);
        assert!(in_box(&shell, "one", window, cx));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn n_opens_new_session(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // Nothing waits: the list of sessions takes the keys.
        open_cockpit(&shell, window, cx);
        on_card(&shell, window, cx);
        window.press("n", cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit").is_none());
        assert!(
            window.try_find("code-new-agent-prompt").is_some(),
            "the form to start a session is open"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_keys_are_named_under_a_wide_page_only(cx: &mut TestAppContext) {
    use super::tests::desk_of;
    use gpui_kit::{Pixels, size};
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert!(
            window.try_find("code-cockpit-keys").is_none(),
            "an ordinary window with the list of projects open has no room to spare"
        );
    })
    .expect("the window is open");
    let wide = size(Pixels::from(2560_u32), Pixels::from(1440_u32));
    let (shell, window, _commands) = desk_of(cx, wide, 100);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-keys"),
            "Keys, with the keyboard on the card: A allow, D deny, J K next, previous, \
             R reply, N new session, Z cancel or go back. 2 sessions."
        );
    })
    .expect("the window is open");
}

/// A wide window, where the keys are named.
fn wide_desk(
    cx: &mut TestAppContext,
) -> (
    Entity<Shell>,
    gpui_kit::WindowHandle<gpui_kit::component::Root>,
    async_channel::Receiver<Command>,
) {
    use gpui_kit::{Pixels, size};
    let wide = size(Pixels::from(2560_u32), Pixels::from(1440_u32));
    tests::desk_of(cx, wide, 100)
}

#[gpui_kit::test]
fn only_the_keys_that_work_on_what_is_in_front_are_named(cx: &mut TestAppContext) {
    let (shell, window, _commands) = wide_desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // Nothing waits: nothing to allow, deny or pick.
        open_cockpit(&shell, window, cx);
        assert!(window.try_find("code-cockpit-calm").is_some());
        assert_eq!(
            label(window, "code-cockpit-keys"),
            "Keys, with the keyboard on the list of sessions: J K show what waits, \
             R write what to start, N new session, Z cancel or go back. 2 sessions."
        );
        // A session at work has no answers either.
        happen(&shell, &[started("one", "Go")], cx);
        show(&shell, "one", window, cx);
        assert_eq!(
            label(window, "code-cockpit-keys"),
            "Keys, with the keyboard on the card: J K next, previous, R reply, \
             N new session, Z cancel or go back. 2 sessions."
        );
        // Finished with changes: S saves them.
        happen(&shell, &[ended("one", None), unsaved("one")], cx);
        frames(window, cx);
        let keys = label(window, "code-cockpit-keys");
        assert!(keys.contains("the card: S save changes, J K"), "{keys}");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_question_with_several_parts_names_no_keys(cx: &mut TestAppContext) {
    let (shell, window, _commands) = wide_desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                CodeEvent::Question {
                    session_id: "one".into(),
                    call_id: "q1".into(),
                    questions: Some(vec![
                        part("Colour", "Which colour?"),
                        part("Size", "How big?"),
                    ]),
                },
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert!(
            window.try_find("code-cockpit-keys").is_none(),
            "its card holds a text box and takes no letters: none is promised"
        );
        // One part: its answers are picked by number.
        happen(
            &shell,
            &[
                started("two", "Go"),
                CodeEvent::Question {
                    session_id: "two".into(),
                    call_id: "q2".into(),
                    questions: Some(vec![part("Colour", "Which colour?")]),
                },
            ],
            cx,
        );
        show(&shell, "two", window, cx);
        let keys = label(window, "code-cockpit-keys");
        // Each answer's number is named, and no number without an answer.
        assert!(
            keys.contains("the card: 1 2 pick an answer, J K next, previous"),
            "{keys}"
        );
        assert!(keys.ends_with("2 sessions."), "{keys}");
    })
    .expect("the window is open");
}
