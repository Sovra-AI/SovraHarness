//! The chat kit: the pieces every conversation in Sovra is drawn from, built
//! once so the main chat, Code, the Sessions panes, People, groups and the
//! Cockpit show the same thing.
//!
//! Each is the chosen drawing's part of the same name (`c-conductor-chat.html`;
//! the line numbers in the comments are that file's). `docs/styling.md` → Chat
//! pieces lists them with their tokens and how a page uses them. Sizes are the
//! `cockpit` and `chat` tokens, so they follow the text size; the few the
//! drawing has nowhere else are named here. Everything mirrors in a language
//! that is read from the right.
//!
//! The pieces that were the Cockpit's first stay in `cockpit.rs`: the program
//! mark ([`avatar`]), the glass pill ([`message_pill`]), its chip
//! ([`message_chip`]), the round arrow ([`send_button`]) and the round tinted
//! mark ([`round_mark`]). This file adds the rest and never draws a second one
//! of those.

use std::fmt;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    shimmer::ShimmerText,
    text::TextViewStyle,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Rems, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled, StyledText, TestSupportExt as _, Window, div, img,
    prelude::FluentBuilder as _, relative,
};

use super::cockpit::{
    AvatarSize, ChipKind, Piece, RoundMark, Standing, chip_tones, message_pill, round_mark,
};
use super::styles::{SovraStyled as _, TextRole, markdown_style, unseen};
use super::tokens::tokens;
use super::{is_rtl, logo};

/// To each side of the words in the person's own bubble (the drawing's
/// `padding: 9px 15px`, line 258).
const BUBBLE_PAD: Rems = Rems(15. / 16.);
/// The column a step's key stands in: "Read", "Ran", "Step 3" (line 270).
const STEP_KEY: Rems = Rems(44. / 16.);
/// The widest a menu that opens from the message box gets (line 298).
const MENU_WIDTH: Rems = Rems(380. / 16.);
/// An emoji in a round mark, as a share of the mark's size.
const EMOJI_SHARE: f32 = 0.55;
/// The headings of a reply beside its 15px words: 17.25, 16 and 15.
const HEADINGS: [f32; 3] = [1.078_125, 1.0, 0.9375];

/// The widths a conversation is laid out by, read from the tokens that own
/// them. A page takes them from here and sets no chat width of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatMeasures {
    /// The column rows, bubbles, cards, tables, code and the message box share:
    /// 860 (`cockpit.column_width`; line 239).
    pub frame: Rems,
    /// Beside that column, on both sides: 28 (`cockpit.gutter`).
    pub gutter: Rems,
    /// The widest the paragraphs of a reply get: 736 (`chat.column_width`).
    /// Short replies look as the drawing's do; long ones stay readable.
    pub prose: Rems,
    /// The widest the person's own bubble gets: 560 (`cockpit.bubble_width`).
    pub bubble: Rems,
    /// From the column's edge to where a reply's words start: the 28 mark and
    /// the 12 after it, 40 (line 261).
    pub indent: Rems,
    /// Above and below one message, so two of them are 10 apart; small rows
    /// are this far apart: 5 (`cockpit.gap_small`; line 251).
    pub row_gap: Rems,
}

/// The widths of a conversation at the text size that shows.
#[must_use]
pub fn chat_measures(cx: &App) -> ChatMeasures {
    let t = tokens(cx);
    ChatMeasures {
        frame: t.cockpit.column_width,
        gutter: t.cockpit.gutter,
        prose: t.chat.column_width,
        bubble: t.cockpit.bubble_width,
        indent: Rems(t.chat.avatar.0 + t.cockpit.inset.0),
        row_gap: t.cockpit.gap_small,
    }
}

/// The 860 column of a conversation, centred in the room it is given (the
/// drawing's `max-width:860px;margin:0 auto`, lines 239 and 288). Put it in a
/// [`chat_gutters`] box, and the rows, cards and the message box in it.
pub fn chat_frame(cx: &App) -> Div {
    div()
        .w_full()
        .min_w_0()
        .max_w(chat_measures(cx).frame)
        .mx_auto()
}

/// The room a [`chat_frame`] stands in: as wide as its pane, with the 28
/// gutters at both sides (line 287).
pub fn chat_gutters(cx: &App) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .px(chat_measures(cx).gutter)
}

/// The box the paragraphs of a reply are read in: as wide as there is room
/// for, and no wider than the 736 reading measure. Tables, code and cards go
/// beside it in the frame, not in it.
pub fn chat_prose(cx: &App) -> Div {
    div().w_full().min_w_0().max_w(chat_measures(cx).prose)
}

