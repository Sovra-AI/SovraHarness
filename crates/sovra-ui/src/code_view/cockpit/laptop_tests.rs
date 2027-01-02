//! What was wrong in the running app in an ordinary laptop window, and must
//! stay right: the conversation scrolls by itself and the page does not, a
//! seat is no wider than a seat, the calm screen has no cut-off frame, and no
//! line says what is not true.

use super::card_tests::{code, ended, front, label, started, unsaved};
use super::tests::{asking, desk_of, frames, happen, hold_allow, open_cockpit};
use super::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels, ScrollDelta, Size, TestAppContext, point, size};
use sovra_core::code::{CallState, CodeEvent};

/// The window the defects were seen in. Its size is the window's own, the one
/// thing not taken from the design tokens.
fn laptop() -> Size<Pixels> {
    size(Pixels::from(1280_u32), Pixels::from(794_u32))
}

fn points(points: u32) -> Pixels {
    Pixels::from(points)
}

fn said(id: &str, text: &str) -> CodeEvent {
    CodeEvent::Delta {
        session_id: id.into(),
        thinking: false,
        text: text.into(),
    }
}

/// `one` was told and answered `turns` times and now asks to run a step; `two`
/// said one thing in between.
fn long_talk(shell: &Entity<Shell>, turns: usize, cx: &mut App) {
    let mut events = vec![
        started("two", "Write the tests for the seed list"),
        said("two", "The tests are written."),
        ended("two", None),
    ];
    for turn in 0..turns {
        events.push(started(
            "one",
            &format!("Please do part {turn} of the page"),
        ));
        events.push(said("one", &format!("Part {turn} is done.")));
        events.push(ended("one", None));
    }
    events.push(started("one", "Now bake it"));
    events.push(CodeEvent::Call {
        session_id: "one".into(),
        call: asking("c1", "Run make bake"),
    });
    happen(shell, &events, cx);
}

fn wheel(window: &mut Window, id: &'static str, down: Pixels, cx: &mut App) {
    window.scroll(id, ScrollDelta::Pixels(point(Pixels::ZERO, down)), cx);
    window.render_frame(cx);
}

fn inside(part: Bounds<Pixels>, room: Bounds<Pixels>) -> bool {
    part.top() >= room.top() - points(1) && part.bottom() <= room.bottom() + points(1)
}

fn following(shell: &Entity<Shell>, cx: &App) -> bool {
    code(shell, cx)
        .read(cx)
        .cockpit
        .talks
        .get("one")
        .is_some_and(|talk| talk.follow)
}

/// The first thing the person told `one`: the oldest row of its conversation.
const FIRST: &str = "code-cockpit-bubble-0";

