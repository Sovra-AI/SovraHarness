//! The Cockpit's message box: a message goes at once and never moves the screen
//! unless it dealt with the session in front; words the card asked for are held
//! like every answer and come back on Cancel; a draft stays with its session.

use super::card_tests::{arm, code, due, ended, front, held, label, started};
use super::tests::{asks, desk, frames, happen, open_cockpit, said};
use super::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, ScrollDelta, TestAppContext, point};
use sovra_core::code::CodeAnswer;

/// Puts a session in front, as a press on its seat does.
pub(super) fn show(shell: &Entity<Shell>, id: &str, window: &mut Window, cx: &mut App) {
    code(shell, cx).update(cx, |view, cx| {
        view.cockpit_show(Some(id.to_owned()), window, cx);
    });
    frames(window, cx);
}

/// Scrolls the page until `id` is inside it, as a person would to press it.
pub(super) fn reveal(window: &mut Window, id: &'static str, cx: &mut App) {
    let step = Pixels::from(40_u32);
    for _ in 0..200 {
        window.render_frame(cx);
        let room = window.find("code-cockpit").bounds();
        let at = window.find(id).bounds();
        let by = if at.bottom() > room.bottom() {
            -step
        } else if at.top() < room.top() {
            step
        } else {
            return;
        };
        window.scroll(
            "code-cockpit",
            ScrollDelta::Pixels(point(Pixels::ZERO, by)),
            cx,
        );
    }
    panic!("{id} never came into the page");
}

/// Gives the box of what is in front the keyboard and types `words` there.
pub(super) fn write(shell: &Entity<Shell>, words: &str, window: &mut Window, cx: &mut App) {
    code(shell, cx).update(cx, |view, cx| view.cockpit_focus_box(window, cx));
    frames(window, cx);
    window.input(words, cx);
    frames(window, cx);
}

/// What the box of `id` holds.
pub(super) fn draft(shell: &Entity<Shell>, id: &str, cx: &App) -> String {
    code(shell, cx)
        .read(cx)
        .drafts
        .get(id)
        .map(|draft| draft.input.read(cx).value().to_string())
        .unwrap_or_default()
}

/// Whether the box of `id` has the keyboard.
pub(super) fn in_box(shell: &Entity<Shell>, id: &str, window: &Window, cx: &App) -> bool {
    code(shell, cx)
        .read(cx)
        .drafts
        .get(id)
        .is_some_and(|draft| draft.input.read(cx).focus_handle(cx).is_focused(window))
}

fn message(id: &str, words: &str) -> CodeCommand {
    CodeCommand::Send {
        session_id: id.into(),
        prompt: words.into(),
    }
}