/// The Markdown of a reply at 15 / 1.6: the paragraph gap and the code and
/// table blocks of [`markdown_style`], with headings of 17.25, 16 and 15. Set
/// `TextRole::Reply` on the box round the `TextView` ([`reply_row`] does). The
/// 16px `TextRole::Reading` and `markdown_style` stay as they are for the
/// pages that are not a conversation.
pub fn chat_markdown_style(cx: &App) -> TextViewStyle {
    let root = cx.theme().font_size;
    markdown_style(cx).heading_font_size(move |level, _| match level {
        1 => root * HEADINGS[0],
        2 => root * HEADINGS[1],
        _ => root * HEADINGS[2],
    })
}

/// Sovra's own round mark: the logo in colour on a quiet disc (the drawing's
/// `.av` shape, lines 84-101; the logo is the only brand mark, so Sovra has no
/// letters). `id` is the logo's, which says "Sovra logo". With `ring` the disc
/// makes way for a thin ring of that id, which says a reply is being written.
pub fn logo_mark(
    id: impl Into<ElementId>,
    size: AvatarSize,
    ring: Option<ElementId>,
    cx: &App,
) -> Div {
    let t = tokens(cx);
    let side = size.rems(cx);
    let offset = t.chat.avatar_ring_offset;
    let disc = if ring.is_some() {
        Rems(side.0 - offset.0 * 2.)
    } else {
        side
    };
    // The logo is 20 in the 28 mark, and never larger than the disc it is on.
    let picture = Rems((side.0 * (1. - t.space.small.0 / t.chat.avatar.0)).min(disc.0));
    h_flex()
        .relative()
        .size(side)
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .child(
            h_flex()
                .size(disc)
                .items_center()
                .justify_center()
                .rounded(t.radius.pill)
                .bg(t.subtle)
                .child(
                    div()
                        .id(id)
                        .test_support()
                        .role(Role::Image)
                        .aria_label("Sovra logo")
                        .size(picture)
                        .flex_shrink_0()
                        .child(img(logo(picture)).size_full()),
                ),
        )
        .children(ring.map(|ring| {
            div()
                .id(ring)
                .test_support()
                .absolute()
                .inset_0()
                .rounded(t.radius.pill)
                .border_1()
                .border_color(t.chat.avatar_ring)
        }))
}

/// A team helper's round mark: the emoji its person chose, in the same round
/// shape as a program's letters. `name` is what a screen reader calls it.
pub fn emoji_mark(
    id: impl Into<ElementId>,
    emoji: impl Into<SharedString>,
    size: AvatarSize,
    name: impl Into<SharedString>,
    cx: &App,
) -> Piece {
    let t = tokens(cx);
    let side = size.rems(cx);
    h_flex()
        .id(id)
        .test_support()
        .role(Role::Image)
        .aria_label(name.into())
        .size(side)
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(t.radius.pill)
        .bg(t.subtle)
        .border_1()
        .border_color(t.material_border)
        .text_size(Rems(side.0 * EMOJI_SHARE))
        .line_height(relative(1.))
        .child(emoji.into())
}

/// The line over a message, ready for parts of a page's own: 11.5 muted words
/// on one line (the drawing's `.cap`, line 253). Use [`caption`] for plain
/// words; use this with [`caption_lead`] and [`caption_rest`] where one part
/// has an id or a tooltip of its own, or a control stands at the end.
pub fn caption_line(cx: &App) -> Div {
    let t = tokens(cx);
    h_flex()
        .max_w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.compact)
        .when(is_rtl(cx), Styled::flex_row_reverse)
        .sovra_text(TextRole::Fine, cx)
        .text_color(cx.theme().muted_foreground)
        .whitespace_nowrap()
}

/// The part of a caption that stands out: "Claude · Opus" (the drawing's
/// `.cap b`, line 254). It is never cut.
pub fn caption_lead(words: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tokens(cx).text_secondary)
        .child(words.into())
}

/// The quiet rest of a caption: "· checkout-validation · 2 min ago". It is
/// cut where the line ends.
pub fn caption_rest(words: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(words.into())
}

/// What a caption says in one string: the lead, then the rest after a dot.
/// Either may be empty. A time is part of `rest` only where the data has one.
#[must_use]
pub fn caption_words(lead: &str, rest: &str) -> SharedString {
    match (lead.is_empty(), rest.is_empty()) {
        (_, true) => SharedString::from(lead.to_owned()),
        (true, false) => SharedString::from(rest.to_owned()),
        (false, false) => format!("{lead} · {rest}").into(),
    }
}

