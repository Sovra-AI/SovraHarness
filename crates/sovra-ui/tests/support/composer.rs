//! Exercise the same disclosure and scrolling a person uses for chat options.
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, ElementId, ScrollDelta, Window, point, px};

pub(crate) fn open(window: &mut Window, cx: &mut App) {
    window.render_frame(cx);
    if window.try_find("composer-options-content").is_none() {
        window.click("composer-options", cx);
        window.render_frame(cx);
    }
}

pub(crate) fn reveal(window: &mut Window, id: impl Into<ElementId> + Clone, cx: &mut App) {
    open(window, cx);
    for _ in 0..30 {
        window.render_frame(cx);
        let pane = window.find("composer-options-content").bounds();
        let target = window.find(id.clone()).bounds();
        if target.top() >= pane.top() && target.bottom() <= pane.bottom() {
            assert!(window.find(id).visible());
            return;
        }
        let delta = if target.top() < pane.top() {
            pane.top() - target.top()
        } else {
            pane.bottom() - target.bottom()
        };
        window.scroll(
            "composer-options-content",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    panic!("chat option must be reachable");
}
