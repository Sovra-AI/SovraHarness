//! The look of the Artifacts gallery: how large its pictures are, and the
//! plain words that choose what is listed.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, button::Button};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Bounds, ElementId, Hsla, IntoElement, Rems, SharedString, Styled as _, canvas, point,
};

use super::{TextRole, button, styles::SovraStyled as _, tokens};

/// Sizes only the gallery uses.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LibraryTokens {
    /// How tall the picture of a piece is.
    pub picture: Rems,
    /// The same where tiles stand one under the other, so that the name of the
    /// piece is in sight too in a small window with large text.
    pub picture_low: Rems,
    /// The sign in a picture that has no words of its own to show.
    pub sign: Rems,
    /// The least a tile is wide.
    pub tile: Rems,
    /// The details beside an open piece.
    pub side: Rems,
    /// What opens from the bar over the gallery.
    pub panel: Rems,
}

pub(crate) const LIBRARY: LibraryTokens = LibraryTokens {
    picture: Rems(11.),
    picture_low: Rems(7.),
    sign: Rems(2.),
    tile: Rems(14.),
    side: Rems(19.),
    panel: Rems(27.),
};

/// The most tiles side by side: more would make each too small to read.
pub(crate) const MOST_TILES: usize = 4;

/// A picture's ground while the pointer is on its tile.
pub(crate) fn lifted(ground: Hsla, ink: Hsla) -> Hsla {
    ground.blend(ink.opacity(0.07))
}

/// Keeps what the keyboard comes to clear of the bar that floats over the first
/// `high` of a page. Place it as the last child of what scrolls.
pub(crate) fn clear_of_bar(high: Rems) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            if let Some(asked) = window.take_autoscroll() {
                let top = asked.top() - high.to_pixels(window.rem_size());
                window.request_autoscroll(Bounds::from_corners(
                    point(asked.left(), top),
                    asked.bottom_right(),
                ));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Brings what has just come up into sight, such as the question a press led
/// to, also after a click. Place it as the last child of a `relative()` element
/// in an area that follows the keyboard. It asks once for each `id`.
pub(crate) fn comes_into_sight(id: impl Into<ElementId>) -> impl IntoElement {
    let id = id.into();
    canvas(
        move |drawn, window, cx| {
            let asked = window.use_keyed_state(id, cx, |_, _| false);
            if !asked.update(cx, |asked, _| std::mem::replace(asked, true)) {
                window.request_autoscroll(drawn);
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Plain words that choose what is listed. The chosen one has a soft ground.
pub(crate) fn tab(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    button(id, label, cx)
        .small()
        .ghost()
        .rounded(t.radius.pill)
        .min_h(t.layout.compact_control_height)
        .sovra_text(TextRole::Detail, cx)
        .text_color(if chosen {
            cx.theme().foreground
        } else {
            t.text_secondary
        })
        .selected(chosen)
        .toggled(chosen)
        .when(chosen, |tab| tab.bg(t.nav_active_background))
}
