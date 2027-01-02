//! The rows of a conversation as the Sessions panes, a private session and the
//! small Code message boxes draw them: thin wrappers over the chat kit
//! (`design/chat.rs`), so a pane reads as the Cockpit's conversation does.
//!
//! Nothing here has a size or a colour of its own. What differs between the
//! places is only the room: a pane among several has no column for the round
//! marks, so its mark stands in the caption's line and every row starts at
//! the pane's edge.

use super::*;
use gpui_kit::component::button::Button;
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{ElementId, SharedString};

/// The most of a pane the person's own bubble takes.
const OWN_SHARE: f32 = 0.85;

/// How much room a conversation has for the column of round marks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Room {
    /// A column of its own: the 28 mark hangs beside a reply and every other
    /// row starts where a reply's words do.
    Wide,
    /// A pane among several: the 20 mark stands in the caption's line and no
    /// row loses width to an indent.
    Narrow,
}

/// Who wrote a reply, over its words.
pub(super) struct Caption {
    /// Names the round mark and the caption.
    pub(super) key: SharedString,
    /// The program's id, for its letters; `None` is Sovra's own helper.
    pub(super) engine: Option<String>,
    /// "#1 Claude · Sonnet".
    pub(super) lead: SharedString,
    /// Where it works. A time is said only where one was recorded.
    pub(super) rest: SharedString,
}

/// What a helper wrote, as the Markdown it is: selectable, 15 / 1.6 with the
/// headings of a reply, and no wider than prose is read at.
pub(super) fn reply_words(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    cx: &App,
) -> gpui_kit::Div {
    design::chat_prose(cx).child(
        TextView::markdown(id, text.into())
            .style(design::chat_markdown_style(cx))
            .selectable(true)
            .scrollable(false),
    )
}

/// Words that are not a reply, exactly as they are: selectable and wrapping.
pub(super) fn plain_words(id: impl Into<ElementId>, text: impl Into<SharedString>) -> TextView {
    TextView::markdown(id, text.into())
        .selectable(true)
        .scrollable(false)
}

/// A helper's reply. With a `caption` it is the first of a run and shows the
/// round mark and who wrote it; without one it follows the reply above it.
pub(super) fn reply(
    room: Room,
    caption: Option<Caption>,
    body: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let Some(caption) = caption else {
        return match room {
            Room::Wide => design::reply_row_continued(body, cx),
            Room::Narrow => design::reply_body(body, cx).my(t.cockpit.gap_small),
        }
        .into_any_element();
    };
    let mark = design::avatar(
        SharedString::from(format!("{}-mark", caption.key)),
        caption.engine.as_deref(),
        match room {
            Room::Wide => design::AvatarSize::Reply,
            Room::Narrow => design::AvatarSize::Line,
        },
    );
    let words = design::caption(
        SharedString::from(format!("{}-caption", caption.key)),
        caption.lead,
        caption.rest,
        cx,
    );
    match room {
        Room::Wide => design::reply_row(mark, words, body, cx),
        Room::Narrow => design::reply_row_compact(mark, words, body, cx),
    }
    .into_any_element()
}

/// The person's own words: a bubble at the far side under "You to …". One
/// that `waiting` to be read has a dashed edge, and its caption says so.
pub(super) fn own(
    key: impl Into<SharedString>,
    says: impl Into<SharedString>,
    body: impl IntoElement,
    waiting: bool,
    cx: &App,
) -> AnyElement {
    let key = key.into();
    design::own_bubble(SharedString::from(format!("{key}-bubble")), body)
        .caption(design::caption(
            SharedString::from(format!("{key}-caption")),
            "",
            says,
            cx,
        ))
        .waiting(waiting)
        .share(OWN_SHARE)
        .into_any_element()
}

