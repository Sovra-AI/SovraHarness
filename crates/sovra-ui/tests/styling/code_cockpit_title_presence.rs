//! The Cockpit's title row and presence bar as the chosen drawing has them: the
//! 40 high bar with filled counts and the two buttons with their keys, the seats
//! that share the bar from 192 each, the seat in front as a tab, and the way to
//! every session where the seats do not fit. Also the window's status line,
//! which never reports a session other than the one in front of this page.

use super::*;

fn height(window: &gpui_kit::Window, id: &'static str) -> gpui_kit::Pixels {
    window.find(id).bounds().size.height
}

#[gpui_kit::test]
fn the_title_row_is_the_drawn_bar_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            let t = design::tokens(cx);
            let rem = window.rem_size();
            let title = window.find("code-cockpit-title").bounds();
            let least = t.cockpit.title_height.to_pixels(rem);
            assert!(
                title.size.height >= least - px(1.),
                "the row is at least the drawn height at {at:?}: {title:?}"
            );
            if at.0 >= 1280. {
                assert!(
                    (title.size.height - least).abs() <= px(1.),
                    "one line of it is the drawn 40 at {at:?}: {title:?}"
                );
            }
            // The two ways on are the drawing's small buttons, inside the row.
            let small = t.layout.compact_control_height.to_pixels(rem);
            for id in ["code-cockpit-all", "code-cockpit-new"] {
                let button = window.find(id).bounds();
                assert!(
                    (button.size.height - small).abs() <= px(1.),
                    "{id} is the small button at {at:?}: {button:?}"
                );
                assert!(
                    button.left() >= title.left() - px(1.)
                        && button.right() <= title.right() + px(1.)
                        && button.top() >= title.top() - px(1.)
                        && button.bottom() <= title.bottom() + px(1.),
                    "{id} is inside the row at {at:?}: {button:?} in {title:?}"
                );
            }
            // Counts are pills of the drawn height, in the order the drawing
            // gives them, each with its own words for a screen reader.
            let pill = t.cockpit.pill_height.to_pixels(rem);
            if window.try_find("code-cockpit-count-stuck").is_some() {
                let lefts: Vec<_> = [
                    "code-cockpit-count-request",
                    "code-cockpit-count-stuck",
                    "code-cockpit-count-ready",
                ]
                .into_iter()
                .map(|id| {
                    assert!(
                        (height(window, id) - pill).abs() <= px(1.),
                        "{id} is a pill at {at:?}"
                    );
                    window.find(id).bounds()
                })
                .collect();
                if at.0 >= 1280. {
                    assert!(
                        lefts.is_sorted_by(|a, b| a.right() <= b.left() + px(1.)),
                        "needs, stuck, ready at {at:?}: {lefts:?}"
                    );
                }
            } else {
                assert!(
                    (height(window, "code-cockpit-counts") - pill).abs() <= px(1.),
                    "the folded count is a pill at {at:?}"
                );
            }
            // All sessions is drawn the same whether or not its screen shows;
            // that it shows is said to a screen reader only.
            assert_ne!(
                window.find("code-cockpit-all").selected(),
                Some(true),
                "{at:?}"
            );
            window.click("code-cockpit-all", cx);
            window.render_frame(cx);
            assert_eq!(label(window, "code-cockpit-said"), "Showing all sessions.");
            assert_ne!(
                window.find("code-cockpit-all").selected(),
                Some(true),
                "All sessions keeps its plain look on its own screen at {at:?}"
            );
        });
        none_sent(&desk, &format!("looking at the title row at {at:?}"));
    }
}

#[gpui_kit::test]
fn all_clear_is_a_pill_of_the_title_row(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            let pill = design::tokens(cx)
                .cockpit
                .pill_height
                .to_pixels(window.rem_size());
            let clear = window.find("code-cockpit-all-clear").bounds();
            let title = window.find("code-cockpit-title").bounds();
            assert!(
                (clear.size.height - pill).abs() <= px(1.),
                "{at:?}: {clear:?}"
            );
            assert!(
                clear.left() >= title.left() - px(1.) && clear.right() <= title.right() + px(1.),
                "{at:?}: {clear:?} in {title:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn seats_share_the_bar_and_the_one_in_front_is_a_tab(cx: &mut TestAppContext) {
    const IDS: [&str; 6] = ["one", "two", "three", "four", "five", "six"];
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            let t = design::tokens(cx);
            let rem = window.rem_size();
            see_seat(window, "one", cx);
            let row = window.find("code-cockpit-presence").bounds();
            assert!(
                row.size.height >= t.cockpit.presence_height.to_pixels(rem) - px(2.),
                "the bar is at least the drawn height at {at:?}: {row:?}"
            );
            let front = window.find(seat("one")).bounds();
            assert!(in_front(window, "one"), "{at:?}");
            // The tab of the seat in front stands on the bar's own foot, so it
            // meets the page under it.
            assert!(
                (front.bottom() - row.bottom()).abs() <= px(3.),
                "the front seat reaches the foot of the bar at {at:?}: {front:?} in {row:?}"
            );
            if at == SIZES[2] {
                // A wide page: every seat fits, none is under the drawn 192, and
                // they are of one width, side by side from the start of the
                // bar. None is wider than a seat: on a bar with room to
                // spare, the rest of it is empty, as the drawing has it.
                assert!(window.try_find("code-cockpit-all-seats").is_none());
                let least = t.cockpit.seat_min_width.to_pixels(rem);
                let seats: Vec<_> = IDS
                    .into_iter()
                    .map(|id| window.find(seat(id)).bounds())
                    .collect();
                for (id, bounds) in IDS.into_iter().zip(&seats) {
                    assert!(
                        bounds.size.width >= least - px(3.),
                        "the seat of {id} has the drawn room: {bounds:?}"
                    );
                    assert!(
                        (bounds.size.width - seats[0].size.width).abs() <= px(1.5),
                        "the seat of {id} is as wide as the first: {bounds:?} and {:?}",
                        seats[0]
                    );
                    assert!(
                        (bounds.top() - seats[0].top()).abs() <= px(1.)
                            && (bounds.bottom() - seats[0].bottom()).abs() <= px(1.),
                        "the seat of {id} is as tall as the first: {bounds:?}"
                    );
                }
                let gap = t.space.small.to_pixels(rem) + px(3.);
                let cap = t.cockpit.seat_width.to_pixels(rem);
                assert!(
                    seats[0].left() - row.left() <= gap,
                    "the seats start at the start of the bar: {seats:?} in {row:?}"
                );
                for pair in seats.windows(2) {
                    assert!(
                        pair[1].left() - pair[0].right() <= gap
                            && pair[1].left() >= pair[0].right() - px(1.),
                        "the seats stand side by side: {seats:?}"
                    );
                }
                assert!(
                    seats[0].size.width <= cap + px(1.) && seats[0].size.width >= cap - px(3.),
                    "a seat takes a seat's width and no more: {seats:?}"
                );
                assert!(
                    seats[5].right() <= row.right() + px(1.),
                    "{seats:?} in {row:?}"
                );
            }
        });
        none_sent(&desk, &format!("looking at the seats at {at:?}"));
    }
}

