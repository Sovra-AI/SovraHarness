//! The conversation as the drawing's chat: the switch between every session
//! and the one in front, another session's line that shows it, the person's
//! own bubble at the far side, who is next, and a time only where one was
//! recorded. At the smallest window, a wide one and double text size nothing
//! is wider than the page.

use super::super::card_tests::{code, ended, front, label, started};
use super::super::tests::{asking, desk, desk_of, frames, happen, open_cockpit};
use super::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, TestAppContext, size};
use sovra_core::code::CodeEvent;
use sovra_core::{LocalZone, Timestamp};

/// Twenty to eleven in the morning of some day, where the clock is UTC.
const MORNING: Timestamp = Timestamp(20_000 * 86_400_000 + (10 * 60 + 38) * 60_000);

const LONG: &str = "Please make the heading of the garden page larger, move the picture of the \
    beans under it, and say in one line what you changed so that I can tell the others about it \
    before the meeting this afternoon.";

fn said(id: &str, text: &str) -> CodeEvent {
    CodeEvent::Delta {
        session_id: id.into(),
        thinking: false,
        text: text.into(),
    }
}

/// `one` was told something, answered and waits to run a step; `two` was told
/// something and finished.
fn both_talked(shell: &Entity<Shell>, cx: &mut App) {
    happen(
        shell,
        &[
            started("two", "Write the tests for the seed list"),
            said("two", "The tests are written."),
            ended("two", None),
            started("one", LONG),
            said("one", "On it."),
            CodeEvent::Call {
                session_id: "one".into(),
                call: asking("c1", "Run make bake"),
            },
        ],
        cx,
    );
}

