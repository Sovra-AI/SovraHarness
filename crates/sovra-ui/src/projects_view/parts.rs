//! What every part of a project is drawn with: a line for one thing, the
//! heading over a few of them, the one line where there is nothing yet, and
//! what went wrong. None of them has an outline or stands in a box, but for a
//! problem, which has a tint so that it is not taken for a hint.
use super::*;
use crate::artifacts_view::tile::badge;
use gpui_kit::component::button::Button;
use gpui_kit::{Div, ElementId, FontWeight, relative};

/// Whether a line needs the person's eye. What it is about is told by its icon
/// and its words, never by a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Fine,
    /// Words that were typed and not saved yet.
    Unsaved,
    Failed,
}

/// The icon at the start of a line, on the same quiet square as in the gallery
/// of saved work.
fn sign(icon: IconName, state: State, cx: &App) -> Div {
    let t = design::tokens(cx);
    if state != State::Failed {
        return badge(icon, cx);
    }
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(t.board.tile)
        .rounded(t.board.tile_radius)
        .bg(t.board.failed_soft)
        .child(
            Icon::new(icon)
                .size(t.board.icon)
                .text_color(t.board.failed),
        )
}

/// One thing in a list.
pub(crate) struct Line {
    pub(crate) icon: IconName,
    pub(crate) state: State,
    pub(crate) name: SharedString,
    /// The quieter line under the name; empty for none.
    pub(crate) detail: SharedString,
    /// Set when the quieter line is something to be told by itself, such as
    /// how far reading has come.
    pub(crate) told: Option<Told>,
}

/// How a screen reader finds the quieter line of a [`Line`].
pub(crate) struct Told {
    pub(crate) id: ElementId,
    pub(crate) role: Role,
    pub(crate) words: SharedString,
}

/// The press that opens `what`. `spoken` is what a screen reader says for it,
/// and `here` marks the one that is open. It lies in a [`row`].
pub(crate) fn line(
    id: impl Into<ElementId>,
    spoken: impl Into<SharedString>,
    what: Line,
    here: bool,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    design::button(id, "", cx)
        .ghost()
        .flex_1()
        .min_w_0()
        .h_auto()
        .justify_start()
        .gap(t.space.small)
        .px(t.space.small)
        .py(t.space.snug)
        .when(here, |line| line.bg(t.nav_active_background))
        .accessibility_label(spoken)
        .child(sign(what.icon, what.state, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_left()
                        .sovra_text(TextRole::Body, cx)
                        .font_weight(FontWeight::MEDIUM)
                        .child(what.name),
                )
                .when(!what.detail.is_empty(), |words| {
                    let detail = div()
                        .w_full()
                        .truncate()
                        .text_left()
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(match what.state {
                            State::Fine => t.text_secondary,
                            State::Unsaved => cx.theme().warning,
                            State::Failed => t.board.failed,
                        })
                        .child(what.detail);
                    words.child(match what.told {
                        Some(told) => detail
                            .id(told.id)
                            .test_support()
                            .role(told.role)
                            .aria_label(told.words)
                            .into_any_element(),
                        None => detail.into_any_element(),
                    })
                }),
        )
}

/// One thing on the project's page, in one line: what it is, its name and, at
/// the end, the little that is worth knowing before it is opened.
pub(crate) fn short(
    id: impl Into<ElementId>,
    spoken: impl Into<SharedString>,
    what: Line,
    here: bool,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    let tone = match what.state {
        State::Fine => t.text_secondary,
        State::Unsaved => cx.theme().warning,
        State::Failed => t.board.failed,
    };
    let sign = Icon::new(what.icon)
        .size(t.board.icon)
        .text_color(if what.state == State::Failed {
            tone
        } else {
            t.text_secondary
        });
    let end = (!what.detail.is_empty()).then(|| {
        let end = div().child(what.detail).text_color(tone);
        match what.told {
            Some(told) => end
                .id(told.id)
                .test_support()
                .role(told.role)
                .aria_label(told.words)
                .into_any_element(),
            None => end.into_any_element(),
        }
    });
    in_one_line(id, spoken, sign, what.name, end, here, cx)
}

/// A [`line`] in a list of its own, and a [`short`] one on the project's page.
pub(crate) fn line_for(
    on_the_page: bool,
    id: impl Into<ElementId>,
    spoken: impl Into<SharedString>,
    what: Line,
    cx: &App,
) -> Button {
    if on_the_page {
        short(id, spoken, what, false, cx)
    } else {
        line(id, spoken, what, false, cx)
    }
}

