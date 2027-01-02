//! The decision card: the one thing the session in front needs decided.
//!
//! A card carries only what has to be decided here: which request is shown, how
//! many wait behind it, and which state a session without a request is in. The
//! exact request and its change are drawn by the page from the [`AgentAsk`]
//! itself, so nothing is said twice in two wordings.

use super::Skip;
use super::bands::{GoalLine, asked_verb};
use super::state::Hold;
use crate::code::board::{AgentAsk, AgentCard, AgentState};
use crate::code::question::QuestionPrompt;
use crate::code::{CodeAnswer, CodeCommand};

/// The most options a question may have and still be answered by one key: the
/// digits 1 to 9.
const MAX_SIMPLE_OPTIONS: usize = 9;
/// How long a proposed save message may be: git's own advice for a first line.
const MAX_SAVE_MESSAGE_CHARS: usize = 72;

/// What the decision card shows for a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Card {
    /// A step waits to be allowed.
    Approve {
        call_id: String,
        headline: String,
        why: Option<String>,
        /// Requests of this session that wait behind this one.
        more_after: usize,
    },
    /// It asks a question.
    Ask {
        call_id: String,
        questions: Vec<QuestionPrompt>,
        /// One question with one answer out of a few: it is answered by a button.
        simple: bool,
        more_after: usize,
    },
    /// Sovra stopped while it worked: carry on or leave it.
    Interrupted { line: String },
    /// Its last request did not work: give a hint or leave it for now.
    Stuck { line: String },
    /// It finished: read, save, bring in.
    Ready {
        said: String,
        /// How many files it changed, as far as Sovra knows.
        files: usize,
        copy: CopyState,
    },
    /// It works and needs nothing.
    Working { doing: String },
    /// It does nothing and needs nothing.
    Idle { doing: String },
    /// The answer given here waits in the hold.
    Sending { label: String },
    /// What it needed was dealt with here and sent; the session has not shown
    /// yet that it carries on. Nothing is offered again meanwhile.
    Sent,
}

/// What the card of a step that waits says first: its label, and the request
/// beside it where that is short enough to be one chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wants {
    /// "Wants to run", "Wants to read", "Wants to change".
    pub label: String,
    /// The request on one line, without the verb the label already says:
    /// "touch notes.txt" after "Wants to run". `None` for a request that needs
    /// room of its own, which is then shown whole, exactly as it was asked.
    pub chip: Option<String>,
}

/// Said before a step that would change files, which the card shows as the
/// change itself.
pub const WANTS_TO_CHANGE: &str = "Wants to change";
/// Said of a question, which is asked and not run.
pub const ASKS: &str = "Asks";
/// Said before any other step whose verb Sovra does not know.
pub const WANTS_TO_RUN: &str = "Wants to run";

/// How the card leads into `ask`. A request of one line and at most
/// `chip_chars` characters is a chip beside the label. Where it starts with a
/// verb Sovra wrote ("Run touch notes.txt") the label takes the verb and the
/// chip the rest, so the card never reads "Wants to run Run …"; the seat says
/// the same step as "Asks to run touch notes.txt" ([`super::bands::doing`]).
/// A request in any other wording is kept whole after "Wants to run".
#[must_use]
pub fn wants(ask: &AgentAsk, chip_chars: usize) -> Wants {
    let changes = match ask {
        AgentAsk::Step { changes, .. } => !changes.is_empty(),
        // A question is answered on a card of its own and is nothing to run:
        // its first word is never read as a verb.
        AgentAsk::Question { .. } => {
            return Wants {
                label: ASKS.to_owned(),
                chip: None,
            };
        }
    };
    if changes {
        return Wants {
            label: WANTS_TO_CHANGE.to_owned(),
            chip: None,
        };
    }
    let whole = ask
        .brief()
        .map(|whole| whole.trim().to_owned())
        .filter(|whole| !whole.contains('\n') && whole.chars().count() <= chip_chars);
    let Some(whole) = whole else {
        return Wants {
            label: WANTS_TO_RUN.to_owned(),
            chip: None,
        };
    };
    match asked_verb(&whole) {
        Some((verb, rest)) => Wants {
            label: format!("Wants to {verb}"),
            chip: Some(rest.to_owned()),
        },
        None => Wants {
            label: WANTS_TO_RUN.to_owned(),
            chip: Some(whole),
        },
    }
}

/// Where a finished session's work is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyState {
    /// It works in the project folder itself: there is nothing to bring in.
    ProjectFolder,
    /// Its own copy may hold work the project does not have.
    ToBringIn,
    /// Its own copy's work is in the project.
    BroughtIn,
}

