//! The rail and the screen with no session in front as the chosen drawing has
//! them: a flush column at the page's far edge with rows that reach past their
//! words, and one row a session under a large heading.

use super::*;

/// A session that edited two files and asks to change one of them again.
fn edited(cx: &mut TestAppContext, at: (f32, f32, u16)) -> Desk {
    let desk = desk(cx, at);
    desk.starts("one", cx);
    for (call, path) in [("d1", "menu.html"), ("d2", "src/shop/cart.ts")] {
        let mut edit = step(call, &format!("Edit {path}"));
        edit.state = CallState::Done;
        edit.change = Some(FileChange::between(path, None, "x"));
        desk.asks("one", edit, cx);
    }
    let mut ask = step("c1", "Edit src/shop/cart.ts");
    ask.change = Some(FileChange::between("src/shop/cart.ts", Some("x"), "x\ny"));
    desk.asks("one", ask, cx);
    desk.drain();
    desk
}

fn near(a: gpui_kit::Pixels, b: gpui_kit::Pixels) -> bool {
    (a - b).abs() <= px(1.5)
}

#[gpui_kit::test]
fn the_rail_is_a_flush_column_with_rows_that_reach_past_their_words(cx: &mut TestAppContext) {
    for at in [(1280., 820., 100), (2560., 1440., 100)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = edited(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, open_cockpit);
            desk.draw(cx, |window, cx| {
                let c = design::tokens(cx).cockpit;
                let rem = window.rem_size();
                let page = window.find("code-cockpit").bounds();
                let rail = window.find("code-cockpit-rail").bounds();
                assert!(
                    near(rail.right(), page.right()),
                    "the rail meets the page's far edge at {at:?}: {rail:?} in {page:?}"
                );
                let (wide, narrow) = (
                    c.rail_width.to_pixels(rem),
                    c.rail_width_narrow.to_pixels(rem),
                );
                assert!(
                    near(rail.size.width, wide) || near(rail.size.width, narrow),
                    "the rail has one of its two widths at {at:?}: {rail:?}"
                );
                if at.0 >= 2560. {
                    assert!(near(rail.size.width, wide), "the drawn width: {rail:?}");
                }
                // The words start a rail's padding in; a row reaches past them
                // on both sides by its own padding, so its fill stands out.
                let (pad, reach) = (c.rail_pad.to_pixels(rem), c.gap.to_pixels(rem));
                let list = window.find("code-cockpit-files").bounds();
                assert!(
                    near(list.left() - rail.left(), pad + px(1.))
                        && near(rail.right() - list.right(), pad),
                    "the list is padded at {at:?}: {list:?} in {rail:?}"
                );
                for row in ["code-cockpit-file-0", "code-cockpit-file-1"] {
                    let row = window.find(row).bounds();
                    assert!(
                        near(list.left() - row.left(), reach)
                            && near(row.right() - list.right(), reach),
                        "a row reaches past the words at {at:?}: {row:?} over {list:?}"
                    );
                    assert!(row.left() >= rail.left() && row.right() <= rail.right());
                }
                assert_eq!(
                    label(window, "code-cockpit-file-0"),
                    "src/shop/cart.ts: 1 added, 0 removed. This step changes it",
                    "the file the request is about is first and says why"
                );
                assert!(window.try_find("code-cockpit-checks").is_none());
            });
        }
    }
}

#[gpui_kit::test]
fn the_files_fit_a_small_window_and_double_text(cx: &mut TestAppContext) {
    for at in [(640., 420., 100), (640., 420., 200), (1280., 820., 200)] {
        let desk = edited(cx, at);
        desk.draw(cx, open_cockpit);
        desk.draw(cx, |window, cx| {
            if window.try_find("code-cockpit-rail-toggle").is_some() {
                reveal(window, "code-cockpit", "code-cockpit-rail-toggle", cx);
                window.click("code-cockpit-rail-toggle", cx);
                window.render_frame(cx);
            }
            for part in [
                "code-cockpit-rail",
                "code-cockpit-files",
                "code-cockpit-file-0",
                "code-cockpit-file-1",
                "code-cockpit-changes",
            ] {
                reveal(window, "code-cockpit", part, cx);
                let page = window.find("code-cockpit").bounds();
                let part_at = window.find(part).bounds();
                assert!(
                    part_at.left() >= page.left() - px(1.)
                        && part_at.right() <= page.right() + px(1.)
                        && part_at.size.height > px(0.),
                    "{part} is inside the page at {at:?}: {part_at:?} in {page:?}"
                );
            }
        });
    }
}

