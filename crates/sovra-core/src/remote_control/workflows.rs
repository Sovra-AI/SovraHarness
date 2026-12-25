//! What a paired phone may do with workflows: try, run and stop them, turn
//! them on and off, answer their questions, and approve or put aside a plan
//! for a new one. `docs/remote-control.md`, *Workflows by message*, is the
//! contract both phone apps are built from.
//!
//! - **A phone never edits.** There is no act that makes a workflow, changes a
//!   step, accepts a suggestion or deletes anything.
//! - **An act carries what the person was looking at**: the workflow's hash,
//!   the question's, the stop, the plan. Whoever carries it out refuses it
//!   when that is no longer what is there. Stopping and turning off carry no
//!   hash, because they must work whatever changed.
//! - **An act is one press.** The phone makes its name ([`Press`]) and the
//!   computer does what one name asked for once.
//!
//! Pure. The runtime asks the desk and the runs, and answers.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use super::WireError;
use crate::group::ContentHash;
use crate::workflow_builder::{
    AssumptionAnswer, MAX_ASSUMPTIONS, MAX_LEFT_ASSUMPTION_CHARS, PlanCommand, PlanId,
};
use crate::workflow_runs::{QuestionKind, QuestionRow};
use crate::workflows::{
    Answer, Choice, DefinitionHash, FieldKind, Number, RunId, Value, WorkflowId,
};

/// The name of this set of requests in `ready`'s `features`. A phone that does
/// not find it there tells the person to update Sovra on the computer.
pub const WORKFLOWS_FEATURE: &str = "workflows";
/// The longest name of anything a phone sends back.
pub const MAX_NAME_BYTES: usize = 256;
/// The longest text a person may type into one box of a question's form.
pub const MAX_FORM_TEXT_CHARS: usize = 4_000;
/// How many hexadecimal digits name one press.
pub const PRESS_DIGITS: usize = 32;

/// The name of one press on the phone: 16 random bytes, made when the person
/// presses and sent unchanged however often the request has to be sent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Press(String);

impl Press {
    /// `None` unless `name` is exactly [`PRESS_DIGITS`] lowercase digits.
    pub fn new(name: &str) -> Option<Self> {
        let sound = name.len() == PRESS_DIGITS
            && name
                .bytes()
                .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'));
        sound.then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Press {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::new(&name)
            .ok_or_else(|| serde::de::Error::custom("a press is 32 lowercase hexadecimal digits"))
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde hands a field to `skip_serializing_if` by reference"
)]
fn is_false(flag: &bool) -> bool {
    !*flag
}

/// One thing a person does with workflows on their phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkflowOperation {
    /// **Try it**: nothing is changed or sent.
    Try {
        id: WorkflowId,
        /// The workflow as it was on the phone's screen.
        seen: DefinitionHash,
    },
    /// **Run**: the version in use, which has to be the one on screen.
    Run {
        id: WorkflowId,
        seen: DefinitionHash,
        /// The person agreed to run now a workflow that starts by itself.
        #[serde(default, skip_serializing_if = "is_false")]
        confirmed: bool,
    },
    StopRun {
        run: RunId,
    },
    TurnOn {
        id: WorkflowId,
        seen: DefinitionHash,
        /// The person agreed to what `turn_on.ask` says.
        #[serde(default, skip_serializing_if = "is_false")]
        confirmed: bool,
    },
    TurnOff {
        id: WorkflowId,
    },
    StopEverything {},
    LetRunAgain {
        /// The stop that was on screen, so an older screen never undoes a
        /// newer stop.
        stop: String,
    },
    Answer {
        question: String,
        /// The hash of the question as the phone was sent it, whole.
        content: ContentHash,
        answer: PhoneAnswer,
    },
    /// Only in a try: treats the question as unanswered now.
    MoveOn {
        question: String,
        content: ContentHash,
    },
    /// **Build it** on a plan. It needs the window, which holds the
    /// conversation the helper builds in.
    ApprovePlan {
        chat: String,
        plan: PlanId,
        /// One for each assumption, in the plan's order.
        assumptions: Vec<PhoneAssumption>,
    },
    /// **Not now** on a plan.
    DeclinePlan {
        chat: String,
        plan: PlanId,
    },
}