/// The lines of other sessions under `id`: the row's id, whose it is, and its
/// time.
fn others(shell: &Entity<Shell>, id: &str, cx: &App) -> Vec<(String, String, Option<String>)> {
    let view = code(shell, cx);
    let view = view.read(cx);
    let Some(talk) = view.cockpit.talks.get(id) else {
        return Vec::new();
    };
    talk.rows
        .iter()
        .filter_map(|row| match row {
            Row::Other {
                session,
                seq,
                who,
                at,
                ..
            } => Some((
                format!("code-cockpit-row-{session}-{seq}"),
                who.to_string(),
                at.as_ref().map(ToString::to_string),
            )),
            Row::Line { .. } | Row::Steps { .. } | Row::Above | Row::Divider(_) => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_switch_changes_the_rows_and_what_the_heading_says(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        both_talked(&shell, cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        // Every session is what the page starts with.
        assert_eq!(
            label(window, "code-cockpit-talk"),
            "Conversation · every session, in time order"
        );
        assert_eq!(label(window, "code-cockpit-everyone"), "Everyone");
        assert_eq!(label(window, "code-cockpit-only"), "Only #1");
        let lines = others(&shell, "one", cx);
        assert_eq!(
            lines.len(),
            2,
            "what two was told and what it wrote: {lines:?}"
        );
        assert_eq!(lines[0].1, "You to #2 Write the tests");
        assert_eq!(lines[1].1, "#2 Write the tests");
        assert!(window.try_find(lines[0].0.clone()).is_some());
        // The session in front is whole among them.
        assert!(window.try_find("code-cockpit-bubble-0").is_some());
        assert!(window.try_find("code-cockpit-mark-1").is_some());

        window.click("code-cockpit-only", cx);
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-talk"),
            "Conversation · only #1 Claude"
        );
        assert_eq!(others(&shell, "one", cx).len(), 0);
        assert!(window.try_find(lines[0].0.clone()).is_none());
        assert!(window.try_find("code-cockpit-bubble-0").is_some());
        // It is kept while another session is in front and back again.
        let view = code(&shell, cx);
        view.update(cx, |view, cx| {
            view.cockpit_show(Some("two".into()), window, cx);
        });
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-only"), "Only #2");
        assert_eq!(
            label(window, "code-cockpit-talk"),
            "Conversation · only #2 Claude"
        );
        assert_eq!(others(&shell, "two", cx).len(), 0);

        window.click("code-cockpit-everyone", cx);
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-talk"),
            "Conversation · every session, in time order"
        );
        assert_ne!(
            others(&shell, "two", cx).len(),
            0,
            "one's lines stand among two's rows"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn pressing_another_sessions_line_shows_that_session(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        both_talked(&shell, cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        let lines = others(&shell, "one", cx);
        let line = lines.last().expect("a line of two").0.clone();
        let says = window
            .find(line.clone())
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(
            says.starts_with("#2 Write the tests: The tests are written.")
                && says.ends_with("Show #2 Claude"),
            "{says}"
        );
        window.click(line, cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        // Now two is whole and one is lines.
        assert!(
            others(&shell, "two", cx)
                .iter()
                .all(|(id, _, _)| id.starts_with("code-cockpit-row-one-")),
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_persons_bubble_is_at_the_far_side_and_capped(cx: &mut TestAppContext) {
    for (across, down, scale) in [(1280_u32, 820_u32, 100_u16), (2560, 1440, 100)] {
        let room = size(Pixels::from(across), Pixels::from(down));
        let (shell, window, _commands) = desk_of(cx, room, scale);
        cx.update_window(window.into(), |_, window, cx| {
            both_talked(&shell, cx);
            open_cockpit(&shell, window, cx);
            frames(window, cx);
            let log = window.find("code-cockpit-conversation").bounds();
            let bubble = window.find("code-cockpit-bubble-0").bounds();
            let cap = design::tokens(cx)
                .cockpit
                .bubble_width
                .to_pixels(window.rem_size());
            let one = Pixels::from(1_u32);
            assert!(
                (bubble.right() - log.right()).abs() <= one,
                "at the far side at {across}: {bubble:?} in {log:?}"
            );
            assert!(
                bubble.size.width <= cap + one,
                "no wider than a message is read at, at {across}: {bubble:?}"
            );
            assert!(
                bubble.left() > log.left() + cap * 0.2,
                "and not across the whole column at {across}: {bubble:?} in {log:?}"
            );
            // What the session wrote starts at the near side, under its mark.
            let mark = window.find("code-cockpit-mark-1").bounds();
            assert!(
                (mark.left() - log.left()).abs() <= one,
                "{mark:?} in {log:?}"
            );
            // Every row shares the column: a reply is as wide as it is.
            let column = design::tokens(cx)
                .cockpit
                .column_width
                .to_pixels(window.rem_size());
            assert!(log.size.width <= column + one, "{log:?}");
        })
        .expect("the window is open");
    }
}

#[gpui_kit::test]
fn nothing_is_wider_than_the_page_when_small_or_at_double_text(cx: &mut TestAppContext) {
    for (across, down, scale) in [
        (640_u32, 420_u32, 100_u16),
        (640, 420, 200),
        (1280, 820, 200),
        (2560, 1440, 100),
    ] {
        let room = size(Pixels::from(across), Pixels::from(down));
        let (shell, window, _commands) = desk_of(cx, room, scale);
        cx.update_window(window.into(), |_, window, cx| {
            both_talked(&shell, cx);
            // A second request, so someone is next.
            happen(
                &shell,
                &[
                    started("two", LONG),
                    CodeEvent::Call {
                        session_id: "two".into(),
                        call: asking("c2", "Run the whole test suite and the linter after it"),
                    },
                ],
                cx,
            );
            open_cockpit(&shell, window, cx);
            frames(window, cx);
            let page = window.find("code-cockpit").bounds();
            let one = Pixels::from(1_u32);
            let mut parts: Vec<String> = [
                "code-cockpit-talk",
                "code-cockpit-switch",
                "code-cockpit-everyone",
                "code-cockpit-only",
                "code-cockpit-conversation",
                "code-cockpit-bubble-0",
                "code-cockpit-caption-0",
                "code-cockpit-caption-1",
                "code-cockpit-mark-1",
                "code-cockpit-talk-above",
                "code-cockpit-next-up",
            ]
            .map(str::to_owned)
            .to_vec();
            let lines = others(&shell, "one", cx);
            assert_ne!(lines.len(), 0);
            parts.extend(lines.into_iter().map(|(id, _, _)| id));
            for part in parts {
                let at = window
                    .try_find(part.clone())
                    .unwrap_or_else(|| panic!("{part} is drawn at {across}x{down} {scale}%"))
                    .bounds();
                assert!(
                    at.left() >= page.left() - one && at.right() <= page.right() + one,
                    "{part} is inside the page at {across}x{down} {scale}%: {at:?} in {page:?}"
                );
                assert!(
                    at.size.width > Pixels::ZERO && at.size.height > Pixels::ZERO,
                    "{part} has room at {across}x{down} {scale}%: {at:?}"
                );
            }
        })
        .expect("the window is open");
    }
}

#[gpui_kit::test]
fn a_time_stands_only_where_one_was_recorded(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // Nothing set the clock: what is said now has no time.
        both_talked(&shell, cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-caption-0"),
            "You to #1 Fix the login page"
        );
        let reply = label(window, "code-cockpit-caption-1");
        assert!(reply.starts_with("#1 Claude · "), "{reply}");
        assert!(!reply.contains(':'), "no time was made up: {reply}");
        let lines = others(&shell, "one", cx);
        assert!(lines.iter().all(|(_, _, at)| at.is_none()), "{lines:?}");
        // Two sessions with no times: no order between them is claimed.
        assert_eq!(
            label(window, "code-cockpit-earlier"),
            "Earlier, time not recorded"
        );

        // From here on the clock is known, and where the person is.
        shell.update(cx, |shell, _| {
            shell.state.local_zone = Some(LocalZone::utc());
            shell.state.code.clock = MORNING;
        });
        happen(
            &shell,
            &[
                started("two", "And the guide"),
                CodeEvent::TurnEnded {
                    session_id: "one".into(),
                    error: None,
                    undoable: false,
                },
                started("one", "Thank you"),
                said("one", "Gladly."),
            ],
            cx,
        );
        frames(window, cx);
        let lines = others(&shell, "one", cx);
        assert_eq!(
            lines
                .last()
                .map(|(_, who, at)| (who.as_str(), at.as_deref())),
            Some(("You to #2 Write the tests", Some("10:38"))),
            "{lines:?}"
        );
        let view = code(&shell, cx);
        let view = view.read(cx);
        let timed: Vec<String> = view.cockpit.talks["one"]
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Line {
                    line, at: Some(at), ..
                } => Some(format!("{} at {at}", line.key)),
                Row::Line { at: None, .. }
                | Row::Steps { .. }
                | Row::Above
                | Row::Other { .. }
                | Row::Divider(_) => None,
            })
            .collect();
        assert_ne!(timed.len(), 0, "the new rows have their time");
        assert!(
            timed.iter().all(|row| row.ends_with("at 10:38")),
            "{timed:?}"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_line_under_the_rows_names_who_is_next(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        both_talked(&shell, cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        let next = label(window, "code-cockpit-next-up");
        assert!(
            next.starts_with("Next: #2 Claude. Finished") && next.ends_with("Show it"),
            "{next}"
        );
        let rows = window.find("code-cockpit-conversation").bounds();
        let line = window.find("code-cockpit-next-up").bounds();
        assert!(line.top() >= rows.bottom() - Pixels::from(1_u32));
        window.click("code-cockpit-next-up", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        // One still waits behind two.
        assert!(label(window, "code-cockpit-next-up").starts_with("Next: #1 Claude. "));
    })
    .expect("the window is open");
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
        assert_eq!(
            label(window, "code-cockpit-next-up"),
            "After this, nothing else needs you."
        );
    })
    .expect("the window is open");
}