#[gpui_kit::test]
fn a_message_goes_to_the_session_in_front_at_once(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "one", window, cx);
        assert_eq!(
            label(window, "code-cockpit-target"),
            "To #1 Fix the login page",
            "the box says who it is for"
        );
        write(&shell, "Use the staging server", window, cx);
        assert_eq!(label(window, "code-cockpit-send"), "Send to #1 Claude");
        reveal(window, "code-cockpit-send", cx);
        window.click("code-cockpit-send", cx);
        frames(window, cx);
        assert_eq!(
            said(&commands),
            vec![message("one", "Use the staging server")],
            "sent at once, and once"
        );
        assert_eq!(held(&shell, cx), None, "a message is not held");
        assert_eq!(draft(&shell, "one", cx), "");
        assert_eq!(
            label(window, "code-cockpit-said"),
            "Message sent to #1 Claude."
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_reply_to_the_waiting_session_shows_the_next_and_keeps_the_keyboard_in_the_box(
    cx: &mut TestAppContext,
) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                ended("one", Some("The tests could not start.")),
            ],
            cx,
        );
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "one", window, cx);
        write(&shell, "Try the other port", window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert_eq!(said(&commands), vec![message("one", "Try the other port")]);
        assert_eq!(
            front(&shell, cx).as_deref(),
            Some("two"),
            "the hint dealt with it: the next one that waits is in front"
        );
        assert!(
            in_box(&shell, "two", window, cx),
            "the keyboard stays in the box, now the next session's"
        );
        assert!(
            !code(&shell, cx)
                .read(cx)
                .cockpit
                .card_focus
                .is_focused(window)
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn typing_on_after_send_decides_nothing(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                ended("one", Some("The tests could not start.")),
            ],
            cx,
        );
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "one", window, cx);
        write(&shell, "Try the other port", window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        while commands.try_recv().is_ok() {}
        // Every letter the card of the session now in front would take.
        arm(&shell, cx);
        window.input("ad1 is what I meant", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx),
            None,
            "a letter in a message allows nothing"
        );
        assert_eq!(said(&commands), Vec::new());
        assert_eq!(draft(&shell, "two", cx), "ad1 is what I meant");
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_message_to_a_working_session_stays_put(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        show(&shell, "one", window, cx);
        write(&shell, "Also update the guide", window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert_eq!(
            said(&commands),
            vec![message("one", "Also update the guide")]
        );
        assert_eq!(
            front(&shell, cx).as_deref(),
            Some("one"),
            "a message to a session that does not wait moves nothing"
        );
        assert!(in_box(&shell, "one", window, cx));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_draft_stays_with_its_session(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        write(&shell, "half a thought", window, cx);
        show(&shell, "two", window, cx);
        assert_eq!(
            draft(&shell, "two", cx),
            "",
            "the other session's box is its own"
        );
        reveal(window, "code-cockpit-kept-one", cx);
        assert_eq!(
            label(window, "code-cockpit-kept-one"),
            "Draft kept for #1 Fix the login page. Show that session"
        );
        window.click("code-cockpit-kept-one", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(draft(&shell, "one", cx), "half a thought");
        assert!(window.try_find("code-cockpit-kept-one").is_none());
        assert_eq!(said(&commands), Vec::new(), "nothing of it was sent");
    })
    .expect("the window is open");
}

/// **Tell it what to do instead** on the card of `one`, then the words typed.
fn instead(shell: &Entity<Shell>, words: &str, window: &mut Window, cx: &mut App) {
    arm(shell, cx);
    window.click("code-cockpit-instead", cx);
    frames(window, cx);
    assert_eq!(
        label(window, "code-cockpit-target"),
        "Instead of this step, for #1"
    );
    assert!(
        in_box(shell, "one", window, cx),
        "the box is ready for the words"
    );
    window.input(words, cx);
    frames(window, cx);
}

#[gpui_kit::test]
fn instead_words_reach_another_program_as_a_message(cx: &mut TestAppContext) {
    const WORDS: &str = "Use the test database";
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        instead(&shell, WORDS, window, cx);
        assert_eq!(said(&commands), Vec::new(), "nothing before the words");
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        // Another program is only told no: the words follow as a message.
        let both = vec![
            CodeCommand::Answer {
                session_id: "one".into(),
                call_id: "c1".into(),
                answer: CodeAnswer::Decline,
            },
            message("one", WORDS),
        ];
        assert_eq!(
            held(&shell, cx),
            Some((
                "What to do instead for #1 Claude".to_owned(),
                both.clone(),
                false
            ))
        );
        assert_eq!(said(&commands), Vec::new(), "held, not sent");
        assert_eq!(draft(&shell, "one", cx), "", "out of the box while held");
        assert_eq!(code(&shell, cx).read(cx).cockpit.mode, BoxMode::Message);
        due(&shell, window, cx);
        assert_eq!(said(&commands), both);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn instead_words_come_back_on_cancel(cx: &mut TestAppContext) {
    const WORDS: &str = "Use the test database";
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        instead(&shell, WORDS, window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert!(held(&shell, cx).is_some());
        reveal(window, "code-cockpit-cancel", cx);
        window.click("code-cockpit-cancel", cx);
        frames(window, cx);
        assert_eq!(held(&shell, cx), None);
        assert_eq!(said(&commands), Vec::new(), "nothing was sent");
        assert_eq!(draft(&shell, "one", cx), WORDS, "the words are back");
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        // They are back as what they were: the answer to the step, not a
        // message beside it. Cancelling is how the words get fixed.
        assert_eq!(
            label(window, "code-cockpit-target"),
            "Instead of this step, for #1"
        );
        assert!(in_box(&shell, "one", window, cx));
        window.input(" only", cx);
        frames(window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        let fixed = format!("{WORDS} only");
        assert_eq!(
            held(&shell, cx),
            Some((
                "What to do instead for #1 Claude".to_owned(),
                vec![
                    CodeCommand::Answer {
                        session_id: "one".into(),
                        call_id: "c1".into(),
                        answer: CodeAnswer::Decline,
                    },
                    message("one", &fixed),
                ],
                false
            )),
            "the second Enter answers the step again"
        );
        assert_eq!(said(&commands), Vec::new(), "held, not sent beside it");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_screen_still_changes_after_the_last_one_was_answered_from_the_box(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        instead(&shell, "Use the test database", window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert!(held(&shell, cx).is_some());
        assert_eq!(front(&shell, cx), None, "nothing else waits");
        let view = code(&shell, cx);
        assert!(
            view.read(cx).cockpit_in_line(window, cx),
            "the keyboard stays in a box: the line that starts a session"
        );
        due(&shell, window, cx);
        while commands.try_recv().is_ok() {}
        // The Cockpit put the keyboard there and nothing was typed: the
        // screen says it changes the moment someone asks, and it does.
        happen(&shell, &asks("two", "c2"), cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert!(window.try_find("code-cockpit-arrival").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn an_empty_box_says_why_send_is_not_there(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "one", window, cx);
        assert_eq!(
            label(window, "code-cockpit-send"),
            "Send to #1 Claude, not available: Type a message first"
        );
        reveal(window, "code-cockpit-send", cx);
        window.click("code-cockpit-send", cx);
        frames(window, cx);
        assert_eq!(said(&commands), Vec::new());
        write(&shell, "Hello", window, cx);
        assert_eq!(label(window, "code-cockpit-send"), "Send to #1 Claude");
        // Enter in a box emptied again says so, where a reader hears it.
        code(&shell, cx).update(cx, |view, cx| {
            view.cockpit_send("one", "  ".into(), false, window, cx);
        });
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-said"), "Type a message first.");
        assert_eq!(said(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn what_could_not_be_sent_is_said_under_the_box(cx: &mut TestAppContext) {
    const WHY: &str = "Open this session to use that command.";
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // `one` is the open session; `two` is only in front of the Cockpit.
        happen(&shell, &[started("two", "Go")], cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "two", window, cx);
        write(&shell, "/init", window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert_eq!(said(&commands), Vec::new());
        assert_eq!(label(window, "code-cockpit-notice"), WHY);
        assert!(
            window.try_find("code-error").is_none(),
            "said once, beside the box it was typed in"
        );
        assert_eq!(draft(&shell, "two", cx), "/init", "the words stay");
        let message = window.find("code-cockpit-message").bounds();
        let notice = window.find("code-cockpit-notice").bounds();
        assert!(notice.top() >= message.top() && notice.bottom() <= message.bottom());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_slash_command_runs_as_it_does_in_the_conversation(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "one", window, cx);
        write(&shell, "/goal Ship the page", window, cx);
        window.press("enter", cx);
    })
    .expect("the window is open");
    // What Enter said is heard once this turn of the window is over.
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert_eq!(
            said(&commands),
            vec![CodeCommand::Goal {
                session_id: "one".into(),
                input: "Ship the page".into(),
            }],
            "a goal is set, and nothing is said to the helper as a message"
        );
        let view = code(&shell, cx);
        assert_eq!(
            view.read(cx).cockpit.state.sent,
            None,
            "nothing was sent to it"
        );
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_box_is_before_the_conversation_only_in_a_low_room(cx: &mut TestAppContext) {
    use super::tests::desk_of;
    use gpui_kit::size;
    let below = |window: &Window| {
        let message = window.find("code-cockpit-message").bounds();
        let talk = window.find("code-cockpit-talk").bounds();
        message.top() >= talk.bottom()
    };
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert!(below(window), "under the conversation where there is room");
    })
    .expect("the window is open");
    let low = size(Pixels::from(640_u32), Pixels::from(420_u32));
    let (shell, window, _commands) = desk_of(cx, low, 100);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert!(
            !below(window),
            "a low room is one scroll, with the box before the conversation"
        );
    })
    .expect("the window is open");
}
