//! The look of the Artifacts library: its rows, and the plain words that choose
//! what is listed.

use gpui_kit::component::button::{ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, button::Button};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Bounds, ElementId, Hsla, IntoElement, Pixels, Rems, ScrollHandle, SharedString,
    Styled as _, canvas, point,
};

use super::{TextRole, button, scroll_by, styles::SovraStyled as _, tokens};

/// Sizes only the library uses.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LibraryTokens {
    /// The project or folder of a piece, beside its name.
    pub place: Rems,
    /// When it changed, at the end of its row.
    pub when: Rems,
    /// The least the search field is wide.
    pub search: Rems,
    /// The details beside an open piece.
    pub side: Rems,
    /// What opens from the bar over the list.
    pub panel: Rems,
    /// The least height that is still of use under its button.
    pub panel_least: Rems,
}

pub(crate) const LIBRARY: LibraryTokens = LibraryTokens {
    place: Rems(8.),
    when: Rems(6.5),
    search: Rems(14.),
    side: Rems(19.),
    panel: Rems(27.),
    panel_least: Rems(11.),
};

/// A row's ground while the pointer is on it.
pub(crate) fn row_lit(cx: &App) -> Hsla {
    cx.theme().foreground.alpha(0.05)
}

/// The part of a row that is pressed. The row lights up as a whole, so this has
/// no ground of its own.
pub(crate) fn row_button(id: impl Into<ElementId>, cx: &App) -> Button {
    let none = super::unseen();
    button(id, "", cx)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(none)
                .foreground(cx.theme().foreground)
                .hover(none)
                .active(none),
        )
        .bg(none)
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
/// to. What follows the keyboard leaves a click alone, so this moves the areas
/// around it by itself, given from the inside out. Place it as the last child
/// of a `relative()` element. It does so once for each `id`.
pub(crate) fn comes_into_sight<I: Into<ElementId>, const N: usize>(
    id: I,
    around: [&ScrollHandle; N],
) -> impl IntoElement + use<I, N> {
    let id = id.into();
    let around = around.map(Clone::clone);
    canvas(
        |_, _, _| {},
        // Painted, so every area around it knows its place and its length.
        move |mut drawn, (), window, cx| {
            let came = window.use_keyed_state(id, cx, |_, _| false);
            if came.update(cx, |came, _| std::mem::replace(came, true)) {
                return;
            }
            for area in &around {
                let open = area.bounds();
                let by = if drawn.top() < open.top() || drawn.size.height > open.size.height {
                    open.top() - drawn.top()
                } else {
                    (open.bottom() - drawn.bottom()).min(Pixels::ZERO)
                };
                drawn.origin.y += scroll_by(area, by);
            }
            // What was drawn moves in the next frame, and nothing else asks for one.
            window.on_next_frame(|window, _| window.refresh());
        },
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
