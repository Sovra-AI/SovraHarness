//! Operate the single Knowledge scroller at the same size and zoom as a user.
use gpui_kit::{App, ElementId, ScrollDelta, Window, point, px, test::TestWindowExt as _};

pub(super) fn reveal(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    for _ in 0..40 {
        window.render_frame(cx);
        let target = window.find(id.clone());
        let bounds = target.bounds();
        let viewport = window.find("sovra-knowledge-view").bounds();
        let center = bounds.center().y;
        // The page passes under the search box, which takes the press there.
        let of_the_box = matches!(&id, ElementId::Name(name) if name.starts_with("explore-"));
        let covered = !of_the_box
            && window.try_find("knowledge-search-bar").is_some_and(|bar| {
                let bar = bar.bounds();
                bar.top() <= center && center <= bar.bottom()
            });
        if target.visible() && !covered && center >= viewport.top() && center <= viewport.bottom() {
            return;
        }
        window.scroll(
            "sovra-knowledge-view",
            ScrollDelta::Pixels(point(px(0.), viewport.center().y - center)),
            cx,
        );
    }
    panic!("Could not reach {id:?} on the Knowledge page");
}

/// Goes to one of the places of Knowledge the way a person does: back to the
/// home page if another one is open, then its **See all**, or the menu.
pub(super) fn open(window: &mut Window, id: &'static str, cx: &mut App) {
    window.render_frame(cx);
    if window.try_find("knowledge-overview").is_some() {
        window.click("knowledge-overview", cx);
        window.render_frame(cx);
    }
    if matches!(
        id,
        "knowledge-help" | "knowledge-happened" | "knowledge-menu-map"
    ) {
        window.click("knowledge-more", cx);
        window.render_frame(cx);
    } else {
        reveal(window, id, cx);
    }
    window.click(id, cx);
    window.render_frame(cx);
}