/// The caption over a message (lines 253-254): `lead` in semibold ("name ·
/// model"), then `rest` ("place · time") in the muted colour, 11.5, on one
/// line that is cut at its end. It reads as the whole line, with the role of
/// a caption. It is not a note: a paired phone reads the notes of a
/// conversation as lines of it, and a caption is not one.
/// Controls added as children stand after the words (read aloud).
pub fn caption(
    id: impl Into<ElementId>,
    lead: impl Into<SharedString>,
    rest: impl Into<SharedString>,
    cx: &App,
) -> Piece {
    let (lead, rest) = (lead.into(), rest.into());
    let says = caption_words(&lead, &rest);
    let name = HighlightStyle {
        color: Some(tokens(cx).text_secondary),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    caption_line(cx)
        .id(id)
        .test_support()
        .role(Role::Caption)
        .aria_label(says.clone())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(StyledText::new(says).with_highlights([(0..lead.len(), name)])),
        )
}

/// The box a reply's words stand in: 15 / 1.6 in the text colour, as wide as
/// the room it has. Give its `TextView` the [`chat_markdown_style`].
pub fn reply_body(body: impl IntoElement, cx: &App) -> Div {
    div()
        .w_full()
        .min_w_0()
        .sovra_text(TextRole::Reply, cx)
        .text_color(cx.theme().foreground)
        .child(body)
}

/// What a helper wrote (the drawing's `.msg`, lines 251-255, 260): its 28
/// round mark, then its [`caption`] over its words, with no bubble. The mark
/// stands beside the first line of the words, under the caption's line. `mark`
/// is an [`avatar`](super::avatar), a [`logo_mark`] or an [`emoji_mark`] at
/// `AvatarSize::Reply`; `body` is the words and whatever follows them (an
/// [`action_row`]).
pub fn reply_row(
    mark: impl IntoElement,
    caption: impl IntoElement,
    body: impl IntoElement,
    cx: &App,
) -> Div {
    let t = tokens(cx);
    let rtl = is_rtl(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.cockpit.inset)
        .my(t.cockpit.gap_small)
        .when(rtl, Styled::flex_row_reverse)
        .child(div().flex_shrink_0().pt(t.space.medium).child(mark))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .map(|column| {
                    if rtl {
                        column.items_end()
                    } else {
                        column.items_start()
                    }
                })
                .gap(t.space.hair)
                .child(caption)
                .child(reply_body(body, cx)),
        )
}

/// A later part of the same turn: no mark and no caption, its words at the
/// edge the first part's words start at (40 in).
pub fn reply_row_continued(body: impl IntoElement, cx: &App) -> Div {
    chat_inset(reply_body(body, cx), cx).my(tokens(cx).cockpit.gap_small)
}

/// A reply in a pane too narrow for a column of marks (under about 480): the
/// 20 mark (`AvatarSize::Line`) stands in the caption's line and the words
/// take the whole width.
pub fn reply_row_compact(
    mark: impl IntoElement,
    caption: impl IntoElement,
    body: impl IntoElement,
    cx: &App,
) -> Div {
    let t = tokens(cx);
    let rtl = is_rtl(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .my(t.cockpit.gap_small)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .when(rtl, Styled::flex_row_reverse)
                .child(div().flex_shrink_0().child(mark))
                .child(div().flex_1().min_w_0().child(caption)),
        )
        .child(reply_body(body, cx))
}

/// Starts `content` at the edge a reply's words start at, past the column the
/// marks stand in (the drawing's `padding-left:40px`, line 261). Give the
/// content `flex_1().min_w_0()` when it is to fill the row.
pub fn chat_inset(content: impl IntoElement, cx: &App) -> Div {
    let t = tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.cockpit.inset)
        .when(is_rtl(cx), Styled::flex_row_reverse)
        .child(div().flex_shrink_0().w(t.chat.avatar))
        .child(content)
}

/// The corners of the person's bubble, from the top start round to the bottom
/// start: 20, 20, 6, 20 with the small one at the far bottom, which is the
/// near one in a language read from the right.
fn bubble_corners(rtl: bool, cx: &App) -> [Pixels; 4] {
    let chat = &tokens(cx).chat;
    let (round, tail) = (chat.user_bubble_radius, chat.user_bubble_tail_radius);
    if rtl {
        [round, round, round, tail]
    } else {
        [round, round, tail, round]
    }
}

/// The person's own message (the drawing's `.msg.you`, lines 256-259): a
/// bubble at the far side, no wider than 560 or than its pane, under a small
/// caption. There is no avatar on the person's side.
#[derive(IntoElement)]
pub struct OwnBubble {
    id: ElementId,
    body: AnyElement,
    caption: Option<AnyElement>,
    beside: Option<AnyElement>,
    under: Option<AnyElement>,
    waiting: bool,
    share: Option<f32>,
}

