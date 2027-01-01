//! The lines between the card and the conversation, and the screen with no
//! session in front.
//!
//! A held decision, the last thing done and a request that arrived while another
//! session is in front are each one line. With nothing in front the screen says
//! that nothing needs the person, or lists every session.

use super::bands::who;
use super::{Cockpit, Item, Waiting, position};
use crate::Timestamp;
use crate::code::board::{AgentCard, AgentState};

fn find<'c>(cards: &[&'c AgentCard], item: &Item) -> Option<&'c AgentCard> {
    let Item::Session(id) = item;
    cards.iter().copied().find(|card| card.id == *id)
}

/// The held decision in one line: "Allow once for #1 Claude · sends in 4 s. Now
/// showing #2 Codex." The last part says where the screen went, so the person
/// knows the session they see is not the one they answered. It is said from
/// what waits now, not from what was true when the answer was pressed: the
/// person may have gone to another session or to all of them since.
#[must_use]
pub fn hold_line(cockpit: &Cockpit, cards: &[&AgentCard], now: Timestamp) -> Option<String> {
    let hold = cockpit.hold.as_ref()?;
    let seconds = cockpit.seconds_left(now)?;
    let mut line = format!("{} · sends in {seconds} s.", hold.label);
    let queue = cockpit.queue(cards);
    let next = match &cockpit.front {
        // A decision that stays moved nothing.
        _ if hold.stay => None,
        Some(front) if *front == hold.back => {
            // In front with its answer held. Only a session that still waits
            // asked something else too: one the person came back to look at,
            // or one that was told to carry on, has nothing more to answer.
            find(cards, front)
                .filter(|_| queue.iter().any(|waiting| waiting.item == *front))
                .map(|card| format!("{} has another request.", who(card, None)))
        }
        Some(front) => find(cards, front).map(|card| format!("Now showing {}.", who(card, None))),
        None if queue.is_empty() => Some("Nothing else needs you.".to_owned()),
        // All sessions, with some of them waiting: the screen under this line
        // says how many.
        None => Some("Showing all sessions.".to_owned()),
    };
    if let Some(next) = next {
        line.push(' ');
        line.push_str(&next);
    }
    Some(line)
}

/// "Back to #1": the way back to the session of the last thing done, while it
/// is not the one in front and still exists.
#[must_use]
pub fn back_label(cockpit: &Cockpit, cards: &[&AgentCard]) -> Option<String> {
    let (_, item) = cockpit.sent.as_ref()?;
    if cockpit.front.as_ref() == Some(item) {
        return None;
    }
    let card = find(cards, item)?;
    Some(match card.number {
        Some(number) => format!("Back to #{number}"),
        None => format!("Back to {}", card.helper()),
    })
}

/// The request that arrived, in one line: "#3 Grok finished. Nothing here
/// moves. It is 2 of 3 in line."
#[must_use]
pub fn arrival_line(cockpit: &Cockpit, cards: &[&AgentCard]) -> Option<String> {
    let arrival = cockpit.arrival.as_ref()?;
    let mut line = format!("{} Nothing here moves.", arrival.words);
    if let (Some(at), total) = position(&cockpit.queue(cards), Some(&arrival.item)) {
        line = format!("{line} It is {} of {total} in line.", at + 1);
    }
    Some(line)
}

/// Which screen stands in place of a session in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalmKind {
    /// The project has no session.
    NoSessions,
    /// Nothing waits for the person.
    AllClear,
    /// Something waits; the person chose to see every session.
    AllSessions,
}

/// The screen with no session in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calm {
    pub kind: CalmKind,
    pub heading: &'static str,
    /// Under the heading: how many work, or how many wait.
    pub line: String,
}

/// What the screen says with no session in front. `queue` is what waits
/// ([`Cockpit::queue`]).
#[must_use]
pub fn calm(cards: &[&AgentCard], queue: &[Waiting]) -> Calm {
    if cards.is_empty() {
        return Calm {
            kind: CalmKind::NoSessions,
            heading: "No sessions yet",
            // Until the Cockpit has a message box of its own (then: "Say what
            // you want done below."), the way to start is the button.
            line: "Press New session to start one.".to_owned(),
        };
    }
    if !queue.is_empty() {
        return Calm {
            kind: CalmKind::AllSessions,
            heading: "All sessions",
            line: format!("{} waiting on you.", queue.len()),
        };
    }
    let working = cards
        .iter()
        .filter(|card| card.state == AgentState::Working)
        .count();
    let idle = cards.len() - working;
    Calm {
        kind: CalmKind::AllClear,
        heading: "Nothing needs you",
        line: format!(
            "{working} working, {idle} idle. This screen changes the moment one of them asks."
        ),
    }
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
