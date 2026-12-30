//! Who may tell the AI what to do.
//!
//! A step that asks the AI gives it two things: what to do, and a text to do it with. The
//! text reaches the AI as something to read, and nothing in it is an order
//! ([`AiQuestion`](super::AiQuestion)). What it is to do is followed as it stands. So that
//! holds the workflow's own words and what a person answered, and nothing else: a letter,
//! a page or the name of a file is written by whoever sent it, and an answer the AI gave
//! about one can say what they wanted it to say.
//!
//! [`WasRead`] says which steps give back something of that kind, at any distance:
//!
//! - every step that uses a file, a folder or an app, and one nobody has described;
//! - a step for the AI that is given any of it;
//! - a step that saves a note of any of it. A note counts as what was put into it, and
//!   never as the person's words because it is kept with theirs. No step reads notes back
//!   yet. One that does belongs with the files, since nobody can tell who wrote a note.
//!
//! What a person answers is theirs, whatever the question showed them. An **If** that
//! looks at something that was read decides whether one of the workflow's own questions is
//! asked, and puts no word into it.

use std::collections::BTreeSet;

use super::builtin::BuiltinAction;
use super::definition::{Definition, DoStep, Input, Step, StepId, input_references, references_of};
use super::effects::{ActionName, ActionSpec};
use super::shown::in_quotes;
use super::summary::input_name;

/// The two things a step gives the AI, by the names of its inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ToldTheAi {
    /// What the AI is to do.
    pub(crate) order: &'static str,
    /// The text it does that with.
    pub(crate) reads: &'static str,
}

impl ToldTheAi {
    /// `None` for an action that does not ask the AI anything.
    pub(crate) fn by(action: &ActionName) -> Option<Self> {
        match BuiltinAction::named(action)? {
            BuiltinAction::AiAnswer | BuiltinAction::AiYesNo => Some(Self {
                order: "question",
                reads: "text",
            }),
            BuiltinAction::NotifyShow
            | BuiltinAction::ChatSay
            | BuiltinAction::NoteSave
            | BuiltinAction::NoteRemove
            | BuiltinAction::FilesList
            | BuiltinAction::FilesReadText
            | BuiltinAction::FilesCopy
            | BuiltinAction::FilesRemoveCopy
            | BuiltinAction::FilesMove
            | BuiltinAction::FilesMoveBack
            | BuiltinAction::FilesMakeFolder => None,
        }
    }

    /// What stands above the box for the order, in quotes: `"Question"`.
    pub(super) fn order_words(self, spec: &ActionSpec) -> String {
        label(self.order, spec)
    }

    /// What to do with something that was read and stands in the order, for a person and
    /// for the helper.
    pub(super) fn instead(self, spec: &ActionSpec) -> String {
        format!(
            "Put that in {}, and write in {} what you want to know from it.",
            label(self.reads, spec),
            label(self.order, spec)
        )
    }
}

fn label(name: &str, spec: &ActionSpec) -> String {
    in_quotes(&input_name(name, spec.inputs.get(name)))
}

/// The steps of a workflow whose result was read somewhere, or is made of what was.
#[derive(Debug)]
pub(super) struct WasRead<'a>(BTreeSet<&'a StepId>);

impl<'a> WasRead<'a> {
    pub(super) fn of(definition: &'a Definition) -> Self {
        // A step only uses results of steps before it, so one pass finds all.
        let mut read = Self(BTreeSet::new());
        for row in definition.outline() {
            if gives_what_was_read(row.step, |earlier| read.has(earlier)) {
                read.0.insert(row.step.id());
            }
        }
        read
    }

    /// Whether what `step` gives was read, or is made of what was.
    pub(super) fn has(&self, step: &StepId) -> bool {
        self.0.contains(step)
    }

    /// Whether any of what `input` holds was read.
    pub(super) fn is_in(&self, input: &Input) -> bool {
        let mut used = Vec::new();
        input_references(input, &mut used);
        used.iter().any(|from| self.has(&from.step))
    }
}

/// Whether what `step` gives was read somewhere, or is made of what was. `has` says it of
/// the steps before it.
pub(crate) fn gives_what_was_read(step: &Step, has: impl Fn(&StepId) -> bool) -> bool {
    let Step::Do(does) = step else {
        return false;
    };
    match BuiltinAction::named(&does.action) {
        Some(
            BuiltinAction::NotifyShow
            | BuiltinAction::ChatSay
            | BuiltinAction::NoteSave
            | BuiltinAction::NoteRemove
            | BuiltinAction::AiAnswer
            | BuiltinAction::AiYesNo,
        ) => references_of(step).into_iter().any(|from| has(&from.step)),
        Some(
            BuiltinAction::FilesList
            | BuiltinAction::FilesReadText
            | BuiltinAction::FilesCopy
            | BuiltinAction::FilesRemoveCopy
            | BuiltinAction::FilesMove
            | BuiltinAction::FilesMoveBack
            | BuiltinAction::FilesMakeFolder,
        )
        // An app's, or one nobody has described.
        | None => true,
    }
}

/// What `step` of `definition` tells the AI, when that holds something that was read.
pub(super) fn told_what_was_read(definition: &Definition, step: &DoStep) -> Option<ToldTheAi> {
    let told = ToldTheAi::by(&step.action)?;
    let order = step.inputs.get(told.order)?;
    WasRead::of(definition).is_in(order).then_some(told)
}

#[cfg(test)]
mod tests;
