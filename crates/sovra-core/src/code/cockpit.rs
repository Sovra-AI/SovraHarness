//! The Cockpit: the one session that needs the person, in front.
//!
//! A person with several coding sessions is needed by one of them at a time. This
//! module decides which: the waiting order of one project's sessions ([`queue`]),
//! what each band of the screen says about them ([`bands`], [`card`], [`files`],
//! [`talk`]), and which of them is in front as the person decides, steps and new
//! requests arrive ([`state`]). The Code page draws what it is given here and
//! decides nothing itself.
//!
//! Everything takes the cards of the project in front, in number order
//! ([`super::board::AgentBoard::by_number`]), and the time. Pure: no clock, no IO.

use super::board::{AgentAsk, AgentCard, AgentState};
use crate::Timestamp;

pub mod bands;
pub mod card;
pub mod files;
pub mod lines;
pub mod state;
pub mod talk;

pub use bands::{
    Context, Focus, GoalLine, PROJECT_FOLDER, Place, READY_FOR_A_TASK, Seat, doing, focus,
    goal_line, monogram, name, seats, title, waited,
};
pub use card::{
    Card, CopyState, WANTS_TO_CHANGE, WANTS_TO_RUN, Wants, card, instead_commands, save_message,
    wants,
};
pub use files::{
    EditedFile, FilesPart, NOT_SAVED, Save, changes_line, changes_note, copy_line, edited,
    files_count, files_part, more_words, rail_line, save, touches, trouble,
};
pub use lines::{
    Calm, CalmKind, Line, NOTHING_NEXT, NextUp, READS_MESSAGE, WORKING_NOTE, arrival_line,
    arrival_parts, back_label, calm, hold_line, hold_parts, idle_note, next_up, sent_parts,
    waiting_words,
};
pub use state::{Answered, Arrival, Busy, Cockpit, Effect, Hold, Input, Origin};
pub use talk::{
    EVERY_SESSION, EVERYONE, MAX_OTHER_ROWS, OtherRow, Row, TalkRow, Timeline, UNTIMED, clock,
    fold, only, only_label, only_words, steps_so_far, steps_words, timeline,
};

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
    let standing = standing(card)?;
    // Its asks are what it waits for, so with each of them dealt with it does
    // not wait. An interruption is not an ask and stands whatever else waits.
    if card.unfinished.is_none() && card.state == AgentState::NeedsYou {
        return card
            .asks
            .iter()
            .map(AgentAsk::call_id)
            .any(|ask| skips().all(|skip| skip.call_id.as_deref() != Some(ask)))
            .then_some(standing);
    }
    Some(standing)
}

/// What `card` would wait for with nothing dealt with here. The one rule for the
/// queue and for the words on a session the person just dealt with, so a session
/// is never called one thing while it waits and another straight after.
fn standing(card: &AgentCard) -> Option<Need> {
    // An interrupted session stands as stuck on the board, but what it needs is
    // an answer: carry on or leave it.
    if card.unfinished.is_some() {
        return Some(Need::Request);
    }
    match card.state {
        AgentState::NeedsYou => Some(Need::Request),
        AgentState::Stuck => Some(Need::Stuck),
        AgentState::Finished => Some(Need::Ready),
        AgentState::Working | AgentState::Quiet => None,
    }
}

/// What the pill and the card call a session that does nothing and needs
/// nothing. The Sessions page calls it "Earlier" ([`AgentState::label`]), since
/// there it stands for when the session last worked; here it says how it stands.
pub const IDLE: &str = "Idle";

/// The words of the state pill for `card`, whether or not it still waits: what
/// it needs, else "Working" or "Idle" for a session that needs nothing.
#[must_use]
pub fn pill_words(card: &AgentCard) -> &'static str {
    standing(card).map_or_else(
        || {
            if card.state == AgentState::Working {
                AgentState::Working.label()
            } else {
                IDLE
            }
        },
        Need::pill,
    )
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
