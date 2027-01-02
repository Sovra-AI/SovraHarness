//! The lines between the card and the conversation, and the screen with no
//! session in front.
//!
//! A held decision, the last thing done and a request that arrived while another
//! session is in front are each one line. With nothing in front the screen says
//! that nothing needs the person, or lists every session.

use super::bands::{PROJECT_FOLDER, doing, known, waited, waited_minutes, who};
use super::{Cockpit, Item, Waiting, position};
use crate::Timestamp;
use crate::code::board::{AgentCard, AgentState};
use crate::code::inbox::{Delivery, QueuedMessage};

/// The one sentence on when a session at work reads a message: when its current
/// step ends, before the next, which is when a message sent to it goes in
/// (`inbox::Delivery::Steer`). The Sessions page says it in the same words.
pub const READS_MESSAGE: &str = "If you send it a message, it reads it when its current step ends.";
/// The note on the card of a session at work: [`READS_MESSAGE`] after the
/// reason nothing is asked of the person.
pub const WORKING_NOTE: &str =
    "It does not need you. If you send it a message, it reads it when its current step ends.";
/// The note on the card of a session with nothing to do: "Write below to give
/// Claude something to do in checkout-validation." `helper` is the program by
/// name and `place` the folder it works in ([`super::Place::name`]).
#[must_use]
pub fn idle_note(helper: &str, place: &str) -> String {
    let place = if place == PROJECT_FOLDER {
        "the project folder"
    } else {
        place
    };
    format!("Write below to give {helper} something to do in {place}.")
}

/// Said in place of the next session when no other waits and the one in front
/// does.
pub const NOTHING_NEXT: &str = "After this, nothing else needs you.";

/// A line in two weights: what was done, said strongly, and the rest of the
/// sentence after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// "Allow once for #1 Claude", "Sent: Allow once for #1 Claude.", "#3 Grok
    /// finished.".
    pub lead: String,
    /// "· sends in 4 s. Now showing #2 Codex.", or nothing.
    pub rest: String,
}

impl Line {
    /// The whole line as one sentence, for a label read aloud.
    #[must_use]
    pub fn joined(&self) -> String {
        if self.rest.is_empty() {
            self.lead.clone()
        } else {
            format!("{} {}", self.lead, self.rest)
        }
    }
}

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
    hold_parts(cockpit, cards, now).map(|line| line.joined())
}

/// [`hold_line`] in its two weights: the decision, then when it is sent and
/// where the screen went.
#[must_use]
pub fn hold_parts(cockpit: &Cockpit, cards: &[&AgentCard], now: Timestamp) -> Option<Line> {
    let hold = cockpit.hold.as_ref()?;
    let seconds = cockpit.seconds_left(now)?;
    let mut line = format!("· sends in {seconds} s.");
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
    Some(Line {
        lead: hold.label.clone(),
        rest: line,
    })
}

/// The last thing done ([`Cockpit::sent_words`]) as a line: all of it is what
/// was done, so all of it is said strongly.
#[must_use]
pub fn sent_parts(cockpit: &Cockpit) -> Option<Line> {
    Some(Line {
        lead: cockpit.sent_words()?,
        rest: String::new(),
    })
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
    arrival_parts(cockpit, cards).map(|line| line.joined())
}

/// [`arrival_line`] in its two weights: what arrived, then that nothing moves
/// and where it stands in line.
#[must_use]
pub fn arrival_parts(cockpit: &Cockpit, cards: &[&AgentCard]) -> Option<Line> {
    let arrival = cockpit.arrival.as_ref()?;
    let mut rest = "Nothing here moves.".to_owned();
    if let (Some(at), total) = position(&cockpit.queue(cards), Some(&arrival.item)) {
        rest = format!("{rest} It is {} of {total} in line.", at + 1);
    }
    Some(Line {
        lead: arrival.words.clone(),
        rest,
    })
}