impl fmt::Debug for OwnBubble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnBubble")
            .field("id", &self.id)
            .field("waiting", &self.waiting)
            .field("share", &self.share)
            .finish_non_exhaustive()
    }
}

/// The person's own words in their bubble. `id` is the bubble's own; `body`
/// is the words, which wrap (14 / 1.5 on `chat.user_bubble`, radii 20/20/6/20,
/// 9 above and below and 15 to each side).
pub fn own_bubble(id: impl Into<ElementId>, body: impl IntoElement) -> OwnBubble {
    OwnBubble {
        id: id.into(),
        body: body.into_any_element(),
        caption: None,
        beside: None,
        under: None,
        waiting: false,
        share: None,
    }
}

impl OwnBubble {
    /// The line over the bubble: "You to #1 checkout · 2 min ago". Use a
    /// [`caption`] with an empty lead.
    #[must_use]
    pub fn caption(mut self, caption: impl IntoElement) -> Self {
        self.caption = Some(caption.into_any_element());
        self
    }

    /// Buttons that stand before the bubble, level with its last line: play,
    /// fork and go back in Code.
    #[must_use]
    pub fn beside(mut self, buttons: impl IntoElement) -> Self {
        self.beside = Some(buttons.into_any_element());
        self
    }

    /// What stands under the bubble at the same side: an [`action_row`] with
    /// copy, share and read aloud.
    #[must_use]
    pub fn under(mut self, row: impl IntoElement) -> Self {
        self.under = Some(row.into_any_element());
        self
    }

    /// The message is not sent yet (the drawing's `.msg.you.wait`, line 259):
    /// no fill and a dashed edge. Say so in the caption too ("Waiting to be
    /// sent"), since an edge alone says nothing to a screen reader.
    #[must_use]
    pub fn waiting(mut self, waiting: bool) -> Self {
        self.waiting = waiting;
        self
    }

    /// The most of its pane the bubble takes, where that is less than the
    /// whole: `0.85` in a Sessions pane.
    #[must_use]
    pub fn share(mut self, share: f32) -> Self {
        self.share = Some(share);
        self
    }
}

impl RenderOnce for OwnBubble {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let chat = &t.chat;
        let rtl = is_rtl(cx);
        let [top_start, top_end, bottom_end, bottom_start] = bubble_corners(rtl, cx);
        let bubble = div()
            .id(self.id)
            .test_support()
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .px(BUBBLE_PAD)
            .py(t.cockpit.inset_seat)
            .rounded_tl(top_start)
            .rounded_tr(top_end)
            .rounded_br(bottom_end)
            .rounded_bl(bottom_start)
            // The edge is there in both, so a message is as large sent as it
            // was waiting.
            .border_1()
            .map(|bubble| {
                if self.waiting {
                    bubble
                        .border_dashed()
                        .border_color(t.cockpit.control_edge)
                        .text_color(cx.theme().foreground)
                } else {
                    bubble
                        .border_color(unseen())
                        .bg(chat.user_bubble)
                        .text_color(chat.user_bubble_foreground)
                }
            })
            .sovra_text(TextRole::Body, cx)
            .whitespace_normal()
            .child(self.body);
        let line = match self.beside {
            None => bubble.into_any_element(),
            Some(buttons) => h_flex()
                .max_w_full()
                .min_w_0()
                .items_end()
                .gap(t.space.small)
                .when(rtl, Styled::flex_row_reverse)
                .child(div().flex_shrink_0().child(buttons))
                .child(bubble)
                .into_any_element(),
        };
        let column = v_flex()
            .min_w_0()
            .max_w(t.cockpit.bubble_width)
            .map(|column| {
                if rtl {
                    column.items_start()
                } else {
                    column.items_end()
                }
            })
            .gap(t.space.hair)
            .children(self.caption)
            .child(line)
            .children(self.under);
        let side = |row: Div| {
            if rtl {
                row.justify_start()
            } else {
                row.justify_end()
            }
        };
        let row = side(h_flex().w_full().min_w_0().my(t.cockpit.gap_small));
        match self.share {
            None => row.child(column),
            Some(share) => row.child(
                side(h_flex().min_w_0().max_w(relative(share)).flex_shrink(1.)).child(column),
            ),
        }
    }
}

/// A quiet row of small buttons under a reply or a bubble: copy, save, share,
/// read aloud, retry. They wrap, stay visible and are reached with Tab; fill it
/// with `design::quiet_icon_button`s and pills. Under a bubble add
/// `.justify_end()`.
pub fn action_row(cx: &App) -> Div {
    let t = tokens(cx);
    h_flex()
        .max_w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.hair)
        .when(is_rtl(cx), Styled::flex_row_reverse)
        .text_color(t.text_secondary)
}

