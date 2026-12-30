//! The look of the Artifacts gallery: how large its pictures are, which tint a
//! piece has, and the plain words that choose what is listed.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, button::Button};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, ElementId, Hsla, Rems, SharedString, Styled as _};

use super::{TextRole, TileTone, button, styles::SovraStyled as _, tokens};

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
}

pub(crate) const LIBRARY: LibraryTokens = LibraryTokens {
    picture: Rems(11.),
    picture_low: Rems(7.),
    sign: Rems(2.),
    tile: Rems(14.),
    side: Rems(19.),
};

/// The most tiles side by side: more would make each too small to read.
pub(crate) const MOST_TILES: usize = 4;

/// The tint of a piece. The phones use the same one for the same sort of piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tint {
    Violet,
    Sky,
    Green,
    Amber,
    Pink,
    Teal,
    Neutral,
}

impl Tint {
    pub(crate) fn tone(self, cx: &App) -> TileTone {
        let tiles = tokens(cx).tiles;
        match self {
            Self::Violet => tiles.categories[0],
            Self::Sky => tiles.categories[1],
            Self::Green => tiles.categories[2],
            Self::Amber => tiles.categories[3],
            Self::Pink => tiles.categories[4],
            Self::Teal => tiles.categories[5],
            Self::Neutral => tiles.neutral,
        }
    }
}

/// A picture's ground while the pointer is on its tile.
pub(crate) fn lifted(ground: Hsla, ink: Hsla) -> Hsla {
    ground.blend(ink.opacity(0.07))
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
