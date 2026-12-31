//! One piece in the gallery: a picture of what is inside, and under it its
//! name. The whole tile opens it. Nothing here runs or draws a page.
//!
//! The picture is the first page of the piece, as it lies in a frame. Every frame
//! is the same, whatever is in it, so the pages are what is seen.

use std::rc::Rc;

use gpui_kit::component::button::Button;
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
    /// The name over the words on the page.
    pub(crate) title: &'a str,
    pub(crate) icon: IconName,
}

impl Picture<'_> {
    /// The page in its frame. It goes on past the lower edge, as a page that
    /// peeks out of a folder does.
    fn draw(&self, id: ElementId, low: bool, group: SharedString, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let program = matches!(self.glance, Glance::Source(_));
        let sign = matches!(self.glance, Glance::Sign(_));
        let (paper, ink) = design::library::page(program || sign, cx);
        let faint = ink.alpha(0.72);
        let line = || div().w_full().min_w_0().truncate();
        let title = || {
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .line_clamp(2)
                .sovra_text(TextRole::SectionTitle, cx)
                .child(self.title.to_owned())
        };
        let body = match self.glance {
            Glance::Words(lines) => {
                // A piece with no name of its own is named after its first line.
                let named = lines.first().is_some_and(|first| {
                    first.text == self.title
                        || self
                            .title
                            .strip_suffix('…')
                            .is_some_and(|start| first.text.starts_with(start.trim_end()))
                });
                v_flex()
                    .gap(t.space.compact)
                    .children((!named).then(title))
                    .children(lines.iter().map(|line| {
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .when(line.heading, |line| line.font_weight(FontWeight::SEMIBOLD))
                            .child(line.text.clone())
                    }))
            }
            Glance::Points(points) => {
                v_flex()
                    .gap(t.space.compact)
                    .child(title())
                    .children(points.iter().map(|(done, text)| {
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .child(
                                Icon::new(if *done {
                                    IconName::CircleCheck
                                } else {
                                    IconName::Circle
                                })
                                .size(t.board.icon_small)
                                .text_color(faint)
                                .flex_shrink_0(),
                            )
                            .child(
                                line()
                                    .when(*done, |line| line.text_color(faint))
                                    .child(text.clone()),
                            )
                    }))
            }
            Glance::Table { headers, rows } => {
                let row =
                    |cells: &[String], heading: bool| {
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .py(t.space.compact)
                            .border_b_1()
                            .border_color(ink.alpha(0.12))
                            .when(heading, |row| row.font_weight(FontWeight::SEMIBOLD))
                            .children(cells.iter().map(|cell| {
                                div().flex_1().min_w_0().truncate().child(cell.clone())
                            }))
                    };
                v_flex()
                    .child(row(headers, true))
                    .children(rows.iter().map(|cells| row(cells, false)))
            }
            Glance::Source(lines) => v_flex()
                .font_family(cx.theme().mono_font_family.clone())
                .children(lines.iter().map(|code| line().child(code.clone()))),
            Glance::Sign(words) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(t.space.small)
                .child(Icon::new(self.icon).size(LIBRARY.sign).text_color(faint))
                .child(
                    div()
                        .max_w_full()
                        .whitespace_normal()
                        .text_center()
                        .text_color(faint)
                        .child(*words),
                ),
        };
        let (top, lit) = if low {
            (t.space.medium, t.space.small)
        } else {
            (LIBRARY.page_top, LIBRARY.page_top_lit)
        };
        let side = if sign && !low {
            LIBRARY.page_side_narrow
        } else {
            LIBRARY.page_side
        };
        let page = div()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .rounded_t(t.radius.small)
            .bg(paper)
            .when(program || sign, |page| {
                page.border_1().border_color(t.material_border)
            })
            .shadow(vec![t.elevated_shadow])
            .p(t.space.medium)
            .sovra_text(TextRole::Caption, cx)
            .text_color(ink)
            .text_left()
            .child(body.w_full().min_w_0());
        div()
            .id(id)
            .test_support()
            .role(gpui_kit::Role::Note)
            .aria_label(self.glance.spoken())
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(LIBRARY.frame_radius)
            .bg(t.matte)
            .px(side)
            .pt(top)
            .group_hover(group, move |frame| frame.pt(lit))
            .child(page)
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
    let picture = tile
        .picture
        .draw(tile.ids.picture, tile.low, group.clone(), cx);
    // Always in sight: a finger cannot point first, and must not press what it cannot see.
    let quick = tile.quick.into_iter().map(|button| {
        button
            .text_color(t.text_secondary)
            .when(tile.low, |button| button.bg(t.elevated))
            .group_hover(group.clone(), |button| button.bg(t.elevated))
    });
    let quick = h_flex()
        .absolute()
        .top(t.space.compact)
        .right(t.space.compact)
        .gap(t.space.compact)
        .children(quick);
    v_flex()
        .id(tile.ids.tile)
        .relative()
        .group(group.clone())
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            design::library::plain_button(tile.ids.open, cx)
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
                ),
        )
        .child(quick)
}

/// The name of a piece under its picture, and its star.
pub(crate) fn name(id: impl Into<ElementId>, title: &str, favorite: bool, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let name = div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Note)
        .aria_label(title.to_owned())
        .min_w_0()
        .truncate()
        .sovra_text(TextRole::Item, cx)
        .child(title.to_owned());
    h_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(name)
        .children(favorite.then(|| {
            Icon::new(IconName::StarFill)
                .size(t.board.icon_small)
                .flex_shrink_0()
                .text_color(cx.theme().link)
        }))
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
        .sovra_text(TextRole::Detail, cx)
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
        .bg(t.matte)
        .child(Icon::new(icon).size(b.icon).text_color(t.text_secondary))
}