/// Steps on their rail: the one line a run folds to and, while it is open,
/// the steps under it; or one step that stands alone.
pub(super) fn steps(
    room: Room,
    rows: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> AnyElement {
    match room {
        Room::Wide => design::steps_rail(rows, cx),
        Room::Narrow => h_flex().w_full().min_w_0().child(design::rail(rows, cx)),
    }
    .into_any_element()
}

/// The line a run of steps folds to: "Took 11 steps · last: Ran npm test".
/// A run in which something failed keeps the sign of a problem before it,
/// folded and open, and its words say how many failed.
pub(super) fn steps_fold(
    id: impl Into<ElementId>,
    open: bool,
    words: &str,
    failed: usize,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    // "Took 11 steps", then what the last one was.
    let (title, tail) = words.split_once(" · ").unwrap_or((words, ""));
    let mark = (failed > 0).then(|| {
        design::round_mark(design::RoundMark::Problem, t.layout.badge_size, cx).into_any_element()
    });
    design::steps_header(
        id,
        open,
        title.to_owned(),
        Some(SharedString::from(tail.to_owned())),
        mark,
        cx,
    )
}

/// The steps of an opened run, one line each. One that failed is in the
/// danger colour, and its own words say that it failed.
pub(super) fn steps_list(
    id: impl Into<ElementId>,
    steps: &[(SharedString, bool)],
    cx: &App,
) -> AnyElement {
    v_flex()
        .id(id)
        .test_support()
        .role(Role::List)
        .aria_label(format!("The steps: {}", steps.len()))
        .w_full()
        .min_w_0()
        .children(steps.iter().map(|(step, failed)| {
            design::step_row(None, step.clone(), None, false, cx)
                .when(*failed, |row| row.text_color(cx.theme().danger))
        }))
        .into_any_element()
}

/// Something Sovra says happened: a round mark, then the words. A problem
/// has its own sign and colour; anything else a quiet dot, since a note does
/// not say whether it went well.
pub(super) fn event(
    room: Room,
    id: impl Into<ElementId>,
    error: bool,
    body: impl IntoElement,
    cx: &App,
) -> design::Piece {
    let mark = if error {
        design::RoundMark::Problem
    } else {
        design::RoundMark::Quiet
    };
    let row = design::event_row(id, mark, body, cx);
    match room {
        Room::Wide => row,
        Room::Narrow => row.px_0(),
    }
}

/// A quiet line of the conversation ("Nothing here yet."): 12.5 in the
/// secondary colour, wrapping. Give it its id, role and name.
pub(super) fn quiet_words(words: impl Into<SharedString>, cx: &App) -> gpui_kit::Div {
    div()
        .flex_1()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Small, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(words.into())
}

/// Starts a quiet row where a reply's words start, in a room that has a
/// column of marks; at the pane's edge otherwise.
pub(super) fn quiet(room: Room, content: impl IntoElement, cx: &App) -> gpui_kit::Div {
    match room {
        Room::Wide => design::chat_inset(content, cx),
        Room::Narrow => h_flex().w_full().min_w_0().child(content),
    }
}

/// The message box of a small Code surface: the one glass pill, with its chip
/// at the start, the words, and the round arrow on the last line. Where the
/// pill has no room for a field to type at beside the chip (a narrow pane,
/// large text), the words and the arrow go under the chip, inside the pill.
/// A box whose sending is the last step of a form has no arrow of its own.
pub(super) fn pill(
    id: impl Into<ElementId>,
    focused: bool,
    chip: impl IntoElement,
    field: impl IntoElement,
    send: Option<Button>,
    cx: &App,
) -> design::Piece {
    let t = design::tokens(cx);
    design::message_pill_growing(id, focused, cx)
        .flex_wrap()
        .child(design::pill_chip_slot(chip, cx))
        .child(
            h_flex()
                .flex_basis(t.cockpit.seat_min_width)
                .flex_grow(1.)
                .flex_shrink(1.)
                .min_w_0()
                .items_end()
                .gap(t.space.small)
                .child(design::pill_field(field, cx))
                .children(send.map(|send| design::pill_slot(send, cx))),
        )
}
