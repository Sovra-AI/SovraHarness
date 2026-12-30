//! A board that fills in while Sovra's helper works goes along with it: each
//! new card comes into sight. It stands still for a person who reads or works
//! somewhere else on it, and offers a way to the newest card instead.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, IntoElement as _, ListScrollEvent, ListState, ParentElement as _,
    Styled as _, div,
};
use sovra_core::workflows::StepId;

use super::carry::Carry;
use super::keys::Stop;
use super::{BoardView, SHOW_FRAMES};
use crate::design;

/// The card that came last while the board was filled in.
#[derive(Debug, Default)]
pub(super) struct Newest {
    step: Option<StepId>,
    /// The person has gone somewhere else on the board.
    elsewhere: bool,
    /// How wide and how high the board was, in whole rems, when the card was
    /// last brought into sight.
    room: (u16, u16),
}

impl BoardView {
    /// The board says when the person scrolls away from the newest card, and
    /// when they are back at it.
    pub(super) fn notice_scrolling(list: &ListState, cx: &Context<Self>) {
        list.set_scroll_handler(cx.listener(|board, event: &ListScrollEvent, _, cx| {
            let Some(row) = board
                .newest
                .step
                .clone()
                .and_then(|step| board.row_of(&Stop::Card(step)))
            else {
                return;
            };
            let elsewhere = !event.visible_range.contains(&row);
            if board.newest.elsewhere != elsewhere {
                board.newest.elsewhere = elsewhere;
                cx.notify();
            }
        }));
    }

    /// Sovra's helper has made `step`.
    pub fn step_came(&mut self, step: StepId, cx: &mut Context<Self>) {
        let busy = self.editor.read(cx).subject().is_some()
            || self.choosing.is_some()
            || !matches!(self.carry, Carry::Nothing)
            || (self.by_keys && self.cursor.is_some());
        self.newest.elsewhere |= busy;
        if !self.newest.elsewhere {
            self.show = Some((Stop::Card(step.clone()), SHOW_FRAMES));
        }
        self.newest.step = Some(step);
        cx.notify();
    }

    /// Before the board is drawn: another window, or another size of its text,
    /// takes the newest card out of nobody's sight.
    pub(super) fn stay_with_the_newest(&mut self) {
        let room = (self.room, self.height);
        if self.newest.room == room {
            return;
        }
        self.newest.room = room;
        if !self.newest.elsewhere
            && let Some(step) = self.newest.step.clone()
        {
            self.show = Some((Stop::Card(step), SHOW_FRAMES));
        }
    }

    /// The helper is done: there is no newest card to go along with.
    pub fn no_more_come(&mut self, cx: &mut Context<Self>) {
        if self.newest.step.is_some() {
            self.newest = Newest::default();
            cx.notify();
        }
    }

    /// The way to the newest card, for a person who is somewhere else.
    pub(super) fn way_to_the_newest(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.newest.elsewhere {
            return None;
        }
        let step = self.newest.step.clone()?;
        self.board.card(&step)?;
        let t = design::tokens(cx);
        let b = &t.board;
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(t.space.medium)
                .flex()
                .justify_center()
                .px(t.space.medium)
                .child(
                    div()
                        .rounded(b.field_radius)
                        .bg(b.raise)
                        .shadow(b.popup_shadow.clone())
                        .child(
                            design::calm_button("workflow-newest", "Show the new step", cx)
                                .on_click(cx.listener(move |board, _, _, cx| {
                                    board.newest.elsewhere = false;
                                    board.show = Some((Stop::Card(step.clone()), SHOW_FRAMES));
                                    cx.stop_propagation();
                                    cx.notify();
                                }))
                                .map(design::in_sight),
                        ),
                )
                .into_any_element(),
        )
    }
}
