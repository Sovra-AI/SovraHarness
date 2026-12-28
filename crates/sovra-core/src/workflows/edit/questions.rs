//! What a person's answer is to.
//!
//! A person knows what they answer by what they are shown: the question, its
//! choices, and the words beside each box. The workflow wrote those. An answer that
//! goes on to a step is looked up by the names of the question and of the box, which
//! nobody is shown. So the same step can be handed the answer to another question
//! than the one that was agreed to, and a choice hands over words the workflow wrote.
//!
//! This says where a question is another one than before, to whoever reads it: the name
//! of a box, the order of the choices and the name of an earlier step it shows are no
//! difference as long as the same answer goes to the same place. The person's own changes
//! to it are left out ([`Wrote`]).

use std::collections::BTreeMap;

use super::reach::Reach;
use super::same_call;
use crate::workflows::definition::{
    ANSWERED, AskKind, AskStep, Definition, DoStep, FieldKind, FormField, Input, Part, Reference,
    Step, StepId, Template, input_references,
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
    before: &'a Definition,
    after: &'a Definition,
    was: BTreeMap<&'a StepId, &'a AskStep>,
    now: BTreeMap<&'a StepId, &'a AskStep>,
    wrote: Wrote<'a>,
}

impl<'a> Questions<'a> {
    pub(super) fn new(was: &'a Definition, now: &'a Definition, wrote: Wrote<'a>) -> Self {
        Self {
            before: was,
            after: now,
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
        let old = match self.before.find(&step.id) {
            Some(Step::Do(old)) if old.action == step.action => Some(old),
            Some(
                Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_),
            )
            | None => None,
        };
        step.inputs.iter().any(|(name, now)| {
            let was = old.and_then(|old| old.inputs.get(name));
            if was.is_some_and(|was| self.hands_the_same(was, now)) {
                return false;
            }
            let mut given = Vec::new();
            input_references(now, &mut given);
            given.iter().any(|one| self.is_another_answer(one))
        })
    }

    /// Whether an input that was `was` and is `now` hands over the same: where only the
    /// name of a box is another one, it does.
    pub(super) fn hands_the_same(&self, was: &Input, now: &Input) -> bool {
        match (was, now) {
            (Input::From(was), Input::From(now)) => self.is_the_same_answer(was, now),
            (Input::Template(was), Input::Template(now)) => {
                are_the_same_words(was, now, |was, now| self.is_the_same_answer(was, now))
            }
            (
                Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. },
                Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. },
            ) => was == now,
        }
    }

    fn is_the_same_answer(&self, was: &Reference, now: &Reference) -> bool {
        if was == now {
            return !self.is_another_answer(now);
        }
        // The same box of the same question, under another name.
        let (Some(old), Some(new)) = (self.was.get(&was.step), self.now.get(&now.step)) else {
            return false;
        };
        let (AskKind::Form { fields: old_boxes }, AskKind::Form { fields: boxes }) =
            (&old.answer, &new.answer)
        else {
            return false;
        };
        let ([old_name], [name]) = (was.field.as_slice(), now.field.as_slice()) else {
            return false;
        };
        let seen = seen_box(old_boxes, old_name);
        was.step == now.step
            && self.are_the_same_words(old, new)
            && seen.is_some()
            && seen == seen_box(boxes, name)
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
        if self.asks_otherwise(old, now) {
            return true;
        }
        if (self.wrote)(&now.id, ITS_ANSWERS) {
            return false;
        }
        match (&old.answer, &now.answer) {
            // That a box takes something else now is said with the question.
            (AskKind::Form { fields: old }, AskKind::Form { fields: now }) => {
                let beside = |fields, name| seen_box(fields, name).map(|(beside, _)| beside);
                match reference.field.first() {
                    Some(name) => beside(old, name) != beside(now, name),
                    // All of the boxes go on, each under its name.
                    None => {
                        old.len() != now.len()
                            || now
                                .iter()
                                .any(|one| beside(old, &one.name) != beside(now, &one.name))
                    }
                }
            }
            (
                AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
                AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
            ) => !are_shown_alike(&old.answer, &now.answer),
        }
    }

    /// Whether `ask` is another question than before while something outside Sovra can
    /// still be reached from it, and no step's own sentence says so.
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
                // A step does not say that a box takes something else now.
                let takes_else = |one: &FormField| old.iter().any(|old| old.label == one.label);
                let is_handed =
                    |one: &FormField| handed.iter().any(|from| is_of_box(from, &one.name));
                others.all(|one| !takes_else(one) && is_handed(one))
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
        !self.are_the_same_words(old, now) && !(self.wrote)(&now.id, ITS_WORDS)
    }

    fn takes_otherwise(&self, old: &AskStep, now: &AskStep) -> bool {
        !are_shown_alike(&old.answer, &now.answer) && !(self.wrote)(&now.id, ITS_ANSWERS)
    }

    fn are_the_same_words(&self, old: &AskStep, now: &AskStep) -> bool {
        are_the_same_words(&old.question, &now.question, |was, now| {
            self.is_the_same_result(was, now)
        })
    }

    /// Whether both questions show what the same steps gave, whatever words are around it.
    pub(super) fn show_the_same_steps(&self, old: &AskStep, now: &AskStep) -> bool {
        let (old, now) = (shown_in(&old.question), shown_in(&now.question));
        let mut both = old.iter().zip(&now);
        old.len() == now.len() && both.all(|(was, now)| self.is_the_same_result(was, now))
    }

    /// Whether what a question shows comes from the same step, or from one that is it under
    /// another name.
    fn is_the_same_result(&self, was: &Reference, now: &Reference) -> bool {
        was == now
            || (was.field == now.field
                && match (self.before.find(&was.step), self.after.find(&now.step)) {
                    (Some(Step::Do(old)), Some(Step::Do(step))) => same_call(old, step),
                    (
                        Some(
                            Step::Do(_)
                            | Step::AskMeFirst(_)
                            | Step::If(_)
                            | Step::Wait(_)
                            | Step::Stop(_),
                        )
                        | None,
                        _,
                    ) => false,
                })
    }
}

