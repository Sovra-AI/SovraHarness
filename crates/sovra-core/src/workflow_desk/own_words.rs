//! Which words in a workflow the person wrote with their own hand.
//!
//! What leaves Sovra is asked about when it is not what the person agreed to
//! ([`WorkflowView::new_to_agree`]). Words they typed into the card themselves are
//! theirs already, so those need no question. That holds only where nobody else can
//! have written any of them:
//!
//! - only [`DeskCommand::ApplyEdits`] of the person's counts, and of its edits only one
//!   that gives a step an input or takes it away, or that writes a question anew. An
//!   undo, a version brought back and a suggestion that is kept type nothing;
//! - what the words took the place of was nothing, was agreed to, or was typed by
//!   them too. Whoever changes one word in a text the helper wrote has not written
//!   that text;
//! - it holds for that very value in that very input. Any other one is asked about,
//!   and a place always is. A question has two values: the words it asks, and what it
//!   takes for an answer, which is all of its choices or boxes together.
//!
//! It is kept in the [`DeskRecord`] until the workflow is put to use, which is a yes
//! to all of it.

use std::collections::BTreeMap;

use super::DeskRecord;
#[cfg(doc)]
use super::{DeskCommand, WorkflowView};
use crate::group::ContentHash;
use crate::workflows::{
    AskKind, Definition, Edit, ITS_ANSWERS, ITS_WORDS, Input, Step, StepId, Template, Value,
};

/// By step and by input or part of a question: what the person put there.
pub(super) type WordsTyped = BTreeMap<StepId, BTreeMap<String, ContentHash>>;

impl DeskRecord {
    /// Notes what the person's own `edits` put into the steps they agreed to in
    /// `agreed`, where `before` became `after`. Returns whether that is news, which
    /// is when the record has to be saved again.
    pub fn note_words_typed(
        &mut self,
        edits: &[Edit],
        (before, after): (&Definition, &Definition),
        agreed: Option<&Definition>,
    ) -> bool {
        // Without that every step is asked about, whoever wrote it.
        let Some(agreed) = agreed else {
            return false;
        };
        let was = self.words_typed.clone();
        for edit in edits {
            let (step, names) = match edit {
                Edit::SetInput { step, input, .. } | Edit::ClearInput { step, input } => {
                    (step, vec![input.as_str()])
                }
                Edit::ReplaceStep {
                    step,
                    with: Step::AskMeFirst(_),
                } => (step, vec![ITS_WORDS, ITS_ANSWERS]),
                Edit::AddStep { .. }
                | Edit::RemoveStep { .. }
                | Edit::MoveStep { .. }
                | Edit::ReplaceStep { .. }
                | Edit::SetWhen { .. }
                | Edit::SetLimits { .. }
                | Edit::Rename { .. }
                | Edit::PlaceBox { .. }
                | Edit::ClearPlace { .. }
                | Edit::Tidy
                | Edit::SetLabel { .. }
                | Edit::ClearLabel { .. }
                | Edit::SetNote { .. }
                | Edit::ClearNote { .. }
                | Edit::SetEditor { .. } => continue,
            };
            let (Some(now), Some(yes)) = (after.find(step), agreed.find(step)) else {
                continue;
            };
            if !are_alike(yes, now) {
                continue;
            }
            for name in names {
                let new = held(now, name);
                let old = before
                    .find(step)
                    .map_or(Held::Nothing, |old| held(old, name));
                if old == new {
                    continue;
                }
                let theirs = old.says_nothing()
                    || old == held(yes, name)
                    || self.typed(step, name) == Some(old.hash())
                    || new.says_nothing();
                let typed = self.words_typed.entry(step.clone()).or_default();
                if theirs {
                    typed.insert(name.to_owned(), new.hash());
                } else {
                    typed.remove(name);
                }
            }
        }
        self.words_typed
            .retain(|step, typed| !typed.is_empty() && after.find(step).is_some());
        self.words_typed != was
    }

    /// Whether what stands in the step `step` of `now` under `name` is what the person
    /// typed there.
    pub(super) fn wrote(&self, now: &Definition, step: &StepId, name: &str) -> bool {
        let typed = self.typed(step, name);
        typed.is_some() && typed == now.find(step).map(|step| held(step, name).hash())
    }

    fn typed(&self, step: &StepId, input: &str) -> Option<ContentHash> {
        self.words_typed.get(step)?.get(input).copied()
    }
}

/// Whether what a person types into the step `now` takes the place of what they agreed
/// to in `yes`.
fn are_alike(yes: &Step, now: &Step) -> bool {
    match (yes, now) {
        (Step::Do(yes), Step::Do(now)) => yes.action == now.action,
        (Step::AskMeFirst(_), Step::AskMeFirst(_)) => true,
        (
            Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_),
            Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_),
        ) => false,
    }
}

/// What stands in a step under one name.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Held<'a> {
    Nothing,
    Input(&'a Input),
    Words(&'a Template),
    Answers(&'a AskKind),
}

fn held<'a>(step: &'a Step, name: &str) -> Held<'a> {
    match (step, name) {
        (Step::Do(step), name) => step.inputs.get(name).map_or(Held::Nothing, Held::Input),
        (Step::AskMeFirst(ask), ITS_WORDS) => Held::Words(&ask.question),
        (Step::AskMeFirst(ask), ITS_ANSWERS) => Held::Answers(&ask.answer),
        (Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_), _) => Held::Nothing,
    }
}

impl Held<'_> {
    /// Whether nobody's words are in it.
    fn says_nothing(self) -> bool {
        match self {
            // A yes or a no has no words of its own.
            Self::Nothing | Self::Answers(AskKind::Approval) | Self::Input(Input::Blank { .. }) => {
                true
            }
            Self::Input(Input::Value(Value::Text(text))) => text.trim().is_empty(),
            Self::Words(words) => words.says_nothing(),
            Self::Input(
                Input::Value(
                    Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_),
                )
                | Input::From(_)
                | Input::Template(_),
            )
            | Self::Answers(AskKind::Choice { .. } | AskKind::Form { .. }) => false,
        }
    }

    /// An input that is not there has one too.
    fn hash(self) -> ContentHash {
        let written = match self {
            Self::Nothing => serde_json::to_string(&None::<&Input>),
            Self::Input(input) => serde_json::to_string(input),
            Self::Words(words) => serde_json::to_string(words),
            Self::Answers(answers) => serde_json::to_string(answers),
        };
        ContentHash::of(written.unwrap_or_default().as_bytes())
    }
}