#[gpui_kit::test]
fn the_conversation_scrolls_by_itself_in_a_laptop_window(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk_of(cx, laptop(), 100);
    cx.update_window(window.into(), |_, window, cx| {
        long_talk(&shell, 14, cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        let t = design::tokens(cx);
        let rem = window.rem_size();

        // Everything is on the page at once: it has nothing to scroll.
        let page = window.find("code-cockpit").bounds();
        let title = window.find("code-cockpit-project").bounds();
        for part in [
            "code-cockpit-project",
            "code-cockpit-presence",
            "code-cockpit-card",
            "code-cockpit-allow",
            "code-cockpit-conversation",
            "code-cockpit-message",
        ] {
            let bounds = window.find(part).bounds();
            assert!(
                inside(bounds, page),
                "{part} is on the page: {bounds:?} in {page:?}"
            );
        }
        assert_eq!(
            code(&shell, cx).read(cx).cockpit.page.max_offset().y,
            Pixels::ZERO,
            "the page does not scroll as a whole"
        );

        // The conversation has the room left under the card: more than the
        // few rows a page that is one scroll keeps for it.
        let room = window.find("code-cockpit-conversation").bounds();
        assert!(
            room.size.height >= t.cockpit.talk_min_height.to_pixels(rem),
            "the card and the band leave the conversation room: {room:?}"
        );
        // What is said twice gave it that room: the keys are on their
        // buttons, and what was last said is the newest row right here.
        assert!(window.try_find("code-cockpit-keys").is_none());
        assert!(label(window, "code-cockpit-allow").starts_with("Allow once"));
        assert!(window.try_find("code-cockpit-goal").is_some());
        assert!(window.try_find("code-cockpit-context").is_none());
        // It is still read with the other ways on open.
        window.click("code-cockpit-more", cx);
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-context"),
            "You last said: “Now bake it”"
        );
        window.click("code-cockpit-more", cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-context").is_none());
        let room = window.find("code-cockpit-conversation").bounds();

        // It is at its end: the oldest row is above what is seen.
        assert!(following(&shell, cx));
        let first = window.find(FIRST).bounds();
        assert!(first.bottom() <= room.top(), "{first:?} above {room:?}");

        // A wheel over it at its end, further down, moves nothing: not the
        // page either.
        wheel(window, "code-cockpit-conversation", -points(120), cx);
        assert_eq!(window.find("code-cockpit-project").bounds(), title);

        // A few points up at a time, as a trackpad sends them: each is kept,
        // and the end is let go of.
        for _ in 0..4 {
            wheel(window, "code-cockpit-conversation", points(6), cx);
        }
        assert!(!following(&shell, cx), "a small move up lets go of the end");
        let moved = window.find(FIRST).bounds();
        assert!(
            moved.top() >= first.top() + points(20),
            "the rows moved with the wheel: {first:?} then {moved:?}"
        );
        // All the way up: the oldest row is read, in the conversation's room.
        for _ in 0..200 {
            if inside(window.find(FIRST).bounds(), room) {
                break;
            }
            wheel(window, "code-cockpit-conversation", points(48), cx);
        }
        let first = window.find(FIRST).bounds();
        assert!(
            inside(first, room),
            "the oldest row is reached: {first:?} in {room:?}"
        );
        // The title row stayed where it was the whole time.
        assert_eq!(window.find("code-cockpit-project").bounds(), title);
        assert_eq!(window.find("code-cockpit-conversation").bounds(), room);

        // A new line from another session does not pull the reader down.
        happen(&shell, &[said("two", " And they pass.")], cx);
        frames(window, cx);
        assert!(!following(&shell, cx));
        assert!(inside(window.find(FIRST).bounds(), room));

        // Back at the end, new lines are followed again.
        for _ in 0..200 {
            if following(&shell, cx) {
                break;
            }
            wheel(window, "code-cockpit-conversation", -points(48), cx);
        }
        assert!(
            following(&shell, cx),
            "back at the end it is followed again"
        );
    })
    .expect("the window is open");
}

/// The same page in every other window keeps its conversation a room of its
/// own with the message box under it, or is one scroll where it is low.
#[gpui_kit::test]
fn the_conversation_keeps_its_room_at_every_size(cx: &mut TestAppContext) {
    for (across, down, scale) in [
        (1280_u32, 820_u32, 100_u16),
        (2560, 1440, 100),
        (640, 420, 100),
        (1280, 794, 200),
    ] {
        let at = size(Pixels::from(across), Pixels::from(down));
        let (shell, window, _commands) = desk_of(cx, at, scale);
        cx.update_window(window.into(), |_, window, cx| {
            long_talk(&shell, 14, cx);
            open_cockpit(&shell, window, cx);
            frames(window, cx);
            let t = design::tokens(cx);
            let view = code(&shell, cx);
            let low = view.read(cx).cockpit_low();
            let page = window.find("code-cockpit").bounds();
            let room = window.find("code-cockpit-conversation").bounds();
            let what = format!("at {across}x{down}, {scale}%");
            if low {
                // One scroll: the conversation is as tall as its rows.
                assert!(
                    view.read(cx).cockpit.page.max_offset().y > Pixels::ZERO,
                    "a low page scrolls as one {what}"
                );
            } else {
                assert!(inside(room, page), "{what}: {room:?} in {page:?}");
                assert!(
                    room.size.height >= t.cockpit.talk_floor.to_pixels(window.rem_size()),
                    "{what}: {room:?}"
                );
                let message = window.find("code-cockpit-message").bounds();
                assert!(message.top() >= room.bottom() - points(1), "{what}");
                assert!(inside(message, page), "{what}: {message:?} in {page:?}");
            }
            // A wide, tall page spares a line for the keys.
            if across >= 2560 {
                assert!(window.try_find("code-cockpit-keys").is_some(), "{what}");
            }
        })
        .expect("the window is open");
    }
}

/// One or two sessions are one or two seats at the start of the bar, as wide
/// as a seat, never a tab across all of it.
#[gpui_kit::test]
fn a_seat_is_never_wider_than_a_seat(cx: &mut TestAppContext) {
    for (across, down, scale) in [
        (1280_u32, 794_u32, 100_u16),
        (2560, 1440, 100),
        (1280, 820, 200),
        (640, 420, 100),
    ] {
        let at = size(Pixels::from(across), Pixels::from(down));
        let (shell, window, _commands) = desk_of(cx, at, scale);
        cx.update_window(window.into(), |_, window, cx| {
            happen(&shell, &[started("one", "Go")], cx);
            open_cockpit(&shell, window, cx);
            code(&shell, cx).update(cx, |view, cx| {
                view.cockpit_show(Some("one".into()), window, cx);
            });
            frames(window, cx);
            let t = design::tokens(cx);
            let cap = t.cockpit.seat_width.to_pixels(window.rem_size());
            let bar = window.find("code-cockpit-presence").bounds();
            let what = format!("at {across}x{down}, {scale}%");
            let one = window.find("code-cockpit-seat-one").bounds();
            let two = window.find("code-cockpit-seat-two").bounds();
            for seat in [one, two] {
                assert!(
                    seat.size.width <= cap + points(1),
                    "a seat is no wider than a seat {what}: {seat:?} in {bar:?}"
                );
            }
            // They stand at the start of the bar, one after the other.
            assert!(
                one.left() <= bar.left() + t.cockpit.gutter.to_pixels(window.rem_size()),
                "{what}: {one:?} in {bar:?}"
            );
            assert!(two.left() >= one.right() - points(1), "{what}");
            if across >= 2560 {
                assert!(
                    two.right()
                        <= bar.left() + cap * 2. + t.cockpit.gutter.to_pixels(window.rem_size()),
                    "two seats leave the rest of a wide bar empty {what}: {two:?} in {bar:?}"
                );
            }
        })
        .expect("the window is open");
    }
}

/// The calm screen's list takes the keyboard and shows no edge round itself:
/// it scrolls in the room over the pill, where an edge would be cut off.
#[gpui_kit::test]
fn the_calm_screen_has_no_frame_round_it(cx: &mut TestAppContext) {
    for (across, down, scale) in [
        (1280_u32, 794_u32, 100_u16),
        (2560, 1440, 100),
        (640, 420, 100),
        (1280, 820, 200),
    ] {
        let at = size(Pixels::from(across), Pixels::from(down));
        let (shell, window, _commands) = desk_of(cx, at, scale);
        cx.update_window(window.into(), |_, window, cx| {
            open_cockpit(&shell, window, cx);
            frames(window, cx);
            assert_eq!(front(&shell, cx), None);
            let what = format!("at {across}x{down}, {scale}%");
            // A key, so the keyboard is seen to be in use.
            let view = code(&shell, cx);
            view.update(cx, |view, cx| {
                view.cockpit.card_focus.focus(window, cx);
            });
            window.press("k", cx);
            frames(window, cx);
            assert!(
                view.read(cx).cockpit.card_focus.is_focused(window),
                "{what}"
            );
            // The group that has the keyboard has no edge of its own: the
            // block in it is exactly as large as it is.
            assert_eq!(
                window.find("code-cockpit-calm-keys").bounds(),
                window.find("code-cockpit-calm").bounds(),
                "{what}"
            );
            // The keyboard is shown where it goes next: on a row.
            window.press("tab", cx);
            frames(window, cx);
            assert!(
                !view.read(cx).cockpit.card_focus.is_focused(window),
                "the keyboard goes on to a control of the list {what}"
            );
        })
        .expect("the window is open");
    }
}

/// "After this" is only said in front of a session that itself waits.
#[gpui_kit::test]
fn no_next_line_when_nobody_waits(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk_of(cx, laptop(), 100);
    cx.update_window(window.into(), |_, window, cx| {
        open_cockpit(&shell, window, cx);
        code(&shell, cx).update(cx, |view, cx| {
            view.cockpit_show(Some("one".into()), window, cx);
        });
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(label(window, "code-cockpit-position"), "Nobody is waiting");
        assert!(
            window.try_find("code-cockpit-next-up").is_none(),
            "nothing is next, and nothing is said to be"
        );
        assert!(window.try_find("code-cockpit-over-box").is_none());

        // A draft kept for another session still has its place over the box,
        // at the far end, with no line before it.
        shell.update(cx, |shell, cx| {
            if let Some(session) = shell
                .state
                .code
                .sessions
                .iter_mut()
                .find(|session| session.id == "two")
            {
                session.draft = "Use the staging server".into();
            }
            cx.notify();
        });
        frames(window, cx);
        assert!(window.try_find("code-cockpit-next-up").is_none());
        let row = window.find("code-cockpit-over-box").bounds();
        let kept = window.find("code-cockpit-kept-two").bounds();
        assert!(
            kept.right() >= row.right() - points(1) && kept.center().x > row.center().x,
            "the kept draft is at the far end: {kept:?} in {row:?}"
        );
    })
    .expect("the window is open");
}

/// The rail's two parts read two sources and are true together.
#[gpui_kit::test]
fn the_rail_never_says_nothing_changed_over_changes(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk_of(cx, laptop(), 100);
    cx.update_window(window.into(), |_, window, cx| {
        // It ran a command that made a file: no edit step of its own, and a
        // change in the folder.
        let mut ran = asking("c1", "Run touch look.txt");
        ran.state = CallState::Done;
        happen(
            &shell,
            &[
                started("one", "Make the file"),
                CodeEvent::Call {
                    session_id: "one".into(),
                    call: ran,
                },
                said("one", "Done."),
                ended("one", None),
                unsaved("one"),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(
            label(window, "code-cockpit-changes"),
            "Changes: Not saved yet: 1 file changed in the project folder."
        );
        assert!(window.try_find("code-cockpit-no-files").is_none());
        assert!(
            window.try_find("code-cockpit-files").is_none(),
            "Files edited says nothing where it would contradict Changes"
        );
        // One finished step reads in the same shape as several.
        let step = label(window, "code-cockpit-steps-1");
        assert!(step.starts_with("Took 1 step · last: "), "{step}");
        // The card of finished work is the tallest of the ordinary ones, and
        // it was under this one that the page was seen to scroll as a whole.
        // It does not: the conversation keeps a room of its own on the page.
        assert!(window.try_find("code-cockpit-save").is_some());
        assert_eq!(
            code(&shell, cx).read(cx).cockpit.page.max_offset().y,
            Pixels::ZERO,
            "the page does not scroll as a whole under a finished card"
        );
        let t = design::tokens(cx);
        let page = window.find("code-cockpit").bounds();
        let room = window.find("code-cockpit-conversation").bounds();
        assert!(inside(room, page), "{room:?} in {page:?}");
        assert!(
            room.size.height >= t.cockpit.talk_floor.to_pixels(window.rem_size()),
            "{room:?}"
        );
        let message = window.find("code-cockpit-message").bounds();
        assert!(inside(message, page), "{message:?} in {page:?}");
    })
    .expect("the window is open");
}

/// The card says the verb once: in its label, not again in the chip.
#[gpui_kit::test]
fn the_card_says_run_once(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk_of(cx, laptop(), 100);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                CodeEvent::Call {
                    session_id: "one".into(),
                    call: asking("c1", "Run touch look-claude.txt"),
                },
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-card-label"), "Wants to run");
        assert_eq!(
            label(window, "code-cockpit-request"),
            "touch look-claude.txt"
        );
        let seat = label(window, "code-cockpit-seat-one");
        assert!(
            seat.ends_with("Asks to run touch look-claude.txt"),
            "{seat}"
        );

        // While the answer is held the seat keeps its lead.
        hold_allow(&shell, window, cx);
        frames(window, cx);
        let seat = label(window, "code-cockpit-seat-one");
        assert!(
            seat.ends_with("Asks to run touch look-claude.txt"),
            "{seat}"
        );
    })
    .expect("the window is open");
}
