//! What every part of a project is drawn with: a line for one thing, the
//! heading over a few of them, the one line where there is nothing yet, and
//! what went wrong. None of them has an outline or stands in a box, but for a
//! problem, which has a tint so that it is not taken for a hint.
use super::*;
use design::TileTone;
use gpui_kit::component::button::Button;
use gpui_kit::{Div, ElementId, FontWeight};

/// What a line is about. The icon and the words say it as well as the colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Project,
    Chat,
    Folder,
    File,
    Note,
    Meeting,
    /// Words that were typed and not saved yet.
    Draft,
    Saved,
    Recording,
    Code,
    /// Kept in the project and not read now.
    Off,
    Failed,
}

impl Kind {
    pub(super) const fn of_source(kind: SourceKind) -> Self {
        match kind {
            SourceKind::Folder => Self::Folder,
            SourceKind::File => Self::File,
            SourceKind::Note => Self::Note,
        }
    }

    fn tone(self, cx: &App) -> TileTone {
        let t = design::tokens(cx);
        let [violet, sky, green, amber, pink, teal] = t.tiles.categories;
        match self {
            Self::Project | Self::Note => violet,
            Self::Chat | Self::Code => sky,
            Self::Meeting => green,
            Self::Folder | Self::Draft => amber,
            Self::File => pink,
            Self::Saved | Self::Recording => teal,
            Self::Off => t.tiles.neutral,
            Self::Failed => TileTone {
                background: t.board.failed_soft,
                foreground: t.board.failed,
            },
        }
    }
}

/// The coloured square with an icon at the start of a line.
fn tile(icon: IconName, kind: Kind, cx: &App) -> Div {
    let t = design::tokens(cx);
    let tone = kind.tone(cx);
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(t.board.tile)
        .rounded(t.board.tile_radius)
        .bg(tone.background)
        .child(
            Icon::new(icon)
                .size(t.board.icon)
                .text_color(tone.foreground),
        )
}

/// One thing in a list.
pub(super) struct Line {
    pub(super) icon: IconName,
    pub(super) kind: Kind,
    pub(super) name: SharedString,
    /// The quieter line under the name; empty for none.
    pub(super) detail: SharedString,
    /// Set when the quieter line is something to be told by itself, such as
    /// how far reading has come.
    pub(super) told: Option<Told>,
}

/// How a screen reader finds the quieter line of a [`Line`].
pub(super) struct Told {
    pub(super) id: ElementId,
    pub(super) role: Role,
    pub(super) words: SharedString,
}

/// The press that opens `what`. `spoken` is what a screen reader says for it,
/// and `here` marks the one that is open. It lies in a [`row`].
pub(super) fn line(
    id: impl Into<ElementId>,
    spoken: impl Into<SharedString>,
    what: Line,
    here: bool,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    let failed = what.kind == Kind::Failed;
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
        .child(tile(what.icon, what.kind, cx))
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
                        .text_color(if failed {
                            t.board.failed
                        } else {
                            t.text_secondary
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

pub(super) fn section_title(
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
pub(super) fn caption(id: &'static str, text: impl Into<SharedString>, cx: &App) -> AnyElement {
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
pub(super) fn row(cx: &App) -> Div {
    let t = design::tokens(cx);
    h_flex().w_full().min_w_0().items_center().gap(t.space.hair)
}

/// One part of the project's page: its name, what leads to all of it, and the
/// lines the caller adds. Each part keeps its place, also while it is empty.
pub(super) fn part(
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

/// "See all 6", said in full as "See all 6 chats".
pub(super) fn see_all(id: &'static str, count: Option<usize>, what: &str, cx: &App) -> Button {
    let shown = count.map_or_else(|| "See all".to_owned(), |count| format!("See all {count}"));
    design::text_button(id, shown.clone(), cx).accessibility_label(format!("{shown} {what}"))
}

/// The one quiet line of a part with nothing in it: what goes there, and the
/// press that puts something there.
pub(super) fn quiet(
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
pub(super) fn problem(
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
pub(super) fn panel_head(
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
pub(super) fn field(name: impl Into<SharedString>, what: impl IntoElement, cx: &App) -> Div {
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
