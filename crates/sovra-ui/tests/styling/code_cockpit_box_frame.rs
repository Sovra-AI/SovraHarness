//! The Cockpit's message box and the frame of its page at the sizes a window
//! can have: the box is one pill that holds its chip, its words and its arrow
//! in the smallest window and at double text size, every band of what is read
//! shares the drawing's one column on a wide monitor, and the line that starts
//! a session is the same pill at the foot of the calm screen.

use super::*;

/// The four sizes of every page, and double text size in an ordinary window.
const AT: [(f32, f32, u16); 5] = [SIZES[0], SIZES[1], SIZES[2], SIZES[3], (1280., 820., 200)];

/// `part` stands inside `whole`, to a pixel.
fn held_by(
    window: &gpui_kit::Window,
    part: &'static str,
    whole: &'static str,
    at: (f32, f32, u16),
) {
    let (inner, outer) = (window.find(part).bounds(), window.find(whole).bounds());
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.bottom() <= outer.bottom() + px(1.),
        "{part} is inside {whole} at {at:?}: {inner:?} in {outer:?}"
    );
}

#[gpui_kit::test]
fn the_message_pill_holds_its_parts_at_every_size(cx: &mut TestAppContext) {
    for at in AT {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (desk, _) = six(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, open_cockpit);
            desk.draw(cx, |window, cx| {
                for part in [
                    "code-cockpit-target",
                    "code-cockpit-draft",
                    "code-cockpit-attach",
                    "code-cockpit-send",
                ] {
                    reveal(window, "code-cockpit", part, cx);
                    held_by(window, part, "code-cockpit-box", at);
                }
                held_by(window, "code-cockpit-box", "code-cockpit-message", at);
                let t = design::tokens(cx);
                let rem = window.rem_size();
                let page = window.find("code-cockpit").bounds();
                let pill = window.find("code-cockpit-box").bounds();
                assert!(
                    pill.left() >= page.left() && pill.right() <= page.right(),
                    "the pill is inside the page at {at:?}: {pill:?} in {page:?}"
                );
                assert!(
                    pill.size.width <= t.cockpit.column_width.to_pixels(rem) + px(1.)
                        && pill.size.height >= t.cockpit.box_min_height.to_pixels(rem) - px(1.),
                    "the pill is the drawing's at {at:?}: {pill:?}"
                );
                // The words keep a width they can be typed at beside the arrow.
                let words = window.find("code-cockpit-draft").bounds();
                let send = window.find("code-cockpit-send").bounds();
                assert!(
                    words.size.width >= send.size.width * 2.,
                    "the words have room at {at:?}: {words:?} beside {send:?}"
                );
                assert!(
                    send.left() >= words.right() - px(1.) && send.top() < words.bottom(),
                    "the arrow is beside the words at {at:?}: {send:?} and {words:?}"
                );
                assert_eq!(
                    label(window, "code-cockpit-target"),
                    "To #1 Fix the login page",
                    "{at:?}"
                );
            });
            none_sent(&desk, &format!("looking at the box at {at:?}"));
        }
    }
}

#[gpui_kit::test]
fn every_band_shares_the_one_column_on_a_wide_window(cx: &mut TestAppContext) {
    let at = SIZES[2];
    let desk = cockpit(cx, at);
    desk.draw(cx, |window, cx| {
        let t = design::tokens(cx);
        let rem = window.rem_size();
        let column = t.cockpit.column_width.to_pixels(rem);
        let card = window.find("code-cockpit-card").bounds();
        // There is room for all of the column here: each band is exactly it.
        for band in [
            "code-cockpit-card",
            "code-cockpit-message",
            "code-cockpit-box",
        ] {
            let part = window.find(band).bounds();
            assert!(
                (part.size.width - column).abs() <= px(1.),
                "{band} is the column's width: {part:?}"
            );
            assert!(
                (part.left() - card.left()).abs() <= px(1.),
                "{band} starts at the card's own edge: {part:?} and {card:?}"
            );
        }
        let talk = window.find("code-cockpit-conversation").bounds();
        assert!(
            talk.size.width <= column + px(1.) && talk.left() >= card.left() - px(1.),
            "the conversation is in the column: {talk:?}"
        );
        // The box is at the foot, with only the bar of keys under it.
        let page = window.find("code-cockpit").bounds();
        let pill = window.find("code-cockpit-box").bounds();
        let keys = window.find("code-cockpit-keys").bounds();
        assert!(keys.top() >= pill.bottom(), "{keys:?} under {pill:?}");
        assert!(
            (page.bottom() - keys.bottom()).abs() <= px(1.)
                && (keys.size.width - page.size.width).abs() <= px(1.),
            "the bar of keys closes the page from edge to edge: {keys:?} in {page:?}"
        );
        assert!(
            label(window, "code-cockpit-keys").ends_with("6 sessions."),
            "{}",
            label(window, "code-cockpit-keys")
        );
    });
    none_sent(&desk, "looking at the frame on a wide window");
}