/// The rail alone (the drawing's `.steps::before`, line 264): a 2-wide line in
/// the border colour with `rows` 12 further in, in 12.5 secondary words. Use
/// [`steps_rail`] in a conversation; this is for a rail inside a card or a
/// pane that has no column of marks.
pub fn rail(rows: impl IntoIterator<Item = impl IntoElement>, cx: &App) -> Div {
    let t = tokens(cx);
    let rtl = is_rtl(cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .border_color(cx.theme().border)
        .map(|rail| {
            if rtl {
                rail.items_end().pr(t.cockpit.inset).border_r_2()
            } else {
                rail.items_start().pl(t.cockpit.inset).border_l_2()
            }
        })
        .sovra_text(TextRole::Small, cx)
        .text_color(t.text_secondary)
        .children(rows)
}

/// A run of steps on its rail (the drawing's `.steps`, lines 263-264): the
/// rail stands at the edge a reply's words start at and the rows 14 further
/// in. `rows` are a [`steps_header`] and, while it is open, its [`step_row`]s;
/// several blocks (thinking, the work log) may share one rail.
pub fn steps_rail(rows: impl IntoIterator<Item = impl IntoElement>, cx: &App) -> Div {
    chat_inset(rail(rows, cx), cx)
}

/// The one line a run of steps folds to (the drawing's `.steps-h`, lines
/// 265-268): a chevron, `title` in medium weight in the text colour ("Took 11
/// steps"), and while it is folded `tail` after a dot ("last: Ran npm test"),
/// cut at the end. At least 26 high, 12.5. `mark` stands before the title when
/// the run did not end well (a [`round_mark`] of 16); a clean run has none.
///
/// It says "{title} · {tail}. Show the steps" or "… Hide the steps" unless it
/// is given another name. Give it what a press does. A run that failed or was
/// stopped keeps its status as a wrapping line under this, and a live run
/// stays open.
pub fn steps_header(
    id: impl Into<ElementId>,
    open: bool,
    title: impl Into<SharedString>,
    tail: Option<SharedString>,
    mark: Option<AnyElement>,
    cx: &App,
) -> Button {
    fold_line(id, open, title.into(), false, tail, mark, cx)
}

/// The same line while what it folds still goes on: its title shimmers
/// ("Thinking… 12s"), and stands still where motion is reduced.
pub fn steps_header_live(
    id: impl Into<ElementId>,
    open: bool,
    title: impl Into<SharedString>,
    tail: Option<SharedString>,
    mark: Option<AnyElement>,
    cx: &App,
) -> Button {
    fold_line(id, open, title.into(), true, tail, mark, cx)
}

/// The line of [`steps_header`] and [`steps_header_live`].
fn fold_line(
    id: impl Into<ElementId>,
    open: bool,
    title: SharedString,
    live: bool,
    tail: Option<SharedString>,
    mark: Option<AnyElement>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let tail = tail.filter(|tail| !tail.is_empty());
    let words = tail
        .as_ref()
        .map_or_else(|| title.to_string(), |tail| format!("{title} · {tail}"));
    let does = if open {
        "Hide the steps"
    } else {
        "Show the steps"
    };
    let chevron = match (open, is_rtl(cx)) {
        (true, _) => IconName::ChevronDown,
        (false, false) => IconName::ChevronRight,
        (false, true) => IconName::ChevronLeft,
    };
    super::styles::button(id, "", cx)
        .small()
        .ghost()
        .h_auto()
        .min_h(t.cockpit.fold_height)
        .max_w_full()
        .px(t.space.compact)
        .rounded(t.radius.small)
        .icon(chevron)
        .accessibility_label(format!("{words}. {does}"))
        .toggled(open)
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .sovra_text(TextRole::Small, cx)
                .text_color(t.text_secondary)
                .children(mark)
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child(if live {
                            ShimmerText::new(title).into_any_element()
                        } else {
                            title.into_any_element()
                        }),
                )
                // Open, the steps themselves say what the last one was.
                .children(
                    tail.filter(|_| !open)
                        .map(|tail| div().min_w_0().truncate().child(format!("· {tail}"))),
                ),
        )
}