impl WorkflowOperation {
    /// Whether every name and text in it is of the kind and size the contract
    /// gives. It says nothing about whether any of it exists.
    pub fn validate(&self) -> Result<(), WireError> {
        let sound = match self {
            Self::Try { id, .. }
            | Self::Run { id, .. }
            | Self::TurnOn { id, .. }
            | Self::TurnOff { id } => is_name(id.as_str()),
            Self::StopRun { run } => is_name(run.as_str()),
            Self::StopEverything {} => true,
            Self::LetRunAgain { stop } => is_name(stop),
            Self::Answer {
                question, answer, ..
            } => is_name(question) && answer.is_sound(),
            Self::MoveOn { question, .. } => is_name(question),
            Self::ApprovePlan {
                chat,
                plan,
                assumptions,
            } => {
                is_name(chat)
                    && is_name(plan.as_str())
                    && assumptions.len() <= MAX_ASSUMPTIONS
                    && assumptions.iter().all(PhoneAssumption::is_sound)
            }
            Self::DeclinePlan { chat, plan } => is_name(chat) && is_name(plan.as_str()),
        };
        if sound { Ok(()) } else { Err(WireError) }
    }

    /// Whether it can only be done while Sovra's window is open.
    pub const fn needs_the_window(&self) -> bool {
        match self {
            Self::ApprovePlan { .. } => true,
            Self::Try { .. }
            | Self::Run { .. }
            | Self::StopRun { .. }
            | Self::TurnOn { .. }
            | Self::TurnOff { .. }
            | Self::StopEverything {}
            | Self::LetRunAgain { .. }
            | Self::Answer { .. }
            | Self::MoveOn { .. }
            | Self::DeclinePlan { .. } => false,
        }
    }

    /// The person's answer to a plan, when this is one.
    pub fn plan_command(&self) -> Option<PlanCommand> {
        match self {
            Self::ApprovePlan {
                chat,
                plan,
                assumptions,
            } => Some(PlanCommand::Build {
                session_id: chat.clone(),
                plan: plan.clone(),
                assumptions: assumptions.iter().map(PhoneAssumption::answer).collect(),
            }),
            Self::DeclinePlan { chat, plan } => Some(PlanCommand::NotNow {
                session_id: chat.clone(),
                plan: plan.clone(),
            }),
            Self::Try { .. }
            | Self::Run { .. }
            | Self::StopRun { .. }
            | Self::TurnOn { .. }
            | Self::TurnOff { .. }
            | Self::StopEverything {}
            | Self::LetRunAgain { .. }
            | Self::Answer { .. }
            | Self::MoveOn { .. } => None,
        }
    }
}

/// Whether `text` can be the name of something Sovra handed out.
pub(super) fn is_name(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_NAME_BYTES && !text.chars().any(char::is_control)
}

/// What the person left of one assumption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "as", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneAssumption {
    ItWas {},
    Changed { to: String },
    TakenOut {},
}

impl PhoneAssumption {
    fn is_sound(&self) -> bool {
        match self {
            Self::ItWas {} | Self::TakenOut {} => true,
            Self::Changed { to } => {
                !to.trim().is_empty()
                    && to.chars().count() <= MAX_LEFT_ASSUMPTION_CHARS
                    && !to.chars().any(char::is_control)
            }
        }
    }

    fn answer(&self) -> AssumptionAnswer {
        match self {
            Self::ItWas {} => AssumptionAnswer::AsItWas,
            Self::Changed { to } => AssumptionAnswer::Changed {
                to: to.trim().to_owned(),
            },
            Self::TakenOut {} => AssumptionAnswer::TakenOut,
        }
    }
}

/// An answer as a phone sends it. Options and boxes are named by their number
/// in the question, from 1, and never by their words: the question's hash
/// already says which question that is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneAnswer {
    Yes {},
    No {},
    Choice { option: usize },
    Form { values: Vec<FilledIn> },
    Decision { choice: Choice },
}

