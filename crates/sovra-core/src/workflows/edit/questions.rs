//! What a person's answer is to.
//!
//! A person knows what they answer by what they are shown: the question, its
//! choices, and the words beside each box. The workflow wrote those. An answer that
//! goes on to a step is looked up by the names of the question and of the box, which
//! nobody is shown. So the same step can be handed the answer to another question
//! than the one that was agreed to, and a choice hands over words the workflow wrote.
//!
//! This says where a question is another one than before. The person's own changes to
//! it are left out ([`Wrote`]).

use std::collections::BTreeMap;

use super::reach::Reach;
use crate::workflows::definition::{
    ANSWERED, AskKind, AskStep, Definition, DoStep, FormField, Reference, Step, StepId,
    input_references,
};

/// Whether the person wrote with their own hand what now stands in the step of this
/// name: in one of its inputs, or in a question as [`ITS_WORDS`] or [`ITS_ANSWERS`].
pub(crate) type Wrote<'a> = &'a dyn Fn(&StepId, &str) -> bool;

/// The words a question asks.
pub(crate) const ITS_WORDS: &str = "question";
/// What it takes for an answer: yes or no, its choices, or its boxes.
pub(crate) const ITS_ANSWERS: &str = "answer";

/// The questions of a workflow, beside the same ones as they were.
pub(super) struct Questions<'a> {
    was: BTreeMap<&'a StepId, &'a AskStep>,
    now: BTreeMap<&'a StepId, &'a AskStep>,
    wrote: Wrote<'a>,
}

impl<'a> Questions<'a> {
    pub(super) fn new(was: &'a Definition, now: &'a Definition, wrote: Wrote<'a>) -> Self {
        Self {
            was: asked_in(was),
            now: asked_in(now),
            wrote,
        }
    }

    /// The question called `id` as it was, when there was one.
    pub(super) fn before(&self, id: &StepId) -> Option<&'a AskStep> {
        self.was.get(id).copied()
    }

    /// Whether `step` is handed an answer to something else than before.
    pub(super) fn hands_another_answer(&self, step: &DoStep) -> bool {
        let mut given = Vec::new();
        for input in step.inputs.values() {
            input_references(input, &mut given);
        }
        given
            .iter()
            .any(|reference| self.is_another_answer(reference))
    }

    fn is_another_answer(&self, reference: &Reference) -> bool {
        let Some(now) = self.now.get(&reference.step) else {
            return false;
        };
        // That it was answered says nothing of what was answered.
        if reference.field == [ANSWERED] {
            return false;
        }
        let Some(old) = self.was.get(&reference.step) else {
            return true;
        };
        self.asks_otherwise(old, now)
            || (self.takes_otherwise(old, now)
                && match (&old.answer, &now.answer) {
                    (AskKind::Form { fields: old }, AskKind::Form { fields: now }) => {
                        match reference.field.first() {
                            Some(name) => box_called(old, name) != box_called(now, name),
                            None => true,
                        }
                    }
                    (
                        AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
                        AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
                    ) => true,
                })
    }

    /// Whether `ask` is another question than before while something outside Sovra comes
    /// after it, and no step's own sentence says so.
    ///
    /// One rule for every kind of question: whatever is answered lets the run go on to
    /// what comes after, and silence stops it. So what a person was told there counts,
    /// whether or not the answer itself is used.
    pub(super) fn is_another(&self, ask: &StepId, reach: &Reach) -> bool {
        let (Some(old), Some(now)) = (self.was.get(ask), self.now.get(ask)) else {
            return false;
        };
        (self.asks_otherwise(old, now) || self.takes_otherwise(old, now))
            && reach.reaches_from(ask)
            && !self.is_said_by_a_step(old, now, reach)
    }

    /// Whether the steps that are handed the answer say all that is another one in the
    /// question. They say the question, its choices, and of its boxes the one they are
    /// handed.
    fn is_said_by_a_step(&self, old: &AskStep, now: &AskStep, reach: &Reach) -> bool {
        let handed = reach.handed(&now.id);
        // What an **If** makes of the answer is in no step's sentence.
        if reach.is_decided_by(&now.id) || !handed.iter().any(|one| self.is_another_answer(one)) {
            return false;
        }
        match (&old.answer, &now.answer) {
            (_, AskKind::Approval) => false,
            (_, AskKind::Choice { .. }) => true,
            (old, AskKind::Form { fields }) => {
                let old = match old {
                    AskKind::Form { fields } => fields.as_slice(),
                    AskKind::Approval | AskKind::Choice { .. } => &[],
                };
                // By what a person sees of a box. Its name is shown to nobody, and that
                // two have traded theirs is in the sentence of the step.
                let shown_in = |boxes: &[FormField], one: &FormField| {
                    let same =
                        |other: &FormField| other.label == one.label && other.kind == one.kind;
                    boxes.iter().any(same)
                };
                let mut others = fields.iter().filter(|one| !shown_in(old, one));
                others.all(|one| handed.iter().any(|from| is_of_box(from, &one.name)))
                    && old.iter().all(|one| {
                        shown_in(fields, one) || {
                            // Its box is there with other words, which are said.
                            fields.iter().any(|now| now.name == one.name)
                        }
                    })
            }
        }
    }

    fn asks_otherwise(&self, old: &AskStep, now: &AskStep) -> bool {
        old.question != now.question && !(self.wrote)(&now.id, ITS_WORDS)
    }

    fn takes_otherwise(&self, old: &AskStep, now: &AskStep) -> bool {
        old.answer != now.answer && !(self.wrote)(&now.id, ITS_ANSWERS)
    }
}

fn asked_in(definition: &Definition) -> BTreeMap<&StepId, &AskStep> {
    let mut asked = BTreeMap::new();
    for row in definition.outline() {
        if let Step::AskMeFirst(ask) = row.step {
            asked.entry(&ask.id).or_insert(ask);
        }
    }
    asked
}

/// Whether `from` is what is written in the box called `name`, or all the boxes.
pub(super) fn is_of_box(from: &Reference, name: &str) -> bool {
    from.field.first().is_none_or(|field| field == name)
}

fn box_called<'a>(fields: &'a [FormField], name: &str) -> Option<&'a FormField> {
    fields.iter().find(|field| field.name == name)
}