#[gpui_kit::test]
fn a_bar_with_more_seats_than_fit_ends_with_all_of_them(cx: &mut TestAppContext) {
    // Six marks are wider than the smallest window at double text size.
    let at = SIZES[3];
    let desk = cockpit(cx, at);
    desk.draw(cx, |window, cx| {
        for _ in 0..2 {
            window.render_frame(cx);
        }
        let page = window.find("code-cockpit").bounds();
        let more = window.find("code-cockpit-all-seats");
        assert_eq!(
            more.label(),
            Some("All 6: show every session in a list"),
            "{at:?}"
        );
        let (more, row) = (more.bounds(), window.find("code-cockpit-presence").bounds());
        assert!(
            more.right() <= page.right() + px(1.) && more.left() >= row.right() - px(1.),
            "it stands at the end of the bar, inside the page: {more:?}, {row:?} in {page:?}"
        );
        // Every seat is still reached by scrolling the row beside it.
        for id in ["one", "six"] {
            see_seat(window, id, cx);
            let seat = window.find(seat(id)).bounds();
            let row = window.find("code-cockpit-presence").bounds();
            assert!(
                seat.left() >= row.left() - px(1.) && seat.right() <= row.right() + px(1.),
                "the seat of {id} is inside the row: {seat:?} in {row:?}"
            );
        }
        // Scrolling the seats sideways does not move the page under them.
        let before = window.find("code-cockpit-presence").bounds();
        window.scroll(
            "code-cockpit-presence",
            gpui_kit::ScrollDelta::Pixels(point(px(40.), px(0.))),
            cx,
        );
        window.render_frame(cx);
        let after = window.find("code-cockpit-presence").bounds();
        assert!(
            (after.top() - before.top()).abs() <= px(1.),
            "the bar stays where it was: {after:?} after {before:?}"
        );
        let moved = window.find(seat("six")).bounds();
        assert!(
            moved.right() > before.right() + px(1.),
            "and the seats moved: {moved:?} in {before:?}"
        );
        window.click("code-cockpit-all-seats", cx);
        window.render_frame(cx);
        assert_eq!(label(window, "code-cockpit-said"), "Showing all sessions.");
    });
    none_sent(&desk, "asking for every session");
}

fn used(desk: &Desk, id: &str, input: u64, cx: &mut TestAppContext) {
    use sovra_core::code::usage::{TurnUsage, Usage};
    desk.deliver(
        CodeEvent::Usage {
            session_id: id.into(),
            turn: TurnUsage {
                usage: Usage {
                    input,
                    ..Usage::default()
                },
                cost: None,
                context_used: 0,
                context_window: None,
            },
        },
        cx,
    );
}

#[gpui_kit::test]
fn the_status_line_reports_only_the_session_in_front(cx: &mut TestAppContext) {
    let at = SIZES[1];
    let (desk, _) = six(cx, at);
    // Every session but the one the Cockpit puts in front has used something.
    for id in ["two", "three", "four", "five", "six"] {
        used(&desk, id, 7_000, cx);
    }
    desk.draw(cx, open_cockpit);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(in_front(window, "one"));
        assert!(
            window.try_find("status-usage").is_none(),
            "another session's numbers are not under this page"
        );
    });
    used(&desk, "one", 2_000, cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            label(window, "status-usage"),
            "Used so far: 2.0k tokens",
            "the session in front"
        );
        see_seat(window, "five", cx);
        window.click(seat("five"), cx);
        for _ in 0..2 {
            window.render_frame(cx);
        }
        assert!(in_front(window, "five"));
        assert_eq!(label(window, "status-usage"), "Used so far: 7.0k tokens");
        // The screen of all sessions has none in front, and reports none.
        window.click("code-cockpit-all", cx);
        for _ in 0..2 {
            window.render_frame(cx);
        }
        assert!(window.try_find("status-usage").is_none());
    });
}
