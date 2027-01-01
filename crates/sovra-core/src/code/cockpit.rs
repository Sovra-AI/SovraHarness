//! The Cockpit: the one session that needs the person, in front.
//!
//! A person with several coding sessions is needed by one of them at a time. This
//! module decides which: the waiting order of one project's sessions ([`queue`]),
//! and what each band of the screen says about them ([`bands`]). The Code page
//! draws what it is given here and decides nothing itself.
//!
//! Everything takes the cards of the project in front, in number order
//! ([`super::board::AgentBoard::by_number`]), and the time. Pure: no clock, no IO.

use super::board::{AgentAsk, AgentCard, AgentState};
use crate::Timestamp;

pub mod bands;

pub use bands::{Context, Focus, GoalLine, PROJECT_FOLDER, Place, Seat, focus, seats};

/// How long a decision waits before it is sent, so it can still be cancelled.
pub const HOLD_MS: i64 = 5_000;
/// How long decision keys and buttons are ignored after the screen moved on by
/// itself, so a key meant for the item before does not answer the next.
pub const ARM_MS: i64 = 700;
/// The same after the person picked a seat: they chose it, so it is shorter.
pub const ARM_SHOWN_MS: i64 = 400;
/// How long an answered item is kept out of the queue while the board catches up.
pub const SETTLE_MS: i64 = 10_000;

/// Something that can be in front.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
    /// A session, by its id.
    Session(String),
}

/// Why an item waits for the person, in the order they are shown: an exact
/// request blocks work now, finished work only waits to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Need {
    Request,
    Stuck,
    CheckFailing,
    Ready,
}

impl Need {
    /// Every need, in rank order.
    pub const ALL: [Self; 4] = [Self::Request, Self::Stuck, Self::CheckFailing, Self::Ready];

    /// The word beside its count in the title row.
    pub fn count_label(self) -> &'static str {
        match self {
            Self::Request => "Needs you",
            Self::Stuck => "Stuck",
            Self::CheckFailing => "Check failing",
            Self::Ready => "Ready",
        }
    }

    /// The words of the state pill on the item itself.
    pub fn pill(self) -> &'static str {
        match self {
            Self::Request => "Needs you",
            Self::Stuck => "Stuck",
            Self::CheckFailing => "Check failing",
            Self::Ready => "Ready to review",
        }
    }
}

/// One item that waits for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub item: Item,
    pub need: Need,
    /// When it entered its state ([`AgentCard::since`]).
    pub since: Timestamp,
    pub number: Option<u32>,
}

/// An ask, or a whole session, that the owner has already dealt with here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
    pub session_id: String,
    /// The one ask that was dealt with; `None` leaves the whole session out.
    pub call_id: Option<String>,
}

/// The sessions among `cards` that wait for the person, the one to show first
/// first: requests, then stuck, then finished work; inside each the longest wait,
/// then the session number. Whatever `skip` names counts as dealt with.
#[must_use]
pub fn queue(cards: &[&AgentCard], skip: &[Skip]) -> Vec<Waiting> {
    let mut waiting: Vec<Waiting> = cards
        .iter()
        .filter_map(|card| {
            Some(Waiting {
                need: need(card, skip)?,
                item: Item::Session(card.id.clone()),
                since: card.since,
                number: card.number,
            })
        })
        .collect();
    waiting.sort_by(|a, b| {
        // A card without a number goes last, as on the board.
        (a.need, a.since, a.number.is_none(), a.number, &a.item).cmp(&(
            b.need,
            b.since,
            b.number.is_none(),
            b.number,
            &b.item,
        ))
    });
    waiting
}

/// Why `card` waits, with what `skip` names taken as dealt with.
fn need(card: &AgentCard, skip: &[Skip]) -> Option<Need> {
    let skips = || skip.iter().filter(|skip| skip.session_id == card.id);
    if card.archived || skips().any(|skip| skip.call_id.is_none()) {
        return None;
    }
    // An interruption stands until it is carried on or left, whatever else waits.
    if card.unfinished.is_some() {
        return Some(Need::Request);
    }
    match card.state {
        AgentState::NeedsYou => card
            .asks
            .iter()
            .map(AgentAsk::call_id)
            .any(|ask| skips().all(|skip| skip.call_id.as_deref() != Some(ask)))
            .then_some(Need::Request),
        AgentState::Stuck => Some(Need::Stuck),
        AgentState::Finished => Some(Need::Ready),
        AgentState::Working | AgentState::Quiet => None,
    }
}

/// Where `item` stands in `queue` and how many wait: "Needs you 1 of 3" is
/// `(Some(0), 3)`. No place for an item that does not wait.
#[must_use]
pub fn position(queue: &[Waiting], item: Option<&Item>) -> (Option<usize>, usize) {
    let index = item.and_then(|item| queue.iter().position(|waiting| waiting.item == *item));
    (index, queue.len())
}

/// How many wait for each reason, in rank order. All zero is "All clear".
#[must_use]
pub fn counts(queue: &[Waiting]) -> [(Need, usize); 4] {
    Need::ALL.map(|need| {
        (
            need,
            queue.iter().filter(|waiting| waiting.need == need).count(),
        )
    })
}

#[cfg(test)]
#[path = "cockpit_tests.rs"]
mod tests;
