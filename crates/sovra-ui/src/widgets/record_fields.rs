//! The small pieces the Decisions and Company records pages share: the row that moves
//! between them, an input that starts with saved wording, a heading with its text, and
//! the time a status is read at.
use gpui_kit::component::{
    Selectable as _, h_flex,
    input::{InputState, TextareaState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window, div,
};
use sovra_core::Timestamp;
use sovra_core::records::{KINDS, RecordPage};

use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::Shell;

/// Decisions, each kind of company record and the record settings. Both pages draw this
/// at the top of their own scrolling page, so it never takes height from a small window.
/// `None` is the Decisions page. A page with unsaved work keeps it and says so.
pub(crate) fn record_pages(
    shell: &WeakEntity<Shell>,
    current: Option<RecordPage>,
    cx: &App,
) -> gpui_kit::Div {
    let go = |page: Option<RecordPage>| {
        let shell = shell.clone();
        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(shell) = shell.upgrade() {
                shell.update(cx, |shell, cx| match page {
                    None => shell.open_decisions(cx),
                    Some(page) => shell.open_records(page, cx),
                });
            }
        }
    };
    let mut row = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(design::tokens(cx).space.small)
        .child(
            design::button("record-page-decisions", "Decisions", cx)
                .selected(current.is_none())
                .toggled(current.is_none())
                .on_click(go(None)),
        );
    for (index, spec) in KINDS.iter().enumerate() {
        let page = RecordPage::Kind(spec.kind);
        row = row.child(
            design::button(("record-kind", index), spec.page, cx)
                .selected(current == Some(page))
                .toggled(current == Some(page))
                .on_click(go(Some(page))),
        );
    }
    row.child(
        design::button("record-kind-settings", "Record settings", cx)
            .selected(current == Some(RecordPage::Settings))
            .toggled(current == Some(RecordPage::Settings))
            .on_click(go(Some(RecordPage::Settings))),
    )
}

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
pub(crate) fn reading(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    value: &str,
    cx: &App,
) -> gpui_kit::Div {
    v_flex().w_full().min_w_0().child(
        v_flex()
            .id(id)
            .test_support()
            .role(Role::Note)
            .aria_label(format!("{label}: {value}"))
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
            ),
    )
}