/// One step of an opened run (the drawing's `.srow`, lines 269-272): `key` in
/// a 44-wide muted 11.5 column ("Read", "Step 3"), the step's `words`, which
/// wrap, and `result` after them in the muted colour, or in the danger colour
/// with `bad`. A bad result says so in its words too ("failed"), never by its
/// colour alone. Without a `key` the words start at the rail.
pub fn step_row(
    key: Option<SharedString>,
    words: impl IntoElement,
    result: Option<SharedString>,
    bad: bool,
    cx: &App,
) -> Div {
    let t = tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .py(t.space.hair)
        .when(is_rtl(cx), Styled::flex_row_reverse)
        .sovra_text(TextRole::Small, cx)
        .line_height(relative(1.5))
        .text_color(t.text_secondary)
        .children(key.map(|key| {
            div()
                .flex_shrink_0()
                .w(STEP_KEY)
                .truncate()
                .sovra_text(TextRole::Fine, cx)
                .line_height(relative(1.63))
                .text_color(cx.theme().muted_foreground)
                .child(key)
        }))
        .child(div().flex_1().min_w_0().whitespace_normal().child(words))
        .children(result.map(|result| {
            div()
                .flex_shrink(1.)
                .min_w_0()
                .max_w(relative(0.5))
                .whitespace_normal()
                .text_color(if bad {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                })
                .child(result)
        }))
}

/// Something that happened, in one quiet line (the drawing's `.ev`, lines
/// 261-262): a 16 round mark, then the words in 12.5 secondary, which wrap; at
/// least 24 high and starting at the edge a reply's words start at. The tick
/// ([`RoundMark::Done`]) is only for something that worked; use `Quiet` for
/// what merely happened and `Problem` for what failed, whose words are in the
/// danger colour. Give it its role and name; a text button added as a child
/// stands at the end. In a pane with no column of marks, take the indent off
/// with `.pl_0()` (`.pr_0()` from the right).
pub fn event_row(
    id: impl Into<ElementId>,
    mark: RoundMark,
    words: impl IntoElement,
    cx: &App,
) -> Piece {
    let t = tokens(cx);
    let rtl = is_rtl(cx);
    let indent = chat_measures(cx).indent;
    let colour = match mark {
        RoundMark::Problem => cx.theme().danger,
        RoundMark::Done | RoundMark::Held | RoundMark::Quiet => t.text_secondary,
    };
    h_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .min_h(t.cockpit.pill_height)
        .items_center()
        .gap(t.space.small)
        .map(|row| {
            if rtl {
                row.flex_row_reverse().pr(indent)
            } else {
                row.pl(indent)
            }
        })
        .sovra_text(TextRole::Small, cx)
        .text_color(colour)
        .child(round_mark(mark, t.layout.badge_size, cx))
        .child(div().flex_1().min_w_0().whitespace_normal().child(words))
}

/// One line about a helper or a session in a list of them (the drawing's
/// `.cmp`, lines 244-250): the 20 mark, its `name` in medium weight, `text`
/// cut at the end and `end` (a time, a count) in 11.5; 28 high, radius 8, and
/// the button ground under the mouse. Only for lists of helpers or sessions:
/// a question or words that are sent out always wrap in full. Give it its
/// accessible name and what a press does.
pub fn compact_row(
    id: impl Into<ElementId>,
    mark: impl IntoElement,
    name: impl Into<SharedString>,
    text: impl Into<SharedString>,
    end: Option<SharedString>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let body = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .when(is_rtl(cx), Styled::flex_row_reverse)
        .sovra_text(TextRole::Small, cx)
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_shrink_0().child(mark))
        .child(
            div()
                .flex_shrink_0()
                .max_w(t.cockpit.calm_name_width)
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_secondary)
                .child(name.into()),
        )
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
        .children(end.map(|end| {
            div()
                .flex_shrink_0()
                .sovra_text(TextRole::Fine, cx)
                .child(end)
        }));
    super::styles::button(id, "", cx)
        .small()
        .ghost()
        .h_auto()
        .min_h(t.cockpit.talk_row)
        .w_full()
        .pl(t.space.compact)
        .pr(t.space.small)
        .rounded(t.radius.small)
        .child(body)
}

/// The same line about a helper where there is nothing to press (the helpers
/// of a work log): the 20 mark, its `name` in medium weight, what it does and
/// `end` (its state) in 11.5. Nothing of it is cut: `text` wraps, and goes
/// under the name where the pane is narrow or the text large. Give it its
/// accessible name.
pub fn compact_line(
    id: impl Into<ElementId>,
    mark: impl IntoElement,
    name: impl Into<SharedString>,
    text: impl Into<SharedString>,
    end: Option<AnyElement>,
    cx: &App,
) -> Piece {
    let t = tokens(cx);
    h_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .min_h(t.cockpit.talk_row)
        .flex_wrap()
        .items_center()
        .gap_x(t.space.small)
        .when(is_rtl(cx), Styled::flex_row_reverse)
        .sovra_text(TextRole::Small, cx)
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_shrink_0().child(mark))
        .child(
            div()
                .flex_shrink(1.)
                .min_w_0()
                .max_w_full()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_secondary)
                .child(name.into()),
        )
        .children(end.map(|end| {
            div()
                .flex_shrink_0()
                .sovra_text(TextRole::Fine, cx)
                .child(end)
        }))
        .child(
            div()
                .flex_grow_1()
                .flex_shrink_1()
                .flex_basis(t.cockpit.calm_name_width)
                .min_w_0()
                .max_w_full()
                .whitespace_normal()
                .child(text.into()),
        )
}

