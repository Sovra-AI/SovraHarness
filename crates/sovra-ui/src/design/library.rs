//! The look of the Artifacts gallery: how large its pictures are, and the
//! plain words that choose what is listed.

use gpui_kit::component::button::{ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, button::Button};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Bounds, ElementId, Hsla, IntoElement, Pixels, Rems, ScrollHandle, SharedString, Styled,
    canvas, point,
};

use super::{TextRole, button, scroll_by, styles::SovraStyled as _, tokens};

/// Sizes only the gallery uses.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LibraryTokens {
    /// How tall the picture of a piece is.
    pub picture: Rems,
    /// The same where tiles stand one under the other, so that the name of the
    /// piece is in sight too in a small window with large text.
    pub picture_low: Rems,
    /// How far down its frame a page begins, and while the pointer is on it.
    pub page_top: Rems,
    pub page_top_lit: Rems,
    pub frame_radius: Rems,
    /// The frame that shows beside a page, and beside a narrow one.
    pub page_side: Rems,
    pub page_side_narrow: Rems,
    /// The coloured part of what makes something new.
    pub make: Rems,
    /// The least one of those is wide.
    pub make_least: Rems,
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
    picture: Rems(12.5),
    picture_low: Rems(7.),
    page_top: Rems(2.25),
    page_top_lit: Rems(1.5),
    frame_radius: Rems(1.),
    page_side: Rems(1.5),
    page_side_narrow: Rems(4.),
    make: Rems(5.),
    make_least: Rems(5.5),
    sign: Rems(2.),
    tile: Rems(14.),
    side: Rems(19.),
    panel: Rems(27.),
};

/// The most tiles side by side: more would make each too small to read.
pub(crate) const MOST_TILES: usize = 4;

/// A page as it lies in its frame: its ground and its ink. Paper is light in both
/// themes, and a little dimmed in the dark one. What a program reads is on a dark page.
pub(crate) fn page(for_a_program: bool, cx: &App) -> (Hsla, Hsla) {
    use super::palette::{WHITE, colour, palette};
    use gpui_kit::component::ThemeMode::{Dark, Light};
    if for_a_program {
        let p = palette(Dark);
        return (colour(p.side), colour(p.text));
    }
    let paper = if cx.theme().mode.is_dark() {
        colour(WHITE).blend(colour(palette(Dark).canvas).alpha(0.14))
    } else {
        colour(WHITE)
    };
    (paper, colour(palette(Light).text))
}

/// The ground and the sign of what makes one kind of thing. Colour is for making
/// something: what a person made stays calm.
pub(crate) fn make_tone(tone: super::workflow::KindTone, cx: &App) -> (Hsla, Hsla) {
    let strong = if cx.theme().mode.is_dark() { 0.3 } else { 0.16 };
    (tokens(cx).canvas.blend(tone.ink.alpha(strong)), tone.ink)
}

/// A picture's ground while the pointer is on its tile.
pub(crate) fn lifted(ground: Hsla, ink: Hsla) -> Hsla {
    ground.blend(ink.opacity(0.07))
}

/// A press whose look is what it holds: it has no ground of its own.
pub(crate) fn plain_button(id: impl Into<ElementId>, cx: &App) -> Button {
    let none = super::unseen();
    Styled::rounded(button(id, "", cx), LIBRARY.frame_radius)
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