/// What was filled into one box: exactly one of the three.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilledIn {
    pub field: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// As text, `12.50`, so that no phone rounds it on the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yes: Option<bool>,
}

/// Why an answer cannot be given to the question it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfit {
    /// It is not an answer to this kind of question at all: the phone made a
    /// mistake, and no person can put it right.
    NotThisKind,
    /// What the person typed cannot be used, and why, in plain words.
    Typed(String),
}

impl PhoneAnswer {
    fn is_sound(&self) -> bool {
        match self {
            Self::Yes {} | Self::No {} | Self::Choice { .. } | Self::Decision { .. } => true,
            Self::Form { values } => values.iter().all(|one| {
                let given = [one.text.is_some(), one.number.is_some(), one.yes.is_some()];
                given.into_iter().filter(|given| *given).count() == 1
                    && one
                        .text
                        .as_ref()
                        .is_none_or(|text| text.chars().count() <= MAX_FORM_TEXT_CHARS)
                    && one
                        .number
                        .as_ref()
                        .is_none_or(|number| number.len() <= MAX_NAME_BYTES)
            }),
        }
    }

    /// This answer as the run takes it, given to `question`.
    pub fn given_to(&self, question: &QuestionRow) -> Result<Answer, Unfit> {
        match (self, &question.kind) {
            (Self::Yes {}, QuestionKind::YesOrNo) => Ok(Answer::Yes),
            (
                Self::No {},
                QuestionKind::YesOrNo | QuestionKind::Choice { .. } | QuestionKind::Form { .. },
            ) => Ok(Answer::No),
            (Self::Choice { option }, QuestionKind::Choice { options }) => option
                .checked_sub(1)
                .and_then(|at| options.get(at))
                .map(|option| Answer::Choice {
                    option: option.clone(),
                })
                .ok_or(Unfit::NotThisKind),
            (Self::Decision { choice }, QuestionKind::Decision { choices }) => choices
                .iter()
                .any(|offered| offered.choice == *choice)
                .then_some(Answer::Decision { choice: *choice })
                .ok_or(Unfit::NotThisKind),
            (Self::Form { values }, QuestionKind::Form { fields }) => {
                let mut given = BTreeMap::new();
                for (at, field) in fields.iter().enumerate() {
                    let mut filled = values.iter().filter(|value| value.field == at + 1);
                    let (Some(value), None) = (filled.next(), filled.next()) else {
                        return Err(Unfit::NotThisKind);
                    };
                    given.insert(field.name.clone(), value.of_kind(field.kind, at + 1)?);
                }
                if values.len() == fields.len() {
                    Ok(Answer::Form { values: given })
                } else {
                    Err(Unfit::NotThisKind)
                }
            }
            (
                Self::Yes {}
                | Self::No {}
                | Self::Choice { .. }
                | Self::Form { .. }
                | Self::Decision { .. },
                QuestionKind::YesOrNo
                | QuestionKind::Choice { .. }
                | QuestionKind::Form { .. }
                | QuestionKind::Decision { .. },
            ) => Err(Unfit::NotThisKind),
        }
    }
}

impl FilledIn {
    /// Boxes are told apart by their number and not by their words, which are
    /// the workflow's own.
    fn of_kind(&self, kind: FieldKind, number: usize) -> Result<Value, Unfit> {
        match (kind, &self.text, &self.number, self.yes) {
            (FieldKind::Text, Some(text), None, None) => Ok(Value::Text(text.clone())),
            (FieldKind::Number, None, Some(typed), None) => {
                Number::parse(typed).map(Value::Number).ok_or_else(|| {
                    Unfit::Typed(format!(
                        "What is in box {number} is not a number. Type it with digits, such as \
                         12.50."
                    ))
                })
            }
            (FieldKind::YesNo, None, None, Some(yes)) => Ok(Value::YesNo(yes)),
            (FieldKind::Text | FieldKind::Number | FieldKind::YesNo, _, _, _) => {
                Err(Unfit::NotThisKind)
            }
        }
    }
}

#[cfg(test)]
#[path = "workflows_tests.rs"]
mod tests;
