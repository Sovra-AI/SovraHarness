//! The conversation under the card: compact rows from the session's live tail,
//! runs of steps that open, and a reading place of its own for each session.

use super::super::card_tests::{code, ended, front, label, started};
use super::super::tests::{asking, desk, frames, happen, open_cockpit, sent};
use super::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, TestAppContext};
use sovra_core::code::{CallState, CodeEvent};

const PRINTED: &str = "npm ERR! 41 lines of what the command printed";

fn said(id: &str, text: &str) -> CodeEvent {
    CodeEvent::Delta {
        session_id: id.into(),
        thinking: false,
        text: text.into(),
    }
}

/// A step of `id` that ran and printed something.
fn ran(id: &str, call: &str, summary: &str) -> CodeEvent {
    let mut step = asking(call, summary);
    step.state = CallState::Done;
    step.output = PRINTED.into();
    CodeEvent::Call {
        session_id: id.into(),
        call: step,
    }
}

fn waits(id: &str, call: &str, summary: &str) -> CodeEvent {
    CodeEvent::Call {
        session_id: id.into(),
        call: asking(call, summary),
    }
}

/// `one` was told something, answered, took two steps, wrote again and now
/// waits to run a third.
fn worked(shell: &Entity<Shell>, cx: &mut App) {
    happen(
        shell,
        &[
            started("one", "Fix the login form"),
            said("one", "On it."),
            ran("one", "s1", "Run npm install"),
            ran("one", "s2", "Run npm test"),
            said("one", "The tests pass now."),
            waits("one", "c1", "Run make bake"),
        ],
        cx,
    );
}

/// The rows of `id`'s own conversation as plain words, without the lines of
/// other sessions that stand among them.
fn rows(shell: &Entity<Shell>, id: &str, cx: &App) -> Vec<String> {
    let view = code(shell, cx);
    let view = view.read(cx);
    let Some(talk) = view.cockpit.talks.get(id) else {
        return Vec::new();
    };
    talk.rows
        .iter()
        .filter_map(|row| match row {
            Row::Line { line, you, .. } => {
                Some(format!("{}{}", if *you { "You: " } else { "" }, line.text))
            }
            Row::Steps { words, steps, .. } => Some(match steps {
                Some(steps) => format!(
                    "{words} [{}]",
                    steps
                        .iter()
                        .map(|(step, _)| step.to_string())
                        .collect::<Vec<_>>()
                        .join(" | ")
                ),
                None => words.clone(),
            }),
            Row::Above => Some("above".to_owned()),
            Row::Other { .. } | Row::Divider(_) => None,
        })
        .collect()
}

/// Scrolls the conversation until `id` is inside its room, and the page until
/// that is on it: the rows follow their end, so a row before it can stand
/// above what the room shows, and under a tall card the room's own end can be
/// below the page's.
fn see(window: &mut Window, id: &'static str, cx: &mut App) {
    for _ in 0..8 {
        let room = window.find("code-cockpit-conversation").bounds();
        let row = window.find(id).bounds();
        let by = if row.top() < room.top() {
            room.top() - row.top() + Pixels::from(8_u32)
        } else if row.bottom() > room.bottom() {
            room.bottom() - row.bottom() - Pixels::from(8_u32)
        } else {
            break;
        };
        window.scroll(
            "code-cockpit-conversation",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(Pixels::ZERO, by)),
            cx,
        );
        frames(window, cx);
    }
    message_tests::reveal(window, id, cx);
}

