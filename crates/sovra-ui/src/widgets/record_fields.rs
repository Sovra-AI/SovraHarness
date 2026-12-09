//! The small pieces the Decisions and Company records pages share: an input that
//! starts with saved wording, a heading with its text, and the time a status is read at.
use gpui_kit::component::{
    input::{InputState, TextareaState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, ParentElement as _, Styled as _, Window, div,
};
use sovra_core::Timestamp;

use crate::design::{self, SovraStyled as _, TextRole};

/// The moment a page is drawn. Statuses with a date are read against it.
pub(crate) fn now() -> Timestamp {
    Timestamp(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| {
                i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
            }),
    )
}

pub(crate) fn input<V: 'static>(
    value: &str,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        state.set_value(value.to_owned(), window, cx);
        state
    })
}

pub(crate) fn textarea<V: 'static>(
    value: &str,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        let mut state = TextareaState::new(window, cx).auto_grow(3, 10);
        state.set_value(value.to_owned(), window, cx);
        state
    })
}

/// A heading and the saved wording under it.
pub(crate) fn reading(label: &str, value: &str, cx: &App) -> gpui_kit::Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap(design::tokens(cx).space.small)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(label.to_owned()),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .child(value.to_owned()),
        )
}
