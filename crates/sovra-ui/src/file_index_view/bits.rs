//! What several parts of this page are drawn with, beside the shared parts.

use super::*;
use gpui_kit::component::button::Button;
use gpui_kit::{AnyElement, App, ElementId, Role, SharedString};

/// A few small words that stand by themselves, and are read out with `role`.
pub(super) fn note(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    role: Role,
    cx: &App,
) -> AnyElement {
    let words = words.into();
    div()
        .id(id)
        .test_support()
        .role(role)
        .aria_label(words.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Detail, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(design::paragraph(words))
        .into_any_element()
}

/// The same for something that comes up while a person looks on, such as how
/// far something is: a screen reader says it by itself.
pub(super) fn progress(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    let words = words.into();
    design::announced(
        div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(words.clone()),
    )
    .w_full()
    .min_w_0()
    .whitespace_normal()
    .sovra_text(TextRole::Detail, cx)
    .text_color(design::tokens(cx).text_secondary)
    .child(design::paragraph(words))
    .into_any_element()
}

/// One of a few things that leave each other out, or that are on or off.
pub(super) fn choice(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Button {
    design::text_button(id, words, cx)
        .selected(on)
        .toggled(on)
        .when(on, |button| {
            button
                .bg(design::tokens(cx).nav_active_background)
                .text_color(gpui_kit::component::ActiveTheme::theme(cx).foreground)
        })
}

/// A press that opens what stands under it, and says whether it is open.
pub(super) fn fold(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    open: bool,
    cx: &App,
) -> Button {
    design::text_button(id, words, cx)
        .icon(if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        })
        .toggled(open)
}

/// The press that leaves what is open. Beside the list it is a small cross. In
/// the place of the list it is the way back.
pub(super) fn leave(id: &'static str, narrow: bool, cx: &App) -> Button {
    // The phones turn these words into their own way back, in both cases.
    const WORDS: &str = "Back to folders";
    if narrow {
        design::text_button(id, WORDS, cx).icon(IconName::ChevronLeft)
    } else {
        design::quiet_icon_button(id, IconName::X, WORDS, cx)
    }
}

/// Presses that stand beside each other, and under each other where there is
/// no room.
pub(super) fn presses(cx: &App) -> gpui_kit::Div {
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(design::tokens(cx).space.small)
}
