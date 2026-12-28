//! Which words in a workflow the person wrote with their own hand.
//!
//! What leaves Sovra is asked about when it is not what the person agreed to
//! ([`WorkflowView::new_to_agree`]). Words they typed into the card themselves are
//! theirs already, so those need no question. That holds only where nobody else can
//! have written any of them:
//!
//! - only [`DeskCommand::Edit`] of the person's counts, and of its edits only one
//!   that gives a step an input or takes it away. An undo, a version brought back
//!   and a suggestion that is kept type nothing;
//! - what the words took the place of was nothing, was agreed to, or was typed by
//!   them too. Whoever changes one word in a text the helper wrote has not written
//!   that text;
//! - it holds for that very value in that very input. Any other one is asked about,
//!   and a place always is.
//!
//! It is kept in the [`DeskRecord`] until the workflow is put to use, which is a yes
//! to all of it.

use std::collections::BTreeMap;

use super::DeskRecord;
#[cfg(doc)]
use super::{DeskCommand, WorkflowView};
use crate::group::ContentHash;
use crate::workflows::{Definition, DoStep, Edit, Input, Step, StepId, Value};

/// By step and by input: what the person put there.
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
            let (Edit::SetInput { step, input, .. } | Edit::ClearInput { step, input }) = edit
            else {
                continue;
            };
            let Some(now) = does(after, step) else {
                continue;
            };
            let old = does(before, step).and_then(|old| old.inputs.get(input));
            let yes = does(agreed, step).filter(|agreed| agreed.action == now.action);
            let (Some(yes), true) = (yes, old != now.inputs.get(input)) else {
                continue;
            };
            let theirs = old.is_none_or(holds_nothing)
                || old == yes.inputs.get(input)
                || self.typed(step, input) == Some(hash_of(old))
                || now.inputs.get(input).is_none_or(holds_nothing);
            let typed = self.words_typed.entry(step.clone()).or_default();
            if theirs {
                typed.insert(input.clone(), hash_of(now.inputs.get(input)));
            } else {
                typed.remove(input);
            }
        }
        self.words_typed
            .retain(|step, typed| !typed.is_empty() && does(after, step).is_some());
        self.words_typed != was
    }

    /// Whether what `step` is given as `input` now is what the person typed there.
    pub(super) fn wrote(&self, step: &DoStep, input: &str) -> bool {
        self.typed(&step.id, input) == Some(hash_of(step.inputs.get(input)))
    }

    fn typed(&self, step: &StepId, input: &str) -> Option<ContentHash> {
        self.words_typed.get(step)?.get(input).copied()
    }
}

fn does<'a>(definition: &'a Definition, step: &StepId) -> Option<&'a DoStep> {
    match definition.find(step)? {
        Step::Do(step) => Some(step),
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
    }
}

/// Whether nobody's words are in `input`.
fn holds_nothing(input: &Input) -> bool {
    match input {
        Input::Blank { .. } => true,
        Input::Value(Value::Text(text)) => text.trim().is_empty(),
        Input::Value(Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_))
        | Input::From(_)
        | Input::Template(_) => false,
    }
}

/// An input that is not there has one too.
fn hash_of(input: Option<&Input>) -> ContentHash {
    let written = serde_json::to_string(&input).unwrap_or_default();
    ContentHash::of(written.as_bytes())
}
