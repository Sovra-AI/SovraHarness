//! The whole board by keyboard. The board is one stop for the Tab key; the
//! arrows move a mark from card to card, and the mark is what every other key
//! is about. What is inside an open card has the keyboard for itself.

use gpui_kit::{Context, KeyDownEvent, Window};
use sovra_core::workflows::{Board, Card, Lane, Slot, StepId};

use super::carry::Carry;
use super::{BoardEvent, BoardView, SHOW_FRAMES};
use crate::workflow_panel::step_editor::StepEditor;

/// What the arrow keys can be on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stop {
    Start,
    Card(StepId),
    /// An empty place that says "Add a step".
    Place(Slot),
}

/// Where a card goes, while the person chooses that with the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Choosing {
    pub(super) step: StepId,
    /// Every place it can go to, in reading order.
    pub(super) places: Vec<Slot>,
    pub(super) at: usize,
}

/// Every stop in reading order, with the row of the list it is drawn in.
pub(super) fn stops(board: &Board) -> Vec<(Stop, usize)> {
    fn into(lane: &Lane, row: Option<usize>, last: bool, found: &mut Vec<(Stop, usize)>) {
        let count = lane.cards.len();
        for (at, card) in lane.cards.iter().enumerate() {
            let row = row.unwrap_or(at + 1);
            found.push((Stop::Card(card.step.clone()), row));
            if let Some(fork) = &card.fork {
                // What follows both paths takes the place of their own ends.
                let last = last && at + 1 == count;
                into(&fork.yes, Some(row), last, found);
                into(&fork.no, Some(row), last, found);
            }
        }
        if last && let Some(end) = &lane.end {
            found.push((Stop::Place(end.clone()), row.unwrap_or(count + 1)));
        }
    }
    let mut found = vec![(Stop::Start, 0)];
    into(&board.top, None, true, &mut found);
    found
}

/// The first stop of a path.
fn first_of(lane: &Lane) -> Option<Stop> {
    lane.cards
        .first()
        .map(|card| Stop::Card(card.step.clone()))
        .or_else(|| lane.end.clone().map(Stop::Place))
}

/// The card whose path `stop` is on, nearest first, and whether that is its
/// **Yes** path.
fn path_of<'a>(lane: &'a Lane, stop: &Stop) -> Option<(&'a Card, bool)> {
    lane.cards.iter().find_map(|card| {
        let fork = card.fork.as_ref()?;
        for (path, yes) in [(&fork.yes, true), (&fork.no, false)] {
            if let Some(further_in) = path_of(path, stop) {
                return Some(further_in);
            }
            let here = match stop {
                Stop::Start => false,
                Stop::Card(step) => path.cards.iter().any(|card| card.step == *step),
                Stop::Place(slot) => path.sequence == slot.sequence,
            };
            if here {
                return Some((card, yes));
            }
        }
        None
    })
}

impl BoardView {
    /// Whether the mark of the keyboard is drawn at `stop`. A person who uses
    /// the pointer never sees it.
    pub(super) fn cursor_shows(&self, stop: &Stop) -> bool {
        // While a card is moved the mark is on the place it would go to.
        self.by_keys && self.choosing.is_none() && self.cursor.as_ref() == Some(stop)
    }