fn shown_in(words: &Template) -> Vec<&Reference> {
    let parts = words.0.iter();
    parts
        .filter_map(|part| match part {
            Part::Text(_) => None,
            Part::From(reference) => Some(reference),
        })
        .collect()
}

/// Whether both have the same words, and between them results that are `alike`.
fn are_the_same_words(
    was: &Template,
    now: &Template,
    alike: impl Fn(&Reference, &Reference) -> bool,
) -> bool {
    was.0.len() == now.0.len()
        && was.0.iter().zip(&now.0).all(|parts| match parts {
            (Part::From(was), Part::From(now)) => alike(was, now),
            (Part::Text(was), Part::Text(now)) => was == now,
            (Part::Text(_), Part::From(_)) | (Part::From(_), Part::Text(_)) => false,
        })
}

/// Whether a person is shown the same choices, or the same boxes, in whatever order. What
/// they choose or write there is the same answer then.
fn are_shown_alike(old: &AskKind, now: &AskKind) -> bool {
    match (old, now) {
        (AskKind::Approval, AskKind::Approval) => true,
        (AskKind::Choice { options: old }, AskKind::Choice { options: now }) => {
            in_order(old) == in_order(now)
        }
        (AskKind::Form { fields: old }, AskKind::Form { fields: now }) => {
            old.len() == now.len()
                && now.iter().all(|one| {
                    let seen = seen_box(now, &one.name);
                    let mut same = old
                        .iter()
                        .filter(|old_one| seen_box(old, &old_one.name) == seen);
                    // Two that look the same are told apart by where they stand, so there
                    // the name says which of them is which.
                    let has_twin = now.iter().filter(|two| two.label == one.label).count() > 1;
                    same.any(|old_one| !has_twin || old_one.name == one.name)
                })
        }
        (
            AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
            AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
        ) => false,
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

/// What a person sees of the box called `name`: the words beside it, and which one it is
/// of those with the same words, and what it takes.
fn seen_box<'a>(fields: &'a [FormField], name: &str) -> Option<((&'a str, usize), FieldKind)> {
    let at = fields.iter().position(|field| field.name == name)?;
    let (above, field) = (fields.get(..at)?, fields.get(at)?);
    let which = above.iter().filter(|one| one.label == field.label).count();
    Some(((field.label.as_str(), which), field.kind))
}

fn in_order(options: &[String]) -> Vec<&str> {
    let mut options: Vec<&str> = options.iter().map(String::as_str).collect();
    options.sort_unstable();
    options
}
