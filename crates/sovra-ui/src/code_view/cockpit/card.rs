//! The decision card: the one thing the session in front needs from the person,
//! with everything needed to decide it and the answers under it.
//!
//! `sovra_core::code::cockpit::card` says which card it is. This file draws it
//! and turns a press into a decision: every answer is held for a moment
//! ([`CodeView::cockpit_decide`]), so it can still be cancelled while the next
//! session that waits is already in front.

use super::*;
use crate::code_view::waiting::{MORE, more_below, scroll_by};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::{HighlightStyle, StyledText};
use sovra_core::code::CodeAnswer;
use sovra_core::code::{engine, plain};

/// The longest request that stands as one chip beside the card's label. A
/// longer one, or one of several lines, is read in a room of its own under it.
const INLINE_REQUEST_CHARS: usize = 80;
/// Added to what a group of answers is called while a press would not count.
const NOT_YET: &str = "ready in a moment";
/// Said once everything it asked was answered from here.
const SENT: &str = "Your answer was sent. It carries on from here.";

/// What one kind of card is made of.
pub(super) struct Parts {
    /// The state in a word or two, in the state's colour: "Wants to run".
    pub(super) label: &'static str,
    /// Beside the label: what it is about, in a line. Always what is read aloud.
    pub(super) about: String,
    /// The line stands out: what is asked, what went wrong, what was finished.
    /// One that only reports (working, idle, sent) does not.
    pub(super) strong: bool,
    /// What is drawn for `about` when the drawn words are in two weights: the
    /// part that stands out, then the quieter rest ("1 file changed", "· not
    /// yet saved").
    pub(super) drawn: Option<(String, String)>,
    /// Drawn in place of `about`: the request itself as one chip.
    pub(super) chip: Option<AnyElement>,
    /// A control on the same line (**Stop**).
    pub(super) beside: Option<AnyElement>,
    /// Under that line: the request, the reason, what it said.
    pub(super) body: Vec<AnyElement>,
    /// A text box of the card. It stands apart from the group that takes the
    /// decision keys, so a letter typed in it can never decide anything.
    pub(super) field: Option<AnyElement>,
    pub(super) actions: Vec<AnyElement>,
}

impl Parts {
    /// A card whose line stands out.
    pub(super) fn strong(label: &'static str, about: impl Into<String>) -> Self {
        Self {
            strong: true,
            ..Self::new(label, about)
        }
    }

    pub(super) fn new(label: &'static str, about: impl Into<String>) -> Self {
        Self {
            label,
            about: about.into(),
            strong: false,
            drawn: None,
            chip: None,
            beside: None,
            body: Vec::new(),
            field: None,
            actions: Vec::new(),
        }
    }
}

/// How one answer of an approval is drawn.
#[derive(Clone, Copy)]
enum Look {
    /// The one to press: filled.
    Primary,
    Plain,
    /// No: the plain ground with its words in the danger colour.
    Danger,
}

/// What a group of answers is called, with "ready in a moment" while a press
/// on it would not count (`dim`).
pub(super) fn not_yet(name: impl Into<String>, dim: Option<f32>) -> String {
    let name = name.into();
    match dim {
        Some(_) => format!("{name}, {NOT_YET}"),
        None => name,
    }
}