#[gpui_kit::test]
fn the_start_pill_is_at_the_foot_of_the_calm_screen(cx: &mut TestAppContext) {
    for at in AT {
        // Nothing waits: the screen with no session in front.
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            for part in [
                "code-cockpit-start-chip",
                "code-cockpit-start-line",
                "code-cockpit-start-send",
            ] {
                reveal(window, "code-cockpit", part, cx);
                held_by(window, part, "code-cockpit-start-box", at);
            }
            let t = design::tokens(cx);
            let rem = window.rem_size();
            let page = window.find("code-cockpit").bounds();
            let pill = window.find("code-cockpit-start-box").bounds();
            let calm = window.find("code-cockpit-calm").bounds();
            assert!(
                pill.left() >= page.left()
                    && pill.right() <= page.right()
                    && pill.size.width <= t.cockpit.column_width.to_pixels(rem) + px(1.),
                "the pill is inside the page at {at:?}: {pill:?} in {page:?}"
            );
            assert!(
                pill.top() >= calm.bottom() - px(1.),
                "the pill is under the list at {at:?}: {pill:?} and {calm:?}"
            );
            assert_eq!(label(window, "code-cockpit-start-chip"), "New session");
        });
        none_sent(&desk, &format!("looking at the start pill at {at:?}"));
    }
    // Where the page has room, the pill is pinned to its foot, not under the
    // last row of the list.
    for at in [SIZES[1], SIZES[2]] {
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            let t = design::tokens(cx);
            let rem = window.rem_size();
            let page = window.find("code-cockpit").bounds();
            let pill = window.find("code-cockpit-start-box").bounds();
            let foot = t.cockpit.band_pad.to_pixels(rem) + t.cockpit.gutter.to_pixels(rem);
            assert!(
                page.bottom() - pill.bottom() <= foot + px(1.),
                "the pill is at the foot at {at:?}: {pill:?} in {page:?}"
            );
        });
    }
}

/// More sessions than the room under the seats can list: the list scrolls in
/// its own room and the line that starts a session stays at the foot of the
/// page, as the drawing has it, with nothing scrolled to find it.
#[gpui_kit::test]
fn a_long_list_scrolls_over_the_start_pill(cx: &mut TestAppContext) {
    let ids: Vec<String> = (1..=36).map(|n| format!("s{n}")).collect();
    let sessions: Vec<CodeSessionSummary> = ids
        .iter()
        .zip(1..)
        .map(|(id, n)| numbered(n, id, "Sort the seeds", Some("claude")))
        .collect();
    for at in [(1280., 820., 100), (2560., 1440., 100)] {
        let (desk, _) = desk_and_shell(cx, at, &sessions);
        for id in &ids {
            desk.starts(id, cx);
        }
        desk.drain();
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            let t = design::tokens(cx);
            let rem = window.rem_size();
            let page = window.find("code-cockpit").bounds();
            let room = window.find("code-cockpit-calm-room").bounds();
            let list = window.find("code-cockpit-calm").bounds();
            let pill = window.find("code-cockpit-start-box").bounds();
            assert!(
                list.size.height > room.size.height,
                "the list is longer than its room at {at:?}: {list:?} in {room:?}"
            );
            assert!(
                room.bottom() <= pill.top() + px(1.),
                "the list ends over the pill at {at:?}: {room:?} and {pill:?}"
            );
            let foot = t.cockpit.band_pad.to_pixels(rem) + t.cockpit.gutter.to_pixels(rem);
            assert!(
                pill.bottom() <= page.bottom() && page.bottom() - pill.bottom() <= foot + px(1.),
                "the pill stays at the foot at {at:?}: {pill:?} in {page:?}"
            );
        });
        none_sent(&desk, &format!("looking at a long list at {at:?}"));
    }
}
