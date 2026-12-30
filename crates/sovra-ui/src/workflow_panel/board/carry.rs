//! Carrying a card to another place with the pointer. A press on a card that
//! moves more than a little becomes a carry: the places it can go to light up
//! on the line, and the nearest one takes it when it is let go.

use gpui_kit::component::h_flex;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, SharedString, Styled as _,
    TestSupportExt as _, Window, deferred, div,
};
use sovra_core::workflows::{Slot, StepId};

use super::BoardView;
use crate::design::{self, SovraStyled as _, TextRole};
use crate::workflow_panel::look::{self, Face, TileSize};

/// The pointer, between the button going down on a card and coming up.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Carry {
    Nothing,
    /// The button went down and has not moved far: this may still be a press.
    Pressed {
        step: StepId,
        from: Point<Pixels>,
    },
    Carried {
        step: StepId,
        /// Every place it can go to.
        places: Vec<Slot>,
        /// Where it would go if it were let go now.
        target: Option<Slot>,
        at: Point<Pixels>,
    },
}

impl Carry {
    pub(super) const fn is_going(&self) -> bool {
        matches!(self, Self::Carried { .. })
    }
}

impl BoardView {
    /// Whether a card is being moved, with the pointer or with the keys.
    pub(super) fn is_moving(&self) -> bool {
        self.carry.is_going() || self.choosing.is_some()
    }

    /// Whether the card that is moved can go to `slot`.
    pub(super) fn is_offered(&self, slot: &Slot) -> bool {
        match (&self.carry, &self.choosing) {
            (Carry::Carried { places, .. }, _) => places.contains(slot),
            (Carry::Nothing | Carry::Pressed { .. }, Some(choosing)) => {
                choosing.places.contains(slot)
            }
            (Carry::Nothing | Carry::Pressed { .. }, None) => false,
        }
    }

    /// Whether the card that is moved would go to `slot` now.
    pub(super) fn is_target(&self, slot: &Slot) -> bool {
        match (&self.carry, &self.choosing) {
            (Carry::Carried { target, .. }, _) => target.as_ref() == Some(slot),
            (Carry::Nothing | Carry::Pressed { .. }, Some(choosing)) => {
                choosing.target() == Some(slot)
            }
            (Carry::Nothing | Carry::Pressed { .. }, None) => false,
        }
    }

    /// Whether `step` is the card that is on its way.
    pub(super) fn is_carried(&self, step: &StepId) -> bool {
        match (&self.carry, &self.choosing) {
            (Carry::Carried { step: carried, .. }, _) => carried == step,
            (Carry::Nothing | Carry::Pressed { .. }, Some(choosing)) => choosing.step == *step,
            (Carry::Nothing | Carry::Pressed { .. }, None) => false,
        }
    }

    pub(super) fn press_down(&mut self, step: &StepId, event: &MouseDownEvent) {
        if self.may_change() && event.button == MouseButton::Left {
            self.carry = Carry::Pressed {
                step: step.clone(),
                from: event.position,
            };
        }
    }

    pub(super) fn pointer_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) {
            // The button came up somewhere the board did not see.
            self.put_back(cx);
            return;
        }
        let at = event.position;
        let t = design::tokens(cx);
        let (step, places) = match &self.carry {
            Carry::Nothing => return,
            Carry::Pressed { step, from } => {
                let slop = t.board.drag_slop.to_pixels(window.rem_size());
                if (at.x - from.x).abs().max((at.y - from.y).abs()) <= slop {
                    return;
                }
                (step.clone(), self.places_for(step))
            }
            Carry::Carried { step, places, .. } => (step.clone(), places.clone()),
        };
        self.choosing = None;
        self.cursor = None;
        let target = self.nearest(&places, at);
        self.carry = Carry::Carried {
            step,
            places,
            target,
            at,
        };
        // Near the top or the bottom edge the board moves on, so a card can be
        // carried further than what is in sight.
        let view = self.list.viewport_bounds();
        let edge = t.board.field_height.to_pixels(window.rem_size());
        if at.y < view.top() + edge {
            self.list.scroll_by(-edge / 2.);
        } else if at.y > view.bottom() - edge {
            self.list.scroll_by(edge / 2.);
        }
        cx.notify();
    }

    /// The place among `places` that is nearest to `at`, of those in sight.
    fn nearest(&self, places: &[Slot], at: Point<Pixels>) -> Option<Slot> {
        let drawn = self.drawn.borrow();
        let view = self.list.viewport_bounds();
        if !view.contains(&at) {
            return None;
        }
        places
            .iter()
            .filter_map(|slot| {
                let place = drawn.get(slot)?.center();
                let far = (f32::from(place.x - at.x)).hypot(f32::from(place.y - at.y));
                Some((far, slot))
            })
            .min_by(|(one, _), (other, _)| one.total_cmp(other))
            .map(|(_, slot)| slot.clone())
    }

    /// The button came up over the board: the card goes to the place that is lit.
    pub(super) fn let_go(&mut self, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.carry, Carry::Nothing) {
            Carry::Nothing => return,
            Carry::Pressed { .. } => {}
            Carry::Carried { step, target, .. } => {
                if let Some(to) = target {
                    self.move_card(&step, &to, cx);
                }
            }
        }
        cx.notify();
    }

    /// The button came up beside the board: nothing is moved.
    pub(super) fn put_back(&mut self, cx: &mut Context<Self>) {
        if self.carry != Carry::Nothing {
            self.carry = Carry::Nothing;
            cx.notify();
        }
    }

    pub(super) fn carry_words(&self) -> Option<String> {
        let Carry::Carried { target, .. } = &self.carry else {
            return None;
        };
        Some(match target {
            Some(slot) => format!(
                "Let go to put it {}. Escape puts it back.",
                self.board.place_words(slot)
            ),
            None => "Carry it to a place on the line. Escape puts it back.".to_owned(),
        })
    }

    /// Notes where a place for a step is drawn.
    pub(super) fn place_probe(&self, slot: &Slot) -> AnyElement {
        let (drawn, slot) = (self.drawn.clone(), slot.clone());
        design::drawn_probe(move |at| {
            drawn.borrow_mut().insert(slot, at);
        })
        .into_any_element()
    }

    /// The card under the pointer while it is carried: its picture and its
    /// name, for the card itself stays where it is until it is let go.
    pub(super) fn carried_card(&self, _: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let Carry::Carried { step, at, .. } = &self.carry else {
            return None;
        };
        let card = self.board.card(step)?;
        let pane = self.pane.get()?;
        let t = design::tokens(cx);
        let b = &t.board;
        let face = Face::of(
            card.kind,
            card.app.as_ref().and_then(|app| app.name.as_deref()),
        );
        Some(
            deferred(
                h_flex()
                    .id("workflow-carried")
                    .test_support()
                    .absolute()
                    .left(at.x - pane.left())
                    .top(at.y - pane.top())
                    .max_w(b.card_width)
                    .items_center()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .pr(t.space.medium)
                    .rounded(b.card_radius)
                    .bg(b.raise)
                    .shadow(b.open_shadow.clone())
                    .child(look::tile(&face, card.kind.hue(), TileSize::Small, cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Item, cx)
                            .child(SharedString::from(card.title.clone())),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