/// A [`short`] line with any sign before its name.
pub(crate) fn in_one_line(
    id: impl Into<ElementId>,
    spoken: impl Into<SharedString>,
    sign: impl IntoElement,
    name: SharedString,
    end: Option<AnyElement>,
    here: bool,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    design::button(id, "", cx)
        .ghost()
        .flex_1()
        .min_w_0()
        .h_auto()
        .min_h(t.layout.compact_control_height)
        .justify_start()
        .gap(t.space.small)
        .px(t.space.small)
        .when(here, |line| line.bg(t.nav_active_background))
        .accessibility_label(spoken)
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .w(t.board.icon)
                .child(sign),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_left()
                .sovra_text(TextRole::Body, cx)
                .child(name),
        )
        .children(end.map(|end| {
            div()
                .max_w(relative(0.5))
                .truncate()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(end)
        }))
}

pub(crate) fn section_title(
    id: &'static str,
    text: &'static str,
    cx: &App,
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(Role::Heading)
        .aria_label(text)
        .sovra_text(TextRole::SectionTitle, cx)
        .child(text)
}

/// A sentence that explains what stands beside it.
pub(crate) fn caption(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    let text = text.into();
    div()
        .id(id)
        .test_support()
        // Text with no role is not read out by a screen reader.
        .role(Role::Note)
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Detail, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(design::paragraph(text))
        .into_any_element()
}

/// Holds a [`line`] and, after it, what else can be done with the thing.
pub(crate) fn row(cx: &App) -> Div {
    let t = design::tokens(cx);
    h_flex().w_full().min_w_0().items_center().gap(t.space.hair)
}

/// One part of the project's page: its name, what leads to all of it, and the
/// lines the caller adds. Each part keeps its place, also while it is empty.
pub(crate) fn part(
    id: &'static str,
    title_id: &'static str,
    title: &'static str,
    more: Option<AnyElement>,
    cx: &App,
) -> impl IntoElement + gpui_kit::ParentElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(title)
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(t.space.small)
                .min_h(t.board.action_low)
                .px(t.space.small)
                .child(section_title(title_id, title, cx))
                .children(more),
        )
}

/// "See all 6", said in full as "See all 6 chats". One is not counted.
pub(crate) fn see_all(id: &'static str, count: Option<usize>, what: &str, cx: &App) -> Button {
    let shown = match count {
        Some(count) if count > 1 => format!("See all {count}"),
        _ => "See all".to_owned(),
    };
    design::text_button(id, shown.clone(), cx).accessibility_label(format!("{shown} {what}"))
}

/// What a menu shows. It paints outside what its button stands in, and says so:
/// otherwise a phone or an assistant takes it for cut off, and cannot press it.
pub(crate) fn floating(id: &'static str, what: AnyElement) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_expanded(true)
        .child(what)
        .into_any_element()
}

/// The one quiet line of a part with nothing in it: what goes there, and the
/// press that puts something there.
pub(crate) fn quiet(
    id: &'static str,
    words: impl Into<SharedString>,
    action: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let words = words.into();
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .px(t.space.small)
        .child(
            div()
                .id(id)
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(words)),
        )
        .children(action)
        .into_any_element()
}

/// Something that went wrong, beside what it is about, with what puts it right.
pub(crate) fn problem(
    id: &'static str,
    words: impl Into<SharedString>,
    action: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let words = words.into();
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .p(t.space.small)
        .rounded(t.radius.card)
        .bg(t.board.failed_soft)
        .child(
            Icon::new(IconName::CircleAlert)
                .size(t.board.icon)
                .flex_shrink_0()
                .text_color(t.board.failed),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .child(
                    design::announced(
                        div()
                            .id(id)
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(words.clone()),
                    )
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Detail, cx)
                    .child(design::paragraph(words)),
                )
                .children(action),
        )
        .into_any_element()
}

/// The top of what opens in the place of the list: the way back, its name, and
/// what can be done with the whole of it.
pub(crate) fn panel_head(
    back: Button,
    title_id: &'static str,
    title: impl Into<SharedString>,
    actions: Vec<AnyElement>,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let title = title.into();
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(design::in_sight(back))
        .child(
            div()
                .id(title_id)
                .test_support()
                .role(Role::Heading)
                .aria_label(title.clone())
                .flex_1()
                .min_w(t.board.name_least)
                .whitespace_normal()
                .line_clamp(2)
                .sovra_text(TextRole::Title, cx)
                .child(title),
        )
        .children(actions)
        .into_any_element()
}

/// A field with its name over it.
pub(crate) fn field(name: impl Into<SharedString>, what: impl IntoElement, cx: &App) -> Div {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::Detail, cx)
                .font_weight(FontWeight::MEDIUM)
                .child(name.into()),
        )
        .child(what.into_any_element())
}
