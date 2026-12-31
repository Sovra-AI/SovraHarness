//! One piece in the library: its sign, its name and a few of its own words, then
//! where it belongs and when it changed. The whole row opens it.
//!
//! A row has no box. What a piece is, its sign and its words say. Violet is for
//! what is chosen and for a favorite.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, InteractiveElement as _, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, assets::IconName, div, prelude::FluentBuilder as _,
};

use crate::design::{
    self, SovraStyled as _, TextRole,
    library::{LIBRARY, row_button, row_lit},
};

/// The names a row's parts are found by.
pub(crate) struct RowIds {
    pub(crate) row: ElementId,
    pub(crate) open: ElementId,
    pub(crate) name: ElementId,
    pub(crate) gist: ElementId,
    pub(crate) place: ElementId,
    pub(crate) when: ElementId,
}

pub(crate) struct Row {
    pub(crate) ids: RowIds,
    pub(crate) icon: IconName,
    pub(crate) name: String,
    pub(crate) favorite: bool,
    /// A few of its own words.
    pub(crate) gist: String,
    /// What the person has to know about it, under its words.
    pub(crate) notice: Option<AnyElement>,
    /// Its project or folder.
    pub(crate) place: Option<String>,
    pub(crate) when: Option<String>,
    /// What pressing it does, for a screen reader: "Open Garden plan".
    pub(crate) opens: String,
    /// Small buttons that come up under the pointer and with the keyboard.
    pub(crate) quick: Vec<Button>,
    /// There is no room beside the name for where it belongs.
    pub(crate) narrow: bool,
}

pub(crate) fn row(
    row: Row,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let t = design::tokens(cx);
    let open = Rc::new(open);
    let from_end = open.clone();
    let group = SharedString::from(format!("{}-row", row.ids.row));
    let lit = row_lit(cx);
    let said = |id: ElementId, words: String, role: TextRole| {
        div()
            .id(id)
            .test_support()
            .role(gpui_kit::Role::Note)
            .aria_label(words.clone())
            .min_w_0()
            .truncate()
            .sovra_text(role, cx)
            .child(words)
    };
    let name = h_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(said(row.ids.name, row.name, TextRole::Item))
        .children(row.favorite.then(|| {
            Icon::new(IconName::StarFill)
                .size(t.board.icon_small)
                .flex_shrink_0()
                .text_color(cx.theme().link)
        }));
    let words = v_flex()
        .flex_1()
        .min_w_0()
        .child(name)
        .child(
            said(row.ids.gist, row.gist, TextRole::Detail)
                .w_full()
                .text_color(t.text_secondary),
        )
        .children(row.notice);
    let end = h_flex()
        .id((row.ids.row.clone(), "end"))
        .flex_shrink_0()
        .items_center()
        .gap(t.space.small)
        .cursor_pointer()
        .on_click(move |event, window, cx| from_end(event, window, cx))
        .when(!row.narrow, |end| {
            end.child(
                div()
                    .w(LIBRARY.place)
                    .flex_shrink_0()
                    .children(row.place.map(|place| {
                        said(row.ids.place, place, TextRole::Detail).text_color(t.text_secondary)
                    })),
            )
        })
        .child(
            h_flex()
                .w(LIBRARY.when)
                .flex_shrink_0()
                .justify_end()
                .children(row.when.map(|when| {
                    said(row.ids.when, when, TextRole::Detail).text_color(t.text_secondary)
                })),
        );
    // Out of sight and not gone: the keyboard comes to them, and shows them.
    let quick = row.quick.into_iter().map(|button| {
        button
            .opacity(0.)
            .group_hover(group.clone(), |button| button.opacity(1.))
            .focus_visible(|button| button.opacity(1.))
    });
    h_flex()
        .id(row.ids.row)
        .group(group.clone())
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.compact)
        .px(t.space.small)
        .rounded(t.radius.panel)
        .hover(move |row| row.bg(lit))
        .child(
            row_button(row.ids.open, cx)
                .rounded(t.radius.panel)
                .flex_1()
                .h_auto()
                .px_0()
                .py(t.space.small)
                .whitespace_normal()
                .accessibility_label(row.opens)
                .child(
                    design::row_line(cx)
                        .gap(t.space.medium)
                        .text_left()
                        .child(
                            Icon::new(row.icon)
                                .size(t.board.icon)
                                .flex_shrink_0()
                                .text_color(t.text_secondary),
                        )
                        .child(words),
                )
                .on_click(move |event, window, cx| open(event, window, cx))
                .map(design::in_sight),
        )
        .children(quick)
        .child(end)
}