/// What stands after "Next:" above the message box while a session is in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextUp {
    /// The next session that waits: "#2 Codex", then "Asks to run npm test ·
    /// waiting 1 min". Pressing it shows that session.
    Session {
        item: Item,
        /// `#2 Codex`: its number and the program.
        name: String,
        /// What it runs on, when that is known: after the name, as the heading
        /// of the session in front has it.
        model: Option<String>,
        /// Its line, as its seat says it ([`doing`]).
        doing: String,
        /// Whole minutes it has been kept waiting, when that was measured and
        /// is more than none.
        minutes: Option<u32>,
    },
    /// No other session waits: [`NOTHING_NEXT`].
    Nothing,
}

impl NextUp {
    /// Who is next, whole: "#2 Codex · GPT-5", or "#2 Codex" when what it
    /// runs on is not known. `None` when nobody is.
    #[must_use]
    pub fn who(&self) -> Option<String> {
        match self {
            Self::Session { name, model, .. } => Some(match model {
                Some(model) => format!("{name} · {model}"),
                None => name.clone(),
            }),
            Self::Nothing => None,
        }
    }

    /// The words after the name: "Asks to run npm test · waiting 1 min".
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::Session { doing, minutes, .. } => match minutes {
                Some(minutes) => format!("{doing} · waiting {}", waited(*minutes)),
                None => doing.clone(),
            },
            Self::Nothing => NOTHING_NEXT.to_owned(),
        }
    }
}

/// Who is next once the session in front is dealt with: the first that waits
/// and is not the one in front, in the same order **Next** goes. With no other
/// waiting it is [`NextUp::Nothing`] ("After this, nothing else needs you.")
/// only while the one in front itself waits: "after this" is untrue of a
/// session that asks nothing. `None` then, and with no session in front,
/// where the screen already lists every session. `model`
/// names what a session runs on when that is known, as for the seats.
#[must_use]
pub fn next_up(
    cockpit: &Cockpit,
    cards: &[&AgentCard],
    model: &dyn Fn(&AgentCard) -> Option<String>,
    now: Timestamp,
) -> Option<NextUp> {
    let front = cockpit.front.as_ref()?;
    let queue = cockpit.queue(cards);
    let next = queue
        .iter()
        .filter(|waiting| waiting.item != *front)
        .find_map(|waiting| Some((waiting, find(cards, &waiting.item)?)));
    match next {
        Some((waiting, card)) => Some(NextUp::Session {
            item: waiting.item.clone(),
            name: who(card, None),
            model: known(model(card)),
            doing: doing(card, Some(waiting.need)),
            minutes: waited_minutes(card, waiting.need, now),
        }),
        // "After this" is only true of a session that itself waits. In front
        // of one that does not, with nobody else waiting, nothing is next and
        // nothing is said.
        None => queue
            .iter()
            .any(|waiting| waiting.item == *front)
            .then_some(NextUp::Nothing),
    }
}

/// The messages that wait for a session, in one line: "1 message waiting:
/// Claude reads it when its current step ends". When they go in depends on how each was
/// sent, so the line promises only what holds for all of them: when its
/// current step ends, when it finishes, or, for messages kept from a turn that stopped,
/// nothing, since those are never sent by themselves. `None` with none.
#[must_use]
pub fn waiting_words(messages: &[QueuedMessage], helper: &str) -> Option<String> {
    let count = messages.len();
    let (noun, them) = match count {
        0 => return None,
        1 => ("message", "it"),
        _ => ("messages", "them"),
    };
    let all = |delivery| messages.iter().all(|message| message.delivery == delivery);
    Some(if all(Delivery::Steer) {
        format!("{count} {noun} waiting: {helper} reads {them} when its current step ends")
    } else if all(Delivery::Queue) {
        format!("{count} {noun} waiting: {helper} reads {them} when it finishes")
    } else {
        format!("{count} {noun} waiting for {helper}")
    })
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
            // The box under this line starts one from a sentence.
            line: "Say what you want done below.".to_owned(),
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
