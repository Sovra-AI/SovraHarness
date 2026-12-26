//! Which messages of a chat are there to plan a workflow.
//!
//! On such a turn the helper has the workflow tools and no others
//! ([`super::TurnFacts::only_workflows`]). A person asks for a workflow once,
//! and the helper may ask something back. The answer, such as "the one on my
//! desktop", says nothing about workflows by itself: what it is there for is
//! read from the chat before it.
//!
//! It is read from the chat as it is saved, and nothing is kept beside that.
//! So it also holds when Sovra was closed between the question and the answer.

use super::{ASK_AGAIN, CHANGE_THE_PLAN, PlanCard, PlanStanding};
use crate::skills::{leading_shortcut, research_words};
use crate::workflow_chat::is_workflow_line;
use crate::workspace::before_note;
use crate::{AgUiWidget, ChatMessage, MessageRole};

/// The names of **Automate a task**, the skill that asks for a workflow.
const SHORTCUTS: [&str; 3] = ["workflows", "workflow", "automate"];
/// How much of what the person wrote on the way to a plan is given back.
const MAX_SAID_CHARS: usize = 4_000;

const NO_PLAN: &str = "Note: No plan was made yet. Say more about what the workflow should do, \
                       or start a new chat for something else.";
const NO_CHANGE: &str = "Note: The plan was not changed. Say more about what should be \
                         different, or start a new chat for something else.";

/// What a turn that plans a workflow is to end with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAsk {
    /// A plan.
    New,
    /// Another version of the plan that is on a card.
    Changed,
}

/// What a chat is still to have a plan for: its last turn was there to plan a
/// workflow, and ended with neither a plan nor a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAsk {
    pub ask: PlanAsk,
    /// What the person wrote since they asked, that message included.
    pub said: String,
}

/// What one message of the person is, by itself.
enum Message {
    AsksFor(PlanAsk),
    /// Any other shortcut, and words that call a skill as one does.
    CallsASkill,
    Words,
}

impl Message {
    fn of(text: &str) -> Self {
        if let Some((name, words)) = leading_shortcut(text) {
            let ours = SHORTCUTS.iter().any(|own| own.eq_ignore_ascii_case(name));
            return if ours && !words.is_empty() {
                Self::AsksFor(PlanAsk::New)
            } else {
                Self::CallsASkill
            };
        }
        if research_words(text).is_some() {
            return Self::CallsASkill;
        }
        let change = CHANGE_THE_PLAN.trim_end();
        let begins = text.trim_start().get(..change.len());
        if begins.is_some_and(|begins| begins.eq_ignore_ascii_case(change)) {
            Self::AsksFor(PlanAsk::Changed)
        } else if text.contains(ASK_AGAIN) {
            Self::AsksFor(PlanAsk::New)
        } else {
            Self::Words
        }
    }
}

/// What `message` asks the helper to plan, or `None` for an ordinary message.
/// `open` is what the chat before it is still to have a plan for.
///
/// Words that only sound like a workflow are an ordinary message.
pub fn asks_for_a_plan(message: &str, open: Option<PlanAsk>) -> Option<PlanAsk> {
    match Message::of(message) {
        Message::AsksFor(ask) => Some(ask),
        Message::CallsASkill => None,
        Message::Words => open,
    }
}

/// What `chat` is still to have a plan for. `chat` ends before the message that
/// is about to be answered.
///
/// It is over once there is a plan or a build, once the person called another
/// skill or spoke with somebody else, and, for a change, once they answered the
/// plan it was about.
pub fn still_planning(chat: &[ChatMessage]) -> Option<OpenAsk> {
    let mut said = Vec::new();
    let mut end = chat.len();
    while let Some(at) = chat[..end]
        .iter()
        .rposition(|message| message.role == MessageRole::User)
    {
        if chat[at + 1..end].iter().any(settles_it) {
            return None;
        }
        let message = &chat[at];
        said.push(message.text.as_str());
        match Message::of(&message.text) {
            Message::CallsASkill => return None,
            Message::Words => end = at,
            Message::AsksFor(ask) => {
                let over = match ask {
                    PlanAsk::New => false,
                    PlanAsk::Changed => latest_plan(&chat[..at]).is_some_and(is_answered),
                };
                said.reverse();
                return (!over).then(|| OpenAsk {
                    ask,
                    said: said.join("\n").chars().take(MAX_SAID_CHARS).collect(),
                });
            }
        }
    }
    None
}

/// Whether `line`, written after the person's message, ends the planning. A
/// line of a workflow is nobody's reply to it.
fn settles_it(line: &ChatMessage) -> bool {
    let brought_on = |widget: &AgUiWidget| match widget {
        AgUiWidget::WorkflowPlan(_) => true,
        AgUiWidget::WorkLog(work) => work.planned_or_built_a_workflow(),
        _ => false,
    };
    !is_workflow_line(line) && (line.speaker.is_some() || line.widgets.iter().any(brought_on))
}

fn latest_plan(chat: &[ChatMessage]) -> Option<&PlanCard> {
    chat.iter()
        .rev()
        .flat_map(|message| message.widgets.iter().rev())
        .find_map(|widget| match widget {
            AgUiWidget::WorkflowPlan(card) => Some(card),
            _ => None,
        })
}

fn is_answered(card: &PlanCard) -> bool {
    match card.standing {
        PlanStanding::Approved | PlanStanding::Built { .. } | PlanStanding::Declined => true,
        PlanStanding::Waiting | PlanStanding::Replaced | PlanStanding::Forgotten => false,
    }
}

/// What goes after `reply`, the whole reply of a turn that made neither the
/// plan it was asked for nor a build. `None` when it asks the person something:
/// then the next step is theirs, and they can see which.
pub fn note_without_a_plan(ask: PlanAsk, reply: &str) -> Option<String> {
    if reply.contains(['?', '？', '؟']) {
        return None;
    }
    let note = match ask {
        PlanAsk::New => NO_PLAN,
        PlanAsk::Changed => NO_CHANGE,
    };
    Some(format!("{}{note}", before_note(reply)))
}

#[cfg(test)]
#[path = "talk_tests.rs"]
mod tests;
