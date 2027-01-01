//! The decision card: the one thing the session in front needs from the person,
//! with everything needed to decide it and the answers under it.
//!
//! `sovra_core::code::cockpit::card` says which card it is. This file draws it
//! and turns a press into a decision: every answer is held for a moment
//! ([`CodeView::cockpit_decide`]), so it can still be cancelled while the next
//! session that waits is already in front.

use super::*;
use crate::code_view::agents::caption;
use crate::code_view::waiting::{MORE, more_below, note, scroll_by};
use gpui_kit::component::button::ButtonVariants;
use sovra_core::code::CodeAnswer;
use sovra_core::code::plain;

/// Said on the card of a session that does nothing.
const IDLE: &str = "Send it a message to give it something to do.";
/// Said once everything it asked was answered from here.
const SENT: &str = "Your answer was sent. It carries on from here.";

/// What one kind of card is made of.
pub(super) struct Parts {
    /// The state in a word or two, in the state's colour: "Wants to run".
    pub(super) label: &'static str,
    /// Beside the label: what it is about, in a line.
    pub(super) about: String,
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
    pub(super) fn new(label: &'static str, about: impl Into<String>) -> Self {
        Self {
            label,
            about: about.into(),
            beside: None,
            body: Vec::new(),
            field: None,
            actions: Vec::new(),
        }
    }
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
        let armed = self.cockpit_armed(window, cx);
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
            } => self.cockpit_ask(front, call_id, questions, *simple, *more_after, cx),
            Card::Interrupted { line } => Self::cockpit_interrupted(front, line, cx),
            Card::Stuck { line } => Self::cockpit_stuck(front, line, cx),
            Card::Ready { said, files, copy } => {
                self.cockpit_ready(front, said, *files, *copy, window, cx)
            }
            Card::Working { doing } => Self::cockpit_working(front, doing, cx),
            Card::Idle { doing } => {
                let mut parts = Parts::new("Idle", doing.clone());
                parts.body.push(caption(IDLE, cx).into_any_element());
                parts
            }
            Card::Sending { label } => {
                // The way to take it back is the line above the card.
                Parts::new("Sending", format!("{label} is on its way. Cancel above."))
            }
            Card::Sent => Parts::new("Sent", SENT),
        };
        let colour = tone(front.seat.need, front.seat.state, cx);
        let says = format!("{} {}: {}", front.name, parts.label, parts.about);
        let first = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap_x(t.space.small)
            .gap_y(t.space.hair)
            .child(
                div()
                    .id("code-cockpit-card-label")
                    .test_support()
                    .aria_label(parts.label)
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(colour)
                    .child(parts.label),
            )
            .child(
                div()
                    .id("code-cockpit-card-about")
                    .test_support()
                    .aria_label(parts.about.clone())
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Item, cx)
                    .child(parts.about),
            )
            .children(parts.beside);
        let words = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(first)
            .children(parts.body);
        let actions = (!parts.actions.is_empty()).then(|| {
            h_flex()
                .id("code-cockpit-actions")
                .test_support()
                .role(Role::Group)
                .aria_label(if armed {
                    "Answers"
                } else {
                    "Answers, ready in a moment"
                })
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                // A press in the moment after the screen moved was meant for the
                // session before and is not taken: the answers look it.
                .when(!armed, |row| row.opacity(t.cockpit.unarmed_opacity))
                .children(parts.actions)
        });
        // The group the keyboard rests on, and that takes the card's own keys.
        let ring = cx.theme().ring;
        let keyed = |group: gpui_kit::Div| {
            group
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .rounded(t.radius.small)
                .border_1()
                .border_color(design::unseen())
                .track_focus(&self.cockpit.card_focus)
                .focus(move |style| style.border_color(ring))
        };
        let inside = match parts.field {
            None => keyed(v_flex()).child(words).children(actions),
            Some(field) => v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(words)
                .child(field)
                .child(keyed(v_flex()).children(actions)),
        };
        h_flex()
            .id("code-cockpit-card")
            .test_support()
            .role(Role::Group)
            .aria_label(says)
            .w_full()
            .min_w_0()
            .items_stretch()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                // The state's colour down the card's side, as on its seat.
                div()
                    .flex_shrink_0()
                    .w(t.space.hair)
                    .rounded(t.radius.pill)
                    .bg(colour),
            )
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
        let changes = matches!(
            &front.ask,
            Some(AgentAsk::Step { changes, .. }) if !changes.is_empty()
        );
        let mut parts = Parts::new(
            if changes {
                "Wants to change"
            } else {
                "Wants to run"
            },
            headline,
        );
        if let Some(ask) = &front.ask {
            parts
                .body
                .extend(self.cockpit_request(front, ask, window, cx));
        }
        parts
            .body
            .extend(why.map(|why| note("code-cockpit-why".to_owned(), why.to_owned(), cx)));
        parts.body.extend(more_after_words(more_after).map(|words| {
            caption(words.clone(), cx)
                .id("code-cockpit-more-after")
                .test_support()
                .role(Role::Note)
                .aria_label(words)
                .into_any_element()
        }));
        let answer = |id: &'static str, choice: plain::Choice, answer: CodeAnswer| {
            let (session_id, call_id, name) =
                (front.id.clone(), call_id.to_owned(), front.name.clone());
            design::button(id, choice.label, cx)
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
        let instead = {
            let call_id = call_id.to_owned();
            design::button("code-cockpit-instead", plain::INSTEAD.label, cx)
                .ghost()
                .tooltip(plain::INSTEAD.explains)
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
            answer("code-cockpit-allow", plain::ALLOW_ONCE, CodeAnswer::Allow)
                .primary()
                .into_any_element(),
            answer(
                "code-cockpit-always",
                plain::ALWAYS_ALLOW,
                CodeAnswer::AllowAlways,
            )
            .into_any_element(),
            instead.into_any_element(),
            // No stands apart from the three ways to go on.
            div().flex_1().into_any_element(),
            answer("code-cockpit-deny", plain::DENY, CodeAnswer::Decline)
                .danger()
                .into_any_element(),
        ];
        parts
    }

    /// Everything the step asks to do, never shortened, with what it would
    /// change. It wraps and scrolls in a room of its own, so a long request
    /// leaves the answers in sight and is read to its end with the arrow keys.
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
        if self
            .cockpit
            .request
            .as_ref()
            .is_none_or(|room| room.call_id != ask.call_id())
        {
            // Measured when this frame is laid out; the next one can say so if
            // there is more of it than shows.
            let page = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                page.update(cx, |_, cx| cx.notify()).ok();
            });
            self.cockpit.request = Some(Reading {
                call_id: ask.call_id().to_owned(),
                scroll: ScrollHandle::new(),
                focus: cx.focus_handle().tab_index(0).tab_stop(true),
            });
        }
        let Some(room) = &self.cockpit.request else {
            return Vec::new();
        };
        let (scroll, focus) = (room.scroll.clone(), room.focus.clone());
        let line = t.layout.control_height.to_pixels(window.rem_size());
        let mut request = div()
            .id("code-cockpit-request")
            .test_support()
            .role(Role::Note)
            .aria_label(whole.clone())
            .w_full()
            .min_w_0()
            .max_h(t.layout.pane_request_max_height)
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .rounded(t.radius.small)
            .border_1()
            .border_color(t.material_border)
            .bg(t.code_background)
            .p(t.space.compact)
            .whitespace_normal()
            .font_family(cx.theme().mono_font_family.clone())
            .sovra_text(TextRole::Caption, cx)
            .child(whole)
            .children(changes);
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
            request = request
                .track_focus(&focus)
                .key_context("CodeWaitingStep")
                .focus(move |style| style.border_color(ring))
                .on_action(cx.listener(move |view, _: &PaneLineUp, _, cx| up(view, cx)))
                .on_action(cx.listener(move |view, _: &PaneLineDown, _, cx| down(view, cx)))
                .on_action(cx.listener(move |view, _: &PanePageUp, _, cx| page_up(view, cx)))
                .on_action(cx.listener(move |view, _: &PanePageDown, _, cx| page_down(view, cx)));
        }
        let more = more_below(&scroll, line)
            .then(|| note("code-cockpit-request-more".to_owned(), MORE.to_owned(), cx));
        std::iter::once(request.into_any_element())
            .chain(more)
            .chain(rest.flatten())
            .collect()
    }
}