#[gpui_kit::test]
fn the_calm_screen_is_one_row_a_session_under_a_large_heading(cx: &mut TestAppContext) {
    for at in [
        (640., 420., 100),
        (1280., 820., 100),
        (2560., 1440., 100),
        (640., 420., 200),
        (1280., 820., 200),
    ] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = cockpit(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                window.click("code-cockpit-all", cx);
                for _ in 0..3 {
                    window.render_frame(cx);
                }
                let c = design::tokens(cx).cockpit;
                let rem = window.rem_size();
                reveal(window, "code-cockpit", "code-cockpit-calm-heading", cx);
                let page = window.find("code-cockpit").bounds();
                let calm = window.find("code-cockpit-calm").bounds();
                assert!(
                    calm.size.width <= c.column_width.to_pixels(rem) + px(1.)
                        && calm.left() >= page.left() - px(1.)
                        && calm.right() <= page.right() + px(1.),
                    "the screen is one column inside the page at {at:?}: {calm:?} in {page:?}"
                );
                let heading = window.find("code-cockpit-calm-heading").bounds();
                assert!(
                    heading.size.height >= rem * 1.75,
                    "the heading is the page's large one at {at:?}: {heading:?}"
                );
                let mut above: Option<gpui_kit::Bounds<gpui_kit::Pixels>> = None;
                for id in ["one", "two", "three", "four", "five", "six"] {
                    let row = format!("code-cockpit-calm-row-{id}");
                    reveal(window, "code-cockpit", row.clone(), cx);
                    let page = window.find("code-cockpit").bounds();
                    let calm = window.find("code-cockpit-calm").bounds();
                    let bounds = window.find(row.clone()).bounds();
                    assert!(
                        bounds.left() >= page.left() - px(1.)
                            && bounds.right() <= page.right() + px(1.),
                        "{row} is inside the page at {at:?}: {bounds:?} in {page:?}"
                    );
                    // A row reaches past the column by its own padding.
                    assert!(
                        near(calm.left() - bounds.left(), c.gap.to_pixels(rem))
                            && near(bounds.right() - calm.right(), c.gap.to_pixels(rem)),
                        "{row} reaches past the words at {at:?}: {bounds:?} over {calm:?}"
                    );
                    let mark = window.find(format!("code-cockpit-calm-mark-{id}")).bounds();
                    assert!(
                        near(mark.size.width, c.ring_calm.to_pixels(rem))
                            && mark.left() >= bounds.left()
                            && mark.right() <= bounds.right(),
                        "its mark is the calm one, inside the row, at {at:?}: {mark:?}"
                    );
                    if let Some(above) = above {
                        assert!(
                            bounds.left() == above.left() && bounds.size.width == above.size.width,
                            "rows are one column at {at:?}: {bounds:?} under {above:?}"
                        );
                    }
                    above = Some(bounds);
                }
                // The way back is a link in the sentence, and still a control.
                reveal(window, "code-cockpit", "code-cockpit-head", cx);
                assert_eq!(label(window, "code-cockpit-head"), "Back to what needs you");
                let (line, link) = (
                    window.find("code-cockpit-calm-line").bounds(),
                    window.find("code-cockpit-head").bounds(),
                );
                assert!(
                    link.top() >= line.top() - rem && link.left() >= calm.left() - px(1.),
                    "the link stands with its sentence at {at:?}: {link:?} by {line:?}"
                );
                window.click("code-cockpit-head", cx);
                for _ in 0..3 {
                    window.render_frame(cx);
                }
                assert!(in_front(window, "one"), "{at:?}");
            });
        }
    }
}

#[gpui_kit::test]
fn a_calm_row_keeps_the_drawings_columns_and_a_narrow_page_its_phone_shape(
    cx: &mut TestAppContext,
) {
    for at in [
        (640., 420., 100),
        (1280., 820., 100),
        (2560., 1440., 100),
        (640., 420., 200),
    ] {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            window.click("code-cockpit-all", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            let t = design::tokens(cx);
            let rem = window.rem_size();
            let narrow = at.0 < 1280.;
            let mut names: Option<gpui_kit::Pixels> = None;
            for id in ["one", "two", "three"] {
                reveal(
                    window,
                    "code-cockpit",
                    format!("code-cockpit-calm-row-{id}"),
                    cx,
                );
                let mark = window.find(format!("code-cockpit-calm-mark-{id}")).bounds();
                let name = window.find(format!("code-cockpit-calm-name-{id}")).bounds();
                // The drawing's first column is wider than the mark in it; its
                // phone has the mark fill the column.
                let apart = if narrow {
                    t.cockpit.inset
                } else {
                    t.space.medium
                };
                assert!(
                    near(name.left() - mark.right(), apart.to_pixels(rem)),
                    "the name stands {apart:?} from the mark at {at:?}: {name:?} after {mark:?}"
                );
                assert!(
                    name.size.width <= t.cockpit.calm_name_width.to_pixels(rem) + px(1.),
                    "names keep to their column at {at:?}: {name:?}"
                );
                if let Some(left) = names {
                    assert!(near(name.left(), left), "names are one column at {at:?}");
                }
                names = Some(name.left());
                // What a session is for is read in a row with room for it, and
                // always said in the row's name.
                let goal = window.try_find(format!("code-cockpit-calm-goal-{id}"));
                assert_eq!(
                    goal.is_some(),
                    !narrow,
                    "the line of what it is for at {at:?}"
                );
                assert!(
                    label(window, format!("code-cockpit-calm-row-{id}")).contains("Goal: "),
                    "the row still says what it is for at {at:?}"
                );
            }
        });
    }
}