#[gpui_kit::test]
fn the_conversation_shows_compact_rows_and_no_console_output(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        worked(&shell, cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(
            label(window, "code-cockpit-talk"),
            "Conversation · every session, in time order"
        );
        let shown = rows(&shell, "one", cx);
        assert_eq!(shown.len(), 5, "{shown:?}");
        assert!(shown[0].starts_with("You: Fix the login form"), "{shown:?}");
        assert!(shown[1].starts_with("On it"), "{shown:?}");
        assert!(shown[2].starts_with("Took 2 steps · last: "), "{shown:?}");
        assert!(shown[3].starts_with("The tests pass now"), "{shown:?}");
        assert_eq!(shown[4], "above");
        assert!(
            shown.iter().all(|row| !row.contains("npm ERR")),
            "what a command printed is never drawn: {shown:?}"
        );
        let log = label(window, "code-cockpit-conversation");
        assert!(
            log.starts_with("Latest from #1 Claude: The tests pass now"),
            "{log}"
        );
        assert!(window.try_find("code-cockpit-talk-earlier").is_none());
        // No terminal is opened for a program's session.
        assert!(
            sent(&commands)
                .iter()
                .all(|command| !matches!(command, CodeCommand::ConsoleOpen { .. })),
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn steps_fold_and_open(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        worked(&shell, cx);
        open_cockpit(&shell, window, cx);
        // Its first step is the third thing the conversation has seen.
        let fold = label(window, "code-cockpit-steps-2");
        assert!(
            fold.starts_with("Took 2 steps · last: ") && fold.ends_with(". Show the steps"),
            "{fold}"
        );
        assert!(window.try_find("code-cockpit-steps-open-2").is_none());
        see(window, "code-cockpit-steps-2", cx);
        window.click("code-cockpit-steps-2", cx);
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-steps-open-2"), "The steps: 2");
        let shown = rows(&shell, "one", cx);
        assert!(shown[2].contains(" | "), "one line per step: {shown:?}");
        assert!(!shown[2].contains("npm ERR"), "{shown:?}");
        assert!(label(window, "code-cockpit-steps-2").ends_with(". Hide the steps"));
        // It stays open while the session goes on writing.
        happen(&shell, &[said("one", " And the build is green.")], cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-steps-open-2").is_some());
        see(window, "code-cockpit-steps-2", cx);
        window.click("code-cockpit-steps-2", cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-steps-open-2").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_waiting_step_is_answered_in_the_card_only(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        worked(&shell, cx);
        open_cockpit(&shell, window, cx);
        // After "Wants to run": the verb is said once.
        assert_eq!(label(window, "code-cockpit-card-label"), "Wants to run");
        assert_eq!(label(window, "code-cockpit-request"), "make bake");
        assert_eq!(
            label(window, "code-cockpit-talk-above"),
            "Waiting for your answer above"
        );
        let shown = rows(&shell, "one", cx);
        assert!(
            shown.iter().all(|row| !row.contains("make bake")),
            "the request is on the card, not repeated under it: {shown:?}"
        );
        assert_eq!(window.find_all("code-cockpit-allow").len(), 1);
    })
    .expect("the window is open");
}

/// Where `id`'s conversation is scrolled to, and how far it can go.
fn place(shell: &Entity<Shell>, id: &str, cx: &App) -> (Pixels, Pixels, bool) {
    let view = code(shell, cx);
    let talk = &view.read(cx).cockpit.talks[id];
    (
        talk.scroll.offset().y,
        talk.scroll.max_offset().y,
        talk.follow,
    )
}

#[gpui_kit::test]
fn a_reader_scrolled_up_is_not_moved_by_new_lines(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        let talked = |from: u32, to: u32| -> Vec<CodeEvent> {
            (from..to)
                .flat_map(|n| {
                    [
                        started("one", &format!("Please do part {n} of the garden page")),
                        said("one", &format!("Part {n} is done.")),
                        ended("one", None),
                    ]
                })
                .collect()
        };
        happen(&shell, &talked(0, 12), cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        let (offset, most, follow) = place(&shell, "one", cx);
        assert!(most > Pixels::ZERO, "there is more than fits");
        assert!(
            follow && offset == -most,
            "a reader at the end sees the end"
        );
        assert!(!code(&shell, cx).read(cx).cockpit_reading(window, cx));

        // New lines keep a reader at the end there.
        happen(&shell, &talked(12, 14), cx);
        frames(window, cx);
        let (offset, grown, follow) = place(&shell, "one", cx);
        assert!(grown > most && follow && offset == -grown);

        // Scrolled up to read, they are left where they are.
        window.scroll(
            "code-cockpit-conversation",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(Pixels::ZERO, Pixels::from(240_u32))),
            cx,
        );
        frames(window, cx);
        let (up, _, follow) = place(&shell, "one", cx);
        assert!(!follow && up > -grown, "{up:?} of {grown:?}");
        assert!(
            code(&shell, cx).read(cx).cockpit_reading(window, cx),
            "reading: a new request would not take the screen"
        );
        happen(&shell, &talked(14, 18), cx);
        frames(window, cx);
        let (still, longer, follow) = place(&shell, "one", cx);
        assert!(longer > grown, "the conversation went on");
        assert_eq!(still, up, "and the reader was not moved");
        assert!(!follow);

        // Each session has its own place: another one in front and back again.
        let view = code(&shell, cx);
        view.update(cx, |view, cx| {
            view.cockpit_show(Some("two".into()), window, cx);
        });
        frames(window, cx);
        assert!(place(&shell, "two", cx).2, "a fresh reader follows");
        view.update(cx, |view, cx| {
            view.cockpit_show(Some("one".into()), window, cx);
        });
        frames(window, cx);
        let (back, _, follow) = place(&shell, "one", cx);
        assert_eq!((back, follow), (up, false));

        // Back at the end, new lines are followed again.
        window.scroll(
            "code-cockpit-conversation",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                Pixels::ZERO,
                -Pixels::from(100_000_u32),
            )),
            cx,
        );
        frames(window, cx);
        happen(&shell, &talked(18, 20), cx);
        frames(window, cx);
        let (offset, most, follow) = place(&shell, "one", cx);
        assert!(follow && offset == -most);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_long_conversation_says_where_the_rest_is(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        let events: Vec<CodeEvent> = (0..40)
            .flat_map(|n| {
                [
                    started("one", &format!("Part {n}")),
                    said("one", &format!("Part {n} is done.")),
                    ended("one", None),
                ]
            })
            .collect();
        happen(&shell, &events, cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(
            label(window, "code-cockpit-talk-earlier"),
            "Earlier messages are in the full conversation"
        );
        sent(&commands);
        window.scroll(
            "code-cockpit-conversation",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(Pixels::ZERO, Pixels::from(100_000_u32))),
            cx,
        );
        frames(window, cx);
        window.click("code-cockpit-talk-open", cx);
        assert_eq!(
            sent(&commands),
            vec![CodeCommand::Resume {
                session_id: "one".into()
            }],
            "the full conversation is one press away"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_reply_kept_only_in_part_opens_the_full_conversation(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        let long = "The garden page needs a new heading. ".repeat(200);
        happen(
            &shell,
            &[
                started("one", "Fix the login form"),
                said("one", &long),
                ended("one", None),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        // A short conversation: nothing is "earlier", so the line under the
        // reply is the only way on, and it is a button.
        assert!(window.try_find("code-cockpit-talk-earlier").is_none());
        let way = label(window, "code-cockpit-clipped-1");
        assert!(
            way.starts_with("Open the full conversation to read all of it"),
            "{way}"
        );
        sent(&commands);
        see(window, "code-cockpit-clipped-1", cx);
        window.click("code-cockpit-clipped-1", cx);
        assert_eq!(
            sent(&commands),
            vec![CodeCommand::Resume {
                session_id: "one".into()
            }]
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_low_room_is_one_scroll_with_the_conversation_as_tall_as_its_rows(cx: &mut TestAppContext) {
    use super::super::tests::desk_of;
    use gpui_kit::size;
    /// `one` was told twenty things and answered each, then waits.
    fn long_talk(shell: &Entity<Shell>, cx: &mut App) {
        for turn in 0..20 {
            happen(
                shell,
                &[
                    started("one", &format!("Request number {turn}")),
                    said("one", &format!("Answer number {turn}.")),
                    ended("one", None),
                ],
                cx,
            );
        }
        happen(
            shell,
            &[started("one", "Go"), waits("one", "c1", "Run make bake")],
            cx,
        );
    }
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        long_talk(&shell, cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        let room = window.find("code-cockpit").bounds();
        let log = window.find("code-cockpit-conversation").bounds();
        assert!(
            log.size.height < room.size.height,
            "the conversation has a room inside the page: {log:?} in {room:?}"
        );
        let view = code(&shell, cx);
        let view = view.read(cx);
        let talk = view.cockpit.talks.get("one").expect("its conversation");
        assert!(
            talk.scroll.max_offset().y > Pixels::ZERO,
            "with room, the rows scroll in the conversation's own room"
        );
    })
    .expect("the window is open");
    let low = size(Pixels::from(640_u32), Pixels::from(420_u32));
    let (shell, window, _commands) = desk_of(cx, low, 100);
    cx.update_window(window.into(), |_, window, cx| {
        long_talk(&shell, cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        let room = window.find("code-cockpit").bounds();
        let log = window.find("code-cockpit-conversation").bounds();
        assert!(
            log.size.height > room.size.height,
            "nothing is pinned: the conversation is as tall as its rows, {log:?} in {room:?}"
        );
        let view = code(&shell, cx);
        let view = view.read(cx);
        assert!(
            view.cockpit.page.max_offset().y > log.size.height - room.size.height,
            "the page is the one scroll, and reaches its end"
        );
    })
    .expect("the window is open");
}
