//! One card: what its step does in a few words, how it went, and its fields
//! while it is open.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    MouseButton, MouseDownEvent, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement, Styled as _, TestSupportExt as _, div,
};
use sovra_core::workflows::{Card, Piece, StepId, StepState, StepView, line_words};

use super::keys::Stop;
use super::{BoardEvent, BoardView, Fresh, named};
use crate::design::{self, SovraStyled as _, TextRole};
use crate::workflow_panel::look::{self, Face, TileSize};
use crate::workflow_panel::parts::shown;
use crate::workflow_panel::run_step::{self, Around};

impl BoardView {
    /// `step` as the run has it.
    pub(super) fn ran(&self, step: &StepId) -> Option<&StepView> {
        self.run.as_ref()?.steps.get(step)
    }

    pub(super) fn state_of(&self, step: &StepId) -> Option<StepState> {
        Some(self.ran(step)?.state)
    }

    /// What is said around a step of the run: whose clock, and which app.
    pub(super) fn around(&self, step: &StepId) -> Option<Around<'_>> {
        let run = self.run.as_ref()?;
        Some(Around {
            zone: &run.zone,
            app: run.apps.get(step).map(String::as_str),
            trial: run.trial,
        })
    }

    /// Everything a card says, for a screen reader and a paired phone.
    fn card_name(&self, card: &Card) -> SharedString {
        let mut said = vec![card.title.clone()];
        let line = line_words(&card.line);
        if !line.is_empty() {
            said.push(line);
        }
        if !card.looks_at.is_empty() {
            said.push(format!("Looks at {}", line_words(&card.looks_at)));
        }
        said.extend(card.needs.iter().map(|need| format!("To fill in: {need}")));
        if let Some(fresh) = self.fresh.get(&card.step) {
            said.push(fresh.word().to_owned());
        }
        if let (Some(ran), Some(around)) = (self.ran(&card.step), self.around(&card.step))
            && !matches!(ran.state, StepState::NotYet)
        {
            said.push(run_step::state_words(ran, around));
        }
        let ends_itself = |words: &String| words.ends_with(['.', '?', '!', '…']);
        let said: Vec<String> = said
            .into_iter()
            .map(|words| {
                if ends_itself(&words) {
                    words
                } else {
                    format!("{words}.")
                }
            })
            .collect();
        shown(said.join(" "))
    }

    /// The signs at the end of a card's first line.
    fn signs(&self, card: &Card, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut signs = Vec::new();
        if let Some(fresh) = self.fresh.get(&card.step) {
            signs.push(Self::fresh_sign(*fresh, &card.step, cx));
        }
        let state = self.state_of(&card.step);
        match state {
            None | Some(StepState::NotYet | StepState::NotReached | StepState::Skipped) => {}
            Some(StepState::NeedsYou) => signs.push(Self::your_turn(&card.step, cx)),
            Some(state) => signs.push(
                div()
                    .id(named("workflow-state", &card.step))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(state.words())
                    .flex_shrink_0()
                    .child(look::state_mark(state, cx))
                    .into_any_element(),
            ),
        }
        signs
    }

    fn fresh_sign(fresh: Fresh, step: &StepId, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        div()
            .id(named("workflow-fresh", step))
            .test_support()
            .role(Role::Label)
            .aria_label(fresh.word())
            .flex_shrink_0()
            .px(t.space.small)
            .rounded_full()
            .bg(b.accent_soft)
            .text_color(cx.theme().link)
            .sovra_text(TextRole::Caption, cx)
            .font_weight(FontWeight::MEDIUM)
            .child(fresh.word())
            .into_any_element()
    }

    /// "Your turn": the run waits for the person. A press goes to the question.
    fn your_turn(step: &StepId, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let asked = step.clone();
        div()
            .id(named("workflow-turn", step))
            .test_support()
            .role(Role::Button)
            .aria_label("Your turn: go to the question")
            .flex_shrink_0()
            .px(t.space.small)
            .py(t.space.hair)
            .rounded_full()
            .bg(b.you_soft)
            .text_color(b.you)
            .sovra_text(TextRole::Caption, cx)
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(BoardEvent::Answer(asked.clone()));
            }))
            .child("Your turn")
            .into_any_element()
    }

    /// The words of a card: its title, and one line about it.
    fn card_words(card: &Card, open: bool, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let under = if open {
            None
        } else if let Some(need) = card.needs.first() {
            Some(
                div()
                    .id(named("workflow-needs", &card.step))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(shown(need.clone()))
                    .w_full()
                    .min_w_0()
                    .text_color(b.you)
                    .text_ellipsis()
                    .line_clamp(2)
                    .child(shown(need.clone()))
                    .into_any_element(),
            )
        } else if card.line.is_empty() {
            None
        } else if card
            .line
            .iter()
            .any(|piece| matches!(piece, Piece::Chip { .. }))
        {
            Some(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    // Two lines of words, and nothing of a third.
                    .max_h(b.line_two)
                    .overflow_hidden()
                    .children(look::line(&card.line, cx))
                    .into_any_element(),
            )
        } else {
            Some(
                div()
                    .w_full()
                    .min_w_0()
                    .text_ellipsis()
                    .line_clamp(2)
                    .child(shown(line_words(&card.line)))
                    .into_any_element(),
            )
        };
        let looks_at = (!open && card.needs.is_empty() && !card.looks_at.is_empty()).then(|| {
            h_flex()
                .id(named("workflow-looks-at", &card.step))
                .test_support()
                .w_full()
                .min_w_0()
                .child(div().flex_shrink_0().child("Looks at\u{a0}"))
                .children(look::short_line(&card.looks_at, cx))
                .into_any_element()
        });
        v_flex()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_ellipsis()
                    .line_clamp(2)
                    .sovra_text(TextRole::Item, cx)
                    .text_color(cx.theme().foreground)
                    .child(shown(card.title.clone())),
            )
            .children(under.into_iter().chain(looks_at).map(|under| {
                div()
                    .w_full()
                    .min_w_0()
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(t.text_secondary)
                    .child(under)
            }))
            .into_any_element()
    }

    /// The first line of a card: its tile, its words and its signs. It is what
    /// a person presses to open the card, and carries to move it.
    fn card_head(&self, card: &Card, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let face = Face::of(
            card.kind,
            card.app.as_ref().and_then(|app| app.name.as_deref()),
        );
        let (pressed, held) = (card.step.clone(), card.step.clone());
        let on = self.cursor_shows(&Stop::Card(card.step.clone()));
        h_flex()
            .id(named("workflow-card", &card.step))
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(self.card_name(card))
            .aria_selected(open || on)
            // The board has the keyboard, and this is what it is on.
            .when(on, StatefulInteractiveElement::aria_active_descendant)
            .aria_expanded(open)
            .w_full()
            .min_w_0()
            .items_center()
            .gap(b.card_gap)
            .p(b.card_padding)
            .pr(t.space.medium)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.press_down(&held, event);
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if this.carry.is_going() {
                    // The card was carried and let go over itself.
                    this.let_go(cx);
                    return;
                }
                this.put_back(cx);
                // A double click is one press, and the card stays open.
                if event.click_count() == 1 {
                    this.press_card(&pressed, window, cx);
                }
            }))
            .child(look::tile(&face, card.kind.hue(), TileSize::Card, cx))
            .child(Self::card_words(card, open, cx))
            .children(self.signs(card, cx))
            .into_any_element()
    }

    /// The card of a step, in a place `room` rems wide.
    pub(super) fn card(&self, card: &Card, room: f32, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(test)]
        crate::workflow_panel::redraws::note(crate::workflow_panel::redraws::Built::Card);
        let t = design::tokens(cx);
        let b = &t.board;
        let open = self.is_open(card, cx);
        let stop = Stop::Card(card.step.clone());
        let on = self.cursor_shows(&stop);
        let state = self.state_of(&card.step);
        let shadow = match state {
            _ if open => b.open_shadow.clone(),
            Some(StepState::NeedsYou) => b.ringed(b.you, Some(b.you_glow)),
            Some(StepState::Running) => b.ringed(b.accent, Some(b.accent_glow)),
            _ if on => b.ringed(b.accent, None),
            _ if self.fresh.contains_key(&card.step) => b.ringed(b.accent_glow, None),
            _ => b.card_shadow.clone(),
        };
        let wide = self.width_of(card, room, cx);
        let head = self.card_head(card, open, cx);
        let head = if open {
            Self::head_of_an_open_card(head, cx)
        } else {
            head
        };
        v_flex()
            .id(named("workflow-step", &card.step))
            .test_support()
            .relative()
            .w_full()
            .min_w_0()
            .max_w(if open { b.card_open_width } else { wide })
            .rounded(b.card_radius)
            .border_1()
            .border_color(if open { cx.theme().transparent } else { b.line })
            .bg(b.surface)
            .shadow(shadow)
            .when(self.is_carried(&card.step), |card| {
                card.opacity(b.drag_origin_opacity)
            })
            .when(!open, |card| card.hover(|card| card.bg(b.raise)))
            // A press inside the card is not one beside it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(self.comes_into_sight(&stop, cx))
            .children(self.keyboard_mark(&stop))
            .child(head)
            .map(|body| {
                if open {
                    body.child(self.editor.clone())
                } else {
                    body.children(self.what_came_of_it(card, wide, cx))
                }
            })
            .into_any_element()
    }

    /// Notes where the card is that the keyboard is on, for the areas around
    /// the board to bring it into sight.
    pub(super) fn keyboard_mark(&self, stop: &Stop) -> Option<AnyElement> {
        self.cursor_shows(stop)
            .then(|| self.marked.probe().into_any_element())
    }
}