/// A card that asks the person something (the drawing's `.req`, line 194): the
/// matte ground with a radius of 14, no outline and no shadow, and the state's
/// colour as its own 3-wide start edge; 12 above and below, 16 at the start,
/// 14 at the end, 9 between its rows. Add an [`ask_label`], the question or
/// the exact words (which wrap in full), an [`ask_why`] and the answers. Give
/// it its role (`Role::Group`) and name.
pub fn ask_card(id: impl Into<ElementId>, standing: Standing, cx: &App) -> Piece {
    let t = tokens(cx);
    let (edge, near, far) = (t.cockpit.edge, t.space.medium, t.cockpit.card_pad_end);
    v_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.cockpit.card_gap)
        .rounded(t.radius.input)
        .bg(t.matte)
        .text_color(cx.theme().foreground)
        .border_color(standing.tone(cx).line)
        .py(t.cockpit.inset)
        .map(|card| {
            if is_rtl(cx) {
                card.border_r(edge).pr(near).pl(far)
            } else {
                card.border_l(edge).pl(near).pr(far)
            }
        })
        .sovra_text(TextRole::Body, cx)
}

/// The small word that says what a card is about, in the state's ink: "Wants
/// to run", "Asks", "Stuck" (the drawing's `.lab`, line 196).
pub fn ask_label(words: impl Into<SharedString>, standing: Standing, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .sovra_text(TextRole::Small, cx)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(standing.tone(cx).ink)
        .child(words.into())
}

/// Why Sovra asks, under the question: 13 / 1.5 in the secondary colour,
/// wrapping (the drawing's `.dk-why`, line 198).
pub fn ask_why(words: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Note, cx)
        .text_color(tokens(cx).text_secondary)
        .child(words.into())
}

/// One answer among several on a card (the drawing's `.choice`, lines
/// 201-206): the button ground with a radius of 12, 10 above and below and 12
/// to each side, `label` in 13.5 semibold over `detail` in 12.5 secondary.
/// Both wrap. It says the label, then the detail. Give it what a press does;
/// every choice of one question has the same weight.
pub fn choice_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    detail: Option<SharedString>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let theme = cx.theme();
    let label = label.into();
    let says = detail
        .as_ref()
        .map_or_else(|| label.to_string(), |detail| format!("{label}. {detail}"));
    let rtl = is_rtl(cx);
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(theme.button)
                .foreground(theme.foreground)
                .hover(theme.button_active)
                .active(theme.button_active),
        )
        // The toolkit thins a colour of our own at rest, so the ground is given again.
        .bg(theme.button)
        .cursor_pointer()
        .border_0()
        .h_auto()
        .w_full()
        .min_w_0()
        .rounded(t.cockpit.row_radius)
        .py(t.cockpit.gap)
        .px(t.cockpit.inset)
        .accessibility_label(says)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .map(|words| {
                    if rtl {
                        words.items_end().text_right()
                    } else {
                        words.items_start()
                    }
                })
                .child(
                    div()
                        .max_w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Detail, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .children(detail.map(|detail| {
                    div()
                        .max_w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Small, cx)
                        .line_height(relative(1.4))
                        .text_color(t.text_secondary)
                        .child(detail)
                })),
        )
}

/// The message pill for a box that grows with what is written (lines
/// 288-289): the same glass pill, 52 high with one line, whose chip and
/// buttons stay on the last line as the words take more. Add, in this order,
/// a [`pill_slot`] for the attach button, a [`pill_chip_slot`] for the chip, a
/// [`pill_field`] with the text field, and [`pill_slot`]s for the buttons and
/// the [`send_button`](super::send_button). Where there is no room for the
/// chip inside (a compact pane, 200% text, a short window), put it above the
/// pill.
pub fn message_pill_growing(id: impl Into<ElementId>, focused: bool, cx: &App) -> Piece {
    message_pill(id, focused, cx).items_end()
}

/// One line of the message pill: the round arrow's own 36, which with the 7
/// above and below and the pill's edge is its 52.
fn pill_line(cx: &App) -> Rems {
    tokens(cx).chat.send_size
}