/// A sentence of the card under its first line: why Sovra asks, what happens
/// next, what could not be done. More can be added to it, such as a colour.
pub(super) fn sentence(
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
    role: Role,
    cx: &App,
) -> design::Piece {
    let words = words.into();
    div()
        .id(id.into())
        .test_support()
        .role(role)
        .aria_label(words.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Note, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(words)
}

/// "1 more request from this session after this one".
pub(super) fn more_after_words(more_after: usize) -> Option<String> {
    match more_after {
        0 => None,
        1 => Some("1 more request from this session after this one".to_owned()),
        more => Some(format!(
            "{more} more requests from this session after this one"
        )),
    }
}

impl CodeView {
    /// The card of the session in front.
    pub(super) fn cockpit_card(
        &mut self,
        front: &Front,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        // One look at the time for the whole card: every control that would
        // not take a press now is drawn so, and no other.
        let dim = self.cockpit_arming(window, cx);
        let parts = match &front.card {
            Card::Approve {
                call_id,
                headline,
                why,
                more_after,
            } => self.cockpit_approve(
                front,
                call_id,
                headline,
                why.as_deref(),
                *more_after,
                window,
                cx,
            ),
            Card::Ask {
                call_id,
                questions,
                simple,
                more_after,
            } => self.cockpit_ask(front, call_id, questions, *simple, *more_after, dim, cx),
            Card::Interrupted { line } => Self::cockpit_interrupted(front, line, cx),
            Card::Stuck { line } => Self::cockpit_stuck(front, line, cx),
            Card::Ready { said, files, copy } => {
                self.cockpit_ready(front, said, *files, *copy, window, cx)
            }
            Card::Working { doing } => Self::cockpit_working(front, doing, dim, cx),
            Card::Idle { doing } => {
                let mut parts = Parts::new("Idle", doing.clone());
                let helper = front.seat.engine.as_deref().map_or(BUILT_IN_NAME, |id| {
                    engine::engine(id).map_or(id, |known| known.name)
                });
                parts.body.push(
                    sentence(
                        "code-cockpit-idle-note",
                        rules::idle_note(helper, &front.focus.place.name),
                        Role::Note,
                        cx,
                    )
                    .into_any_element(),
                );
                parts
            }
            Card::Sending { label } => {
                // The card is this session's own, so its name is not said again.
                // The line under the card counts down and has Cancel.
                let what = label
                    .strip_suffix(&format!(" for {}", front.name))
                    .unwrap_or(label);
                Parts::new(
                    "Sending",
                    format!("{what} is on its way. Cancel it in the line below, or press Esc."),
                )
            }
            Card::Sent => Parts::new("Sent", SENT),
        };
        // The state's three colours: its strong one down the card's side, its
        // ink for the label. Its word says the state; colour is not the only sign.
        let tones = design::Standing::of(front.seat.need, front.seat.state).tone(cx);
        let says = format!("{} {}: {}", front.name, parts.label, parts.about);
        let about = if let Some(chip) = parts.chip {
            chip
        } else {
            let words: AnyElement = match parts.drawn {
                Some((strong, quiet)) if !quiet.is_empty() => {
                    let rest = HighlightStyle {
                        color: Some(t.text_secondary),
                        font_weight: Some(gpui_kit::FontWeight::NORMAL),
                        ..HighlightStyle::default()
                    };
                    let from = strong.len();
                    let whole = format!("{strong} {quiet}");
                    let to = whole.len();
                    StyledText::new(whole)
                        .with_highlights([(from..to, rest)])
                        .into_any_element()
                }
                Some((strong, _)) => strong.into_any_element(),
                None => parts.about.clone().into_any_element(),
            };
            div()
                .id("code-cockpit-card-about")
                .test_support()
                .aria_label(parts.about)
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .when(parts.strong, |about| {
                    about.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                })
                .child(words)
                .into_any_element()
        };
        let first = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap_x(t.cockpit.gap)
            .gap_y(t.space.compact)
            .sovra_text(TextRole::Body, cx)
            .child(
                div()
                    .id("code-cockpit-card-label")
                    .test_support()
                    .aria_label(parts.label)
                    .flex_shrink_0()
                    .sovra_text(TextRole::Small, cx)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(tones.ink)
                    .child(parts.label),
            )
            .child(about)
            .children(parts.beside);
        let words = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.cockpit.card_gap)
            .child(first)
            .children(parts.body);
        // In a narrow page each answer has the page's width: four of them in a
        // row would be cut or too small to press.
        let stacked = self.cockpit.width == design::WidthClass::Compact;
        let actions = (!parts.actions.is_empty()).then(|| {
            div()
                .id("code-cockpit-actions")
                .test_support()
                .role(Role::Group)
                .aria_label(not_yet(readout::COCKPIT_ANSWERS, dim))
                .w_full()
                .min_w_0()
                .flex()
                .map(|row| {
                    if stacked {
                        row.flex_col().items_stretch()
                    } else {
                        row.flex_row().flex_wrap().items_center()
                    }
                })
                .gap(t.space.small)
                // A press in the moment after the screen moved was meant for the
                // session before and is not taken: the answers look it.
                .when_some(dim, gpui_kit::Styled::opacity)
                .children(parts.actions)
        });
        // The group the keyboard rests on, and that takes the card's own keys. A
        // question with several parts has a text box among its words, so that
        // card takes no letters at all.
        let letters = !matches!(&front.card, Card::Ask { simple: false, .. });
        let keyed = |group: gpui_kit::Div, cx: &mut Context<Self>| {
            self.cockpit_keyed(
                group.w_full().min_w_0().gap(t.cockpit.card_gap),
                letters,
                cx,
            )
        };
        let inside = match parts.field {
            None => keyed(v_flex(), cx).child(words).children(actions),
            Some(field) => v_flex()
                .w_full()
                .min_w_0()
                .gap(t.cockpit.card_gap)
                .child(words)
                .child(field)
                .child(keyed(v_flex(), cx).children(actions)),
        };
        // A flat lifted surface with no outline. The state's colour is the
        // card's own start edge and follows its corners.
        let (edge, near, far) = (t.cockpit.edge, t.space.medium, t.cockpit.card_pad_end);
        div()
            .id("code-cockpit-card")
            .test_support()
            .role(Role::Group)
            .aria_label(says)
            .w_full()
            .min_w_0()
            .rounded(t.radius.input)
            .bg(t.matte)
            .text_color(cx.theme().foreground)
            .border_color(tone(front.seat.need, front.seat.state, cx))
            .py(t.cockpit.inset)
            .map(|card| {
                if design::is_rtl(cx) {
                    card.border_r(edge).pr(near).pl(far)
                } else {
                    card.border_l(edge).pl(near).pr(far)
                }
            })
            .child(inside)
            .into_any_element()
    }

    /// A step waits to be allowed: what it is in a sentence, the exact request,
    /// why Sovra asks, what it would change, and the four answers.
    #[expect(
        clippy::too_many_arguments,
        reason = "the fields of one card variant, each drawn in its own place"
    )]
    fn cockpit_approve(
        &mut self,
        front: &Front,
        call_id: &str,
        headline: &str,
        why: Option<&str>,
        more_after: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Parts {
        let t = design::tokens(cx);
        let changes = matches!(
            &front.ask,
            Some(AgentAsk::Step { changes, .. }) if !changes.is_empty()
        );
        let mut parts = Parts::strong(
            if changes {
                "Wants to change"
            } else {
                "Wants to run"
            },
            headline,
        );
        // A short request of one line is the chip beside the label and is said
        // once. Anything longer keeps the sentence and its room to be read in.
        let inline = front
            .ask
            .as_ref()
            .and_then(AgentAsk::brief)
            .filter(|whole| {
                !whole.trim().contains('\n') && whole.chars().count() <= INLINE_REQUEST_CHARS
            });
        if let Some(whole) = inline {
            parts.chip = Some(
                div()
                    .id("code-cockpit-request")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(whole.clone())
                    .min_w_0()
                    .max_w_full()
                    .px(t.space.small)
                    .py(t.space.hair)
                    .rounded(t.cockpit.chip_radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(t.code_background)
                    .whitespace_normal()
                    .sovra_text(TextRole::Detail, cx)
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(whole.trim().to_owned())
                    .into_any_element(),
            );
        } else if let Some(ask) = &front.ask {
            parts
                .body
                .extend(self.cockpit_request(front, ask, window, cx));
        }
        parts.body.extend(why.map(|why| {
            sentence("code-cockpit-why", why.to_owned(), Role::Note, cx).into_any_element()
        }));
        parts.body.extend(more_after_words(more_after).map(|words| {
            sentence("code-cockpit-more-after", words, Role::Note, cx).into_any_element()
        }));
        let answer = |id: &'static str,
                      choice: plain::Choice,
                      answer: CodeAnswer,
                      key: Option<&'static str>,
                      look: Look| {
            let (session_id, call_id, name) =
                (front.id.clone(), call_id.to_owned(), front.name.clone());
            let button = match look {
                Look::Primary => design::card_button(
                    id,
                    choice.label,
                    key.map(|key| (key, design::KeyOn::Primary)),
                    cx,
                )
                .primary(),
                Look::Plain => design::card_button(
                    id,
                    choice.label,
                    key.map(|key| (key, design::KeyOn::Button)),
                    cx,
                ),
                Look::Danger => design::danger_words_button(id, choice.label, key, cx),
            };
            button
                .tooltip(choice.explains)
                .accessibility_label(format!("{}: {headline}", choice.label))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.cockpit_decide(
                        Decision {
                            session_id: session_id.clone(),
                            call_id: Some(call_id.clone()),
                            commands: vec![CodeCommand::Answer {
                                session_id: session_id.clone(),
                                call_id: call_id.clone(),
                                answer: answer.clone(),
                            }],
                            label: format!("{} for {name}", choice.label),
                            draft: None,
                            origin: Origin::Card,
                            stay: false,
                        },
                        window,
                        cx,
                    );
                }))
        };
        let allow = answer(
            "code-cockpit-allow",
            plain::ALLOW_ONCE,
            CodeAnswer::Allow,
            Some("A"),
            Look::Primary,
        );
        // What "always" covers is the program's to say, so no scope is named
        // here: the button's own explanation says what it does.
        let always = answer(
            "code-cockpit-always",
            plain::ALWAYS_ALLOW,
            CodeAnswer::AllowAlways,
            None,
            Look::Plain,
        );
        let deny = answer(
            "code-cockpit-deny",
            plain::DENY,
            CodeAnswer::Decline,
            Some("D"),
            Look::Danger,
        );
        let instead = {
            let call_id = call_id.to_owned();
            design::card_button("code-cockpit-instead", plain::INSTEAD.label, None, cx)
                .tooltip(format!(
                    "{} The box below is ready for your words.",
                    plain::INSTEAD.explains
                ))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.cockpit_to_box(
                        BoxMode::Instead {
                            call_id: call_id.clone(),
                        },
                        window,
                        cx,
                    );
                }))
        };
        parts.actions = vec![
            allow.into_any_element(),
            always.into_any_element(),
            instead.into_any_element(),
            // No stands apart from the three ways to go on.
            div().flex_1().into_any_element(),
            deny.into_any_element(),
        ];
        parts
    }

    /// Everything the step asks to do, never shortened, with what it would
    /// change. It wraps and scrolls in a room of its own, so a long request
    /// leaves the answers in sight and is read to its end with the arrow keys.
    ///
    /// Not the conversation's own `waiting_step`: that one draws a step of the
    /// open conversation's transcript and sizes and scrolls itself by that
    /// page, and the session in front here is known by its board card alone,
    /// with no transcript loaded. The two share how a room scrolls and what it
    /// says (`scroll_by`, `more_below`, `MORE`) and the change (`waiting_change`).
    fn cockpit_request(
        &mut self,
        front: &Front,
        ask: &AgentAsk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let whole = ask.whole();
        let (changes, rest) = self.waiting_change(&front.row, ask, cx).unzip();
        let inside = div()
            .rounded(t.cockpit.chip_radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(t.code_background)
            .px(t.space.small)
            .py(t.space.compact)
            .whitespace_normal()
            .sovra_text(TextRole::Small, cx)
            .font_family(cx.theme().mono_font_family.clone())
            .child(whole.clone())
            .children(changes);
        let (request, more) = self.cockpit_room(
            Room::Request,
            ask.call_id(),
            ("code-cockpit-request", "code-cockpit-request-more"),
            whole,
            inside,
            window,
            cx,
        );
        std::iter::once(request)
            .chain(more)
            .chain(rest.flatten())
            .collect()
    }

    /// Makes `inside` a room of the card: it is capped, scrolls by itself, is
    /// read to its end with the arrow and page keys, and says so while some of
    /// it is below what shows. `ids` are the room's own and that of the line
    /// that says there is more; `label` is all of what is read there.
    #[expect(
        clippy::too_many_arguments,
        reason = "one room: which, whose, its two ids, its words and its look"
    )]
    pub(super) fn cockpit_room(
        &mut self,
        room: Room,
        key: &str,
        ids: (&'static str, &'static str),
        label: String,
        inside: gpui_kit::Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let t = design::tokens(cx);
        let slot = match room {
            Room::Request => &mut self.cockpit.request,
            Room::ItSaid => &mut self.cockpit.it_said,
        };
        if slot.as_ref().is_none_or(|known| known.key != key) {
            // Measured when this frame is laid out; the next one can say so if
            // there is more of it than shows.
            let page = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                page.update(cx, |_, cx| cx.notify()).ok();
            });
            *slot = Some(Reading {
                key: key.to_owned(),
                scroll: ScrollHandle::new(),
                focus: cx.focus_handle().tab_index(0).tab_stop(true),
            });
        }
        let Some((scroll, focus)) = slot
            .as_ref()
            .map(|known| (known.scroll.clone(), known.focus.clone()))
        else {
            return (inside.into_any_element(), None);
        };
        let line = t.layout.control_height.to_pixels(window.rem_size());
        let mut shown = inside
            .id(ids.0)
            .test_support()
            .role(Role::Note)
            .aria_label(label)
            .w_full()
            .min_w_0()
            .max_h(t.layout.pane_request_max_height)
            .overflow_y_scroll()
            .track_scroll(&scroll);
        // A stop for the keyboard only where there is something to scroll.
        if scroll.max_offset().y > gpui_kit::Pixels::ZERO {
            let ring = cx.theme().ring;
            let reads = |down: bool, page: bool| {
                let scroll = scroll.clone();
                move |_: &mut Self, cx: &mut Context<Self>| {
                    scroll_by(&scroll, down, page, line);
                    cx.notify();
                }
            };
            let (up, down) = (reads(false, false), reads(true, false));
            let (page_up, page_down) = (reads(false, true), reads(true, true));
            shown = shown
                .track_focus(&focus)
                .key_context("CodeWaitingStep")
                .focus(move |style| style.border_color(ring))
                .on_action(cx.listener(move |view, _: &PaneLineUp, _, cx| up(view, cx)))
                .on_action(cx.listener(move |view, _: &PaneLineDown, _, cx| down(view, cx)))
                .on_action(cx.listener(move |view, _: &PanePageUp, _, cx| page_up(view, cx)))
                .on_action(cx.listener(move |view, _: &PanePageDown, _, cx| page_down(view, cx)));
        }
        let more = more_below(&scroll, line)
            .then(|| sentence(ids.1, MORE, Role::Note, cx).into_any_element());
        (shown.into_any_element(), more)
    }
}
