//! One piece in the gallery: a picture of what is inside, and under it its
//! name. The whole tile opens it. Nothing here runs or draws a page.
//!
//! Every piece has the same ground and the same ink, whatever its kind. Violet
//! is for the main action and what is chosen. What a piece is, its picture and the
//! line under its name say.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, assets::IconName, div, prelude::FluentBuilder as _,
};
use sovra_core::artifacts::Glance;

use crate::design::{self, SovraStyled as _, TextRole, library::LIBRARY};

/// What a piece looks like at a glance.
pub(crate) struct Picture<'a> {
    pub(crate) glance: &'a Glance,
    pub(crate) icon: IconName,
}

impl Picture<'_> {
    fn draw(&self, id: ElementId, group: SharedString, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let (ground, ink, sign) = (cx.theme().popover, cx.theme().foreground, t.text_secondary);
        let lifted = design::library::lifted(ground, ink);
        let line = || div().w_full().min_w_0().truncate();
        let body = match self.glance {
            Glance::Words(lines) => {
                v_flex()
                    .gap(t.space.compact)
                    .children(lines.iter().map(|line| {
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .line_clamp(3)
                            .when(line.heading, |line| line.font_weight(FontWeight::SEMIBOLD))
                            .child(line.text.clone())
                    }))
            }
            Glance::Points(points) => {
                v_flex()
                    .gap(t.space.compact)
                    .children(points.iter().map(|(done, text)| {
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .child(
                                Icon::new(if *done {
                                    IconName::SquareCheck
                                } else {
                                    IconName::Square
                                })
                                .size(t.board.icon_small)
                                .text_color(sign)
                                .flex_shrink_0(),
                            )
                            .child(line().child(text.clone()))
                    }))
            }
            Glance::Table { headers, rows } => {
                let row =
                    |cells: &[String], heading: bool| {
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .when(heading, |row| row.font_weight(FontWeight::SEMIBOLD))
                            .children(cells.iter().map(|cell| {
                                div().flex_1().min_w_0().truncate().child(cell.clone())
                            }))
                    };
                v_flex()
                    .gap(t.space.compact)
                    .child(row(headers, true))
                    .children(rows.iter().map(|cells| row(cells, false)))
            }
            Glance::Source(lines) => {
                v_flex().children(super::source_rows("", &lines.join("\n"), cx))
            }
            Glance::Sign(words) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(t.space.small)
                .child(Icon::new(self.icon).size(LIBRARY.sign).text_color(sign))
                .child(
                    div()
                        .max_w_full()
                        .whitespace_normal()
                        .text_center()
                        .text_color(t.text_secondary)
                        .child(*words),
                ),
        };
        div()
            .id(id)
            .test_support()
            .role(gpui_kit::Role::Note)
            .aria_label(self.glance.spoken())
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .p(t.space.medium)
            .rounded(t.radius.panel)
            .bg(ground)
            .group_hover(group, move |picture| picture.bg(lifted))
            .sovra_text(TextRole::Caption, cx)
            .text_color(ink)
            .text_left()
            .child(body.w_full().min_w_0())
            .into_any_element()
    }
}

/// The names a tile's parts are found by.
pub(crate) struct TileIds {
    pub(crate) tile: ElementId,
    pub(crate) picture: ElementId,
    pub(crate) open: ElementId,
    pub(crate) words: ElementId,
}

pub(crate) struct Tile<'a> {
    pub(crate) ids: TileIds,
    pub(crate) picture: Picture<'a>,
    /// What pressing it does, for a screen reader: "Open Garden plan".
    pub(crate) opens: String,
    /// The name, and the lines under it.
    pub(crate) words: Vec<AnyElement>,
    /// Small buttons beside the name.
    pub(crate) quick: Vec<Button>,
    /// Tiles stand one under the other, so pictures are lower.
    pub(crate) low: bool,
}

/// A tile that opens a piece, from its picture and from its name.
pub(crate) fn tile(
    tile: Tile<'_>,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let t = design::tokens(cx);
    let open = Rc::new(open);
    let from_words = open.clone();
    let group = SharedString::from(format!("{}-tile", tile.ids.tile));
    let picture = tile.picture.draw(tile.ids.picture, group.clone(), cx);
    v_flex()
        .id(tile.ids.tile)
        .group(group)
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            design::button(tile.ids.open, "", cx)
                .ghost()
                .rounded(t.radius.panel)
                .w_full()
                .h(if tile.low {
                    LIBRARY.picture_low
                } else {
                    LIBRARY.picture
                })
                .p_0()
                .whitespace_normal()
                .accessibility_label(tile.opens)
                .child(picture)
                .on_click(move |event, window, cx| open(event, window, cx))
                .map(design::in_sight),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .px(t.space.compact)
                .child(
                    v_flex()
                        .id(tile.ids.words)
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .on_click(move |event, window, cx| from_words(event, window, cx))
                        .children(tile.words),
                )
                .children(tile.quick),
        )
}

/// The name of a piece under its picture.
pub(crate) fn name(id: impl Into<ElementId>, title: &str, cx: &App) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Note)
        .aria_label(title.to_owned())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .line_clamp(2)
        .sovra_text(TextRole::Item, cx)
        .child(title.to_owned())
        .into_any_element()
}

/// A quiet line under the name.
pub(crate) fn caption(id: impl Into<ElementId>, text: String, cx: &App) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Note)
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(text)
        .into_any_element()
}

/// The sign of a piece on the gallery's ground, where there is no room for a picture.
pub(crate) fn badge(icon: IconName, cx: &App) -> Div {
    let t = design::tokens(cx);
    let b = t.board;
    h_flex()
        .flex_shrink_0()
        .size(b.tile)
        .items_center()
        .justify_center()
        .rounded(b.tile_radius)
        .bg(cx.theme().popover)
        .child(Icon::new(icon).size(b.icon).text_color(t.text_secondary))
}
