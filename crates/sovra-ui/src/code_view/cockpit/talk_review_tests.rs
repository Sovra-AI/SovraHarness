//! What a second read of the conversation against the drawing put right: a
//! recorded time is written once the person's clock is known, the switch and
//! the line of who is next keep the drawing's heights, and what is said of a
//! session that said nothing starts where its words would.

use super::super::card_tests::{code, front, label, started};
use super::super::tests::{asking, desk, frames, happen, open_cockpit};
use super::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, TestAppContext};
use sovra_core::code::CodeEvent;
use sovra_core::{LocalZone, Timestamp};

/// Twenty to eleven in the morning of some day, where the clock is UTC.
const MORNING: Timestamp = Timestamp(20_000 * 86_400_000 + (10 * 60 + 38) * 60_000);

fn said(id: &str, text: &str) -> CodeEvent {
    CodeEvent::Delta {
        session_id: id.into(),
        thinking: false,
        text: text.into(),
    }
}

#[gpui_kit::test]
fn a_recorded_time_is_written_once_the_clock_is_known(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // The time of day is recorded, but not yet where the person is.
        shell.update(cx, |shell, _| {
            shell.state.local_zone = None;
            shell.state.code.clock = MORNING;
        });
        happen(
            &shell,
            &[
                started("one", "Fix the login form"),
                said("one", "On it."),
                CodeEvent::Call {
                    session_id: "one".into(),
                    call: asking("c1", "Run make bake"),
                },
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        let reply = label(window, "code-cockpit-caption-1");
        assert!(!reply.contains(':'), "no time without a clock: {reply}");

        // The clock arrives and nothing more is said: the rows that were
        // drawn are the ones that get their time.
        shell.update(cx, |shell, cx| {
            shell.state.local_zone = Some(LocalZone::utc());
            cx.notify();
        });
        code(&shell, cx).update(cx, |_, cx| cx.notify());
        frames(window, cx);
        let reply = label(window, "code-cockpit-caption-1");
        assert!(reply.ends_with(" · 10:38"), "{reply}");
        let yours = label(window, "code-cockpit-caption-0");
        assert!(
            yours.starts_with("You to #1 ") && yours.ends_with(" · 10:38"),
            "{yours}"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_switch_and_the_line_of_who_is_next_keep_their_heights(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                CodeEvent::Call {
                    session_id: "one".into(),
                    call: asking("c1", "Run make bake"),
                },
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        let t = design::tokens(cx);
        let rem = window.rem_size();
        let one = Pixels::from(1_u32);
        let high = t.cockpit.switch_height.to_pixels(rem);
        for choice in ["code-cockpit-everyone", "code-cockpit-only"] {
            let at = window.find(choice).bounds();
            assert!((at.size.height - high).abs() <= one, "{choice}: {at:?}");
        }
        assert_eq!(label(window, "code-cockpit-everyone"), "Everyone");
        assert_eq!(label(window, "code-cockpit-only"), "Only #1");
        // Nobody else waits: the line is as high as when it names someone.
        assert_eq!(
            label(window, "code-cockpit-next-up"),
            "After this, nothing else needs you."
        );
        let line = window.find("code-cockpit-next-up").bounds();
        let least = t.cockpit.pill_height.to_pixels(rem);
        assert!(line.size.height >= least - one, "{line:?}");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn what_is_said_of_a_silent_session_starts_where_its_words_would(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go"), said("one", "Gone.")], cx);
        open_cockpit(&shell, window, cx);
        // Two said nothing since Sovra started.
        let view = code(&shell, cx);
        view.update(cx, |view, cx| {
            view.cockpit_show(Some("two".into()), window, cx);
        });
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        let t = design::tokens(cx);
        let rem = window.rem_size();
        let log = window.find("code-cockpit-conversation").bounds();
        let quiet = window.find("code-cockpit-talk-empty").bounds();
        let edge = log.left() + t.chat.avatar.to_pixels(rem) + t.cockpit.inset.to_pixels(rem);
        let one = Pixels::from(1_u32);
        assert!(
            (quiet.left() - edge).abs() <= one,
            "{quiet:?} starts at {edge:?} in {log:?}"
        );
        assert!(quiet.right() <= log.right() + one, "{quiet:?} in {log:?}");
    })
    .expect("the window is open");
}