    /// Handles one key. Returns whether the board used it.
    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let held = event.keystroke.modifiers;
        if held.control || held.platform || held.alt || held.function {
            return false;
        }
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            return self.leave(window, cx);
        }
        // A key pressed in a field of an open card is that field's.
        if !self.focus.is_focused(window) {
            return false;
        }
        if self.carry.is_going() {
            return false;
        }
        if self.choosing.is_some() {
            return self.key_on_places(key, cx);
        }
        self.key_on_cards(key, window, cx)
    }

    /// Escape: ends what is going on, one thing at a time.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.carry.is_going() {
            self.carry = Carry::Nothing;
        } else if self.choosing.take().is_some() {
        } else if self.editor.update(cx, StepEditor::step_back) {
            // A list or a question inside the card was what was open.
        } else if self.editor.read(cx).subject().is_some() {
            // The mark goes back to what was open.
            if self.cursor.is_none() {
                self.cursor = self
                    .open_place(cx)
                    .and_then(|slot| self.stop_before(&slot))
                    .or(Some(Stop::Start));
            }
            self.focus.focus(window, cx);
            cx.emit(BoardEvent::Close);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// The stop a place belongs to: itself, or the card before it.
    fn stop_before(&self, slot: &Slot) -> Option<Stop> {
        let itself = Stop::Place(slot.clone());
        if self.stops.iter().any(|(stop, _)| *stop == itself) {
            return Some(itself);
        }
        let cards = self.board.cards();
        let before = slot.index.checked_sub(1).and_then(|_| {
            cards
                .iter()
                .rev()
                .find(|card| card.slot.sequence == slot.sequence && card.slot.index < slot.index)
                .map(|card| card.step.clone())
        });
        before.map(Stop::Card)
    }

    fn put_cursor(&mut self, stop: Stop, cx: &mut Context<Self>) {
        self.show = Some((stop.clone(), SHOW_FRAMES));
        self.cursor = Some(stop);
        cx.notify();
    }

    fn key_on_cards(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stops = self.stops.clone();
        let Some(first) = stops.first().map(|(stop, _)| stop.clone()) else {
            return false;
        };
        let at = self
            .cursor
            .as_ref()
            .and_then(|on| stops.iter().position(|(stop, _)| stop == on));
        let Some((at, on)) = at.zip(self.cursor.clone()) else {
            // Before the mark is anywhere, a key only puts it somewhere.
            return match key {
                "up" | "down" | "left" | "right" | "home" | "enter" | "space" => {
                    self.put_cursor(first, cx);
                    true
                }
                "end" => {
                    if let Some((last, _)) = stops.last() {
                        self.put_cursor(last.clone(), cx);
                    }
                    true
                }
                _ => false,
            };
        };
        let to = match key {
            "up" => at.checked_sub(1).and_then(|at| stops.get(at)),
            "down" => stops.get(at + 1),
            "home" => stops.first(),
            "end" => stops.last(),
            "left" | "right" => {
                if let Some(stop) = self.across(&on, key == "left") {
                    self.put_cursor(stop, cx);
                }
                return true;
            }
            "enter" | "space" => {
                match on {
                    Stop::Start => self.press_start(window, cx),
                    Stop::Card(step) => self.press_card(&step, window, cx),
                    Stop::Place(slot) => self.press_place(&slot, cx),
                }
                return true;
            }
            "a" | "+" if self.may_change() => {
                let slot = match &on {
                    Stop::Start => self
                        .board
                        .top
                        .cards
                        .first()
                        .map(|card| card.slot.clone())
                        .or_else(|| self.board.top.end.clone()),
                    // After a card with two paths the first thing that comes
                    // is the start of the yes path.
                    Stop::Card(step) => self.board.after(step).or_else(|| {
                        let fork = self.board.card(step)?.fork.as_ref()?;
                        match first_of(&fork.yes)? {
                            Stop::Place(slot) => Some(slot),
                            Stop::Card(step) => Some(self.board.card(&step)?.slot.clone()),
                            Stop::Start => None,
                        }
                    }),
                    Stop::Place(slot) => Some(slot.clone()),
                };
                if let Some(slot) = slot {
                    self.press_place(&slot, cx);
                    self.show = Some((Stop::Place(slot), SHOW_FRAMES));
                }
                return true;
            }
            "m" if self.may_change() => {
                if let Stop::Card(step) = &on {
                    self.start_moving(step, cx);
                }
                return true;
            }
            "delete" | "backspace" if self.may_change() => {
                if let Stop::Card(step) = &on {
                    self.remove(step, cx);
                }
                return true;
            }
            _ => return false,
        };
        // At either end the key is still the board's: it does nothing.
        if let Some((stop, _)) = to {
            self.put_cursor(stop.clone(), cx);
        }
        true
    }

    /// From one path to the other one, or from the card over them into one.
    fn across(&self, on: &Stop, left: bool) -> Option<Stop> {
        if let Stop::Card(step) = on
            && let Some(fork) = self.board.card(step).and_then(|card| card.fork.as_ref())
        {
            return first_of(if left { &fork.yes } else { &fork.no });
        }
        let (card, yes) = path_of(&self.board.top, on)?;
        let fork = card.fork.as_ref()?;
        match (yes, left) {
            (true, false) => first_of(&fork.no),
            (false, true) => first_of(&fork.yes),
            (true, true) | (false, false) => None,
        }
    }

    // -----------------------------------------------------------------------
    // Moving a card with the keys
    // -----------------------------------------------------------------------

    /// Every place the card of `step` can go to, in reading order.
    pub(super) fn places_for(&self, step: &StepId) -> Vec<Slot> {
        self.board
            .places()
            .into_iter()
            .filter(|slot| !self.board.moves(step, slot).is_empty())
            .collect()
    }

    fn start_moving(&mut self, step: &StepId, cx: &mut Context<Self>) {
        let places = self.places_for(step);
        let Some(card) = self.board.card(step) else {
            return;
        };
        // The first press of an arrow goes on from where the card is.
        let order = self.board.places();
        let here = order.iter().position(|slot| *slot == card.slot);
        let at = places
            .iter()
            .position(|place| order.iter().position(|slot| slot == place) > here)
            .unwrap_or_else(|| places.len().saturating_sub(1));
        if places.is_empty() {
            return;
        }
        if self.editor.read(cx).subject().is_some() {
            cx.emit(BoardEvent::Close);
        }
        self.choosing = Some(Choosing {
            step: step.clone(),
            places,
            at,
        });
        self.show_target();
        cx.notify();
    }

    fn show_target(&mut self) {
        if let Some(slot) = self.choosing.as_ref().and_then(Choosing::target) {
            self.show = Some((Stop::Place(slot.clone()), SHOW_FRAMES));
        }
    }

    fn key_on_places(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(choosing) = &mut self.choosing else {
            return false;
        };
        let last = choosing.places.len().saturating_sub(1);
        match key {
            "up" | "left" => choosing.at = choosing.at.saturating_sub(1),
            "down" | "right" => choosing.at = (choosing.at + 1).min(last),
            "home" => choosing.at = 0,
            "end" => choosing.at = last,
            "enter" | "space" => {
                let (step, to) = (choosing.step.clone(), choosing.target().cloned());
                self.choosing = None;
                if let Some(to) = to {
                    self.move_card(&step, &to, cx);
                }
                cx.notify();
                return true;
            }
            _ => return false,
        }
        self.show_target();
        cx.notify();
        true
    }

    /// Puts a card somewhere else, and keeps it in sight there.
    pub(crate) fn move_card(&mut self, step: &StepId, to: &Slot, cx: &mut Context<Self>) {
        if !self.may_change() {
            return;
        }
        let edits = self.board.moves(step, to);
        if edits.is_empty() {
            return;
        }
        let stop = Stop::Card(step.clone());
        self.cursor = Some(stop.clone());
        self.show = Some((stop, SHOW_FRAMES));
        cx.emit(BoardEvent::Edits(edits));
    }

    /// What to do next while a card is moved with the keys.
    pub(super) fn choosing_words(&self) -> Option<String> {
        let choosing = self.choosing.as_ref()?;
        let card = self.board.card(&choosing.step)?;
        let to = self.board.place_words(choosing.target()?);
        Some(format!(
            "\u{201c}{}\u{201d} goes {to}. Enter puts it there, Escape leaves it where it was.",
            card.title
        ))
    }
}

impl Choosing {
    pub(super) fn target(&self) -> Option<&Slot> {
        self.places.get(self.at)
    }
}