/// The card for `card`. `questions` is the question card the session waits on
/// (`CodeState::questions`), `hold` the decision that waits to be sent, and
/// `dealt_with` what was sent from here and the board does not show yet
/// ([`super::Cockpit::dealt_with`]).
#[must_use]
pub fn card(
    card: &AgentCard,
    questions: Option<&(String, Vec<QuestionPrompt>)>,
    hold: Option<&Hold>,
    dealt_with: &[Skip],
) -> Card {
    // A hold that stays (Save changes) answers nothing, so the card stays as it is.
    let held = hold.filter(|hold| hold.session_id == card.id && !hold.stay);
    let sent = |call_id: Option<&str>| {
        dealt_with
            .iter()
            .any(|skip| skip.session_id == card.id && skip.call_id.as_deref() == call_id)
    };
    let waits = |ask: &&AgentAsk| {
        held.is_none_or(|hold| hold.call_id.as_deref() != Some(ask.call_id()))
            && !sent(Some(ask.call_id()))
    };
    if let Some(hold) = held
        // An answer to the whole session (Carry on), or to its only request.
        && (hold.call_id.is_none() || !card.asks.iter().any(|ask| waits(&ask)))
    {
        return Card::Sending {
            label: hold.label.clone(),
        };
    }
    let needs = card.unfinished.is_some()
        || match card.state {
            AgentState::NeedsYou | AgentState::Stuck | AgentState::Finished => true,
            AgentState::Working | AgentState::Quiet => false,
        };
    // The whole session was dealt with (Carry on, Leave it, a hint): it is out
    // of what waits, so its card offers none of that again.
    if needs && sent(None) {
        return Card::Sent;
    }
    if card.unfinished.is_some() {
        return Card::Interrupted {
            line: card.doing.clone(),
        };
    }
    let mut waiting = card.asks.iter().filter(waits);
    if let Some(ask) = waiting.next() {
        let more_after = waiting.count();
        return match ask {
            AgentAsk::Step { call_id, .. } => Card::Approve {
                call_id: call_id.clone(),
                headline: ask.headline(),
                why: ask.why().map(str::to_owned),
                more_after,
            },
            AgentAsk::Question {
                call_id,
                questions: asked,
            } => {
                // The question card the runtime waits on is the one that is
                // answered; the board's copy is the same questions, kept for lists.
                let questions = questions
                    .filter(|(waiting, prompts)| waiting == call_id && !prompts.is_empty())
                    .map_or(asked, |(_, prompts)| prompts)
                    .clone();
                Card::Ask {
                    call_id: call_id.clone(),
                    simple: simple(&questions),
                    questions,
                    more_after,
                }
            }
        };
    }
    // Every request it has was answered here: the answers are on their way.
    if card.asks.iter().any(|ask| sent(Some(ask.call_id()))) {
        return Card::Sent;
    }
    match card.state {
        AgentState::Stuck => Card::Stuck {
            line: card.doing.clone(),
        },
        AgentState::Finished => Card::Ready {
            said: card.said_last().trim().to_owned(),
            files: card.files.len(),
            copy: copy_state(card),
        },
        // Needing the person with no request the board knows of: there is
        // nothing to decide here.
        AgentState::Working | AgentState::NeedsYou => Card::Working {
            doing: card.doing.clone(),
        },
        AgentState::Quiet => Card::Idle {
            doing: card.doing.clone(),
        },
    }
}

fn simple(questions: &[QuestionPrompt]) -> bool {
    matches!(questions, [only] if !only.multiple && only.options.len() <= MAX_SIMPLE_OPTIONS)
}

/// The same facts the Sessions list reads for **Bring into project**.
fn copy_state(card: &AgentCard) -> CopyState {
    match (card.own_copy, card.to_bring_in) {
        (false, _) => CopyState::ProjectFolder,
        (true, true) => CopyState::ToBringIn,
        (true, false) => CopyState::BroughtIn,
    }
}

/// What **Tell it what to do instead** sends for the request `call_id`. Sovra's
/// own helper takes the words with the refusal. Another program is only told no,
/// and keeps nothing of the words, so they follow as a message of their own.
#[must_use]
pub fn instead_commands(card: &AgentCard, call_id: &str, words: &str) -> Vec<CodeCommand> {
    let answer = |answer| CodeCommand::Answer {
        session_id: card.id.clone(),
        call_id: call_id.to_owned(),
        answer,
    };
    match card.engine {
        None => vec![answer(CodeAnswer::Instead(words.to_owned()))],
        Some(_) => vec![
            answer(CodeAnswer::Decline),
            CodeCommand::Send {
                session_id: card.id.clone(),
                prompt: words.to_owned(),
            },
        ],
    }
}

/// The message **Save changes** proposes: what the session is for, on one line
/// and short enough for a list of saves. The person can change it before saving.
#[must_use]
pub fn save_message(goal: &GoalLine, number: Option<u32>) -> String {
    let words: Vec<&str> = goal
        .text()
        .map(|text| text.trim_end_matches('…').split_whitespace().collect())
        .unwrap_or_default();
    if words.is_empty() {
        return number.map_or_else(
            || "Changes from this session".to_owned(),
            |number| format!("Changes from session #{number}"),
        );
    }
    let mut message = String::new();
    let mut length = 0;
    for word in words {
        let word_length = word.chars().count();
        let gap = usize::from(!message.is_empty());
        if length + gap + word_length > MAX_SAVE_MESSAGE_CHARS {
            if message.is_empty() {
                // One word longer than the line: there is no word to cut at.
                message.extend(word.chars().take(MAX_SAVE_MESSAGE_CHARS));
            }
            break;
        }
        if gap == 1 {
            message.push(' ');
        }
        message.push_str(word);
        length += gap + word_length;
    }
    message
}

#[cfg(test)]
#[path = "card_tests.rs"]
mod tests;
