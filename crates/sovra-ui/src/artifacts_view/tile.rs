//! The sign of a piece on a ground of its own, over an open piece and an empty page.

use gpui_kit::component::{Icon, h_flex};
use gpui_kit::{App, Div, ParentElement as _, Styled as _, assets::IconName};

use crate::design;

/// The sign of a piece.
pub(crate) fn badge(icon: IconName, cx: &App) -> Div {
    let t = design::tokens(cx);
    let b = t.board;
    h_flex()
        .flex_shrink_0()
        .size(b.tile)
        .items_center()
        .justify_center()
        .rounded(b.tile_radius)
        .bg(t.matte)
        .child(Icon::new(icon).size(b.icon).text_color(t.text_secondary))
}