/// A button in a [`message_pill_growing`]: centred on the pill's one line, and
/// so level with the last line once the words take more. It keeps its width.
pub fn pill_slot(control: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .flex_shrink_0()
        .h(pill_line(cx))
        .items_center()
        .child(control)
}

/// The chip in a [`message_pill_growing`]: a [`pill_slot`] that gives way, so
/// a long name is cut before the words or the arrow are pushed out.
pub fn pill_chip_slot(chip: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .flex_shrink(1.)
        .min_w_0()
        .h(pill_line(cx))
        .items_center()
        .child(chip)
}

/// The room of the words in a [`message_pill_growing`]: all the width the
/// chip and the buttons leave, one line centred, and as tall as the field
/// grows. The field has no edge of its own
/// (`.appearance(false).bordered(false)`).
pub fn pill_field(field: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .min_h(pill_line(cx))
        .justify_center()
        .child(field)
}

/// The chip of the message pill as something to press (the drawing's `.tgt`,
/// lines 290-294): the same 32-high pill with `lead` in the quiet colour and
/// `name` in semibold, and a small caret after them that says it opens a
/// choice. `chosen` is its look while that choice is open. It says "{lead}
/// {name}"; give it a tooltip and what a press does. The chip that cannot be
/// pressed is [`message_chip`](super::message_chip).
pub fn message_chip_button(
    id: impl Into<ElementId>,
    kind: ChipKind,
    lead: Option<&'static str>,
    name: impl Into<SharedString>,
    chosen: bool,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let theme = cx.theme();
    let name = name.into();
    let (ground, quiet, strong) = chip_tones(kind, cx);
    let ground = if chosen && kind == ChipKind::To {
        theme.button_active
    } else {
        ground
    };
    let says: SharedString =
        lead.map_or_else(|| name.clone(), |lead| format!("{lead} {name}").into());
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(ground)
                .foreground(quiet)
                .hover(ground.blend(strong.alpha(0.08)))
                .active(ground.blend(strong.alpha(0.14))),
        )
        // The toolkit thins a colour of our own at rest, so the ground is given again.
        .bg(ground)
        .cursor_pointer()
        .border_0()
        .flex_shrink(1.)
        .min_w_0()
        .max_w(t.cockpit.chip_max_width)
        .h(t.cockpit.chip_height)
        .min_h(t.cockpit.chip_height)
        .px(t.chat.message_padding)
        .rounded(t.radius.pill)
        .accessibility_label(says)
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.snug)
                .when(is_rtl(cx), Styled::flex_row_reverse)
                .sovra_text(TextRole::Small, cx)
                .text_color(quiet)
                .whitespace_nowrap()
                .when(kind == ChipKind::New, |chip| {
                    chip.child(
                        Icon::new(IconName::Plus)
                            .size(t.cockpit.inset)
                            .flex_shrink_0(),
                    )
                })
                .children(lead.map(|lead| div().flex_shrink_0().child(lead)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(strong)
                        .child(name),
                )
                .child(
                    Icon::new(IconName::ChevronDown)
                        .size(t.cockpit.inset)
                        .flex_shrink_0(),
                ),
        )
}

/// The panel of a menu that opens from the message box: skills, helpers,
/// modes, people to mention (the drawing's `.mention`, line 298). Glass with
/// its edge and shadow, a radius of 14, 6 inside, at most 380 wide and never
/// wider than its pane. Fill it with [`menu_panel_row`]s. Give it its role and
/// name, and place it: this only draws it.
pub fn menu_panel(id: impl Into<ElementId>, cx: &App) -> Piece {
    let t = tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .max_w(MENU_WIDTH)
        .p(t.space.snug)
        .rounded(t.radius.input)
        .bg(t.glass)
        .border_1()
        .border_color(t.glass_edge)
        .shadow(vec![t.glass_shadow])
        .text_color(cx.theme().foreground)
}

/// A row of a [`menu_panel`] (lines 300-301): 36 high with a radius of 10, as
/// wide as the panel, 13 words. Add what it shows as one child that is
/// `w_full().min_w_0()`, and give it its accessible name and what a press
/// does.
pub fn menu_panel_row(id: impl Into<ElementId>, cx: &App) -> Button {
    let t = tokens(cx);
    Button::new(id)
        .ghost()
        .cursor_pointer()
        .border_0()
        .w_full()
        .min_w_0()
        .h_auto()
        .min_h(t.layout.control_height)
        .px(t.space.small)
        .rounded(t.cockpit.line_radius)
        .sovra_text(TextRole::Note, cx)
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
