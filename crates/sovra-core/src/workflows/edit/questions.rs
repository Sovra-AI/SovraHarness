//! What a person's answer is to.
//!
//! A person knows what they answer by what they are shown: the question, its
//! choices, and the words beside each box. The workflow wrote those. An answer that
//! goes on to a step is looked up by the names of the question and of the box, which
//! nobody is shown. So the same step can be handed the answer to another question
//! than the one that was agreed to, and a choice hands over words the workflow wrote.
//! In the same way an **If** can go by the answer in another box, and a later question
//! can show it, under a question that looks as it did.
//!
//! This says where a question is another one than before, to whoever reads it: the name
//! of a box, the order of the choices and the name of an earlier step it shows are no
//! difference as long as the same answer goes to the same place. The person's own changes
//! to it are left out ([`Wrote`]).

use std::collections::BTreeMap;

use super::reach::Reach;
use super::{longest_wait, may_answer, same_call};
use crate::workflows::definition::{
    ANSWERED, AskKind, AskStep, Comparison, Definition, DoStep, FieldKind, FormField, IfStep,
    Input, OnExpiry, Part, Reference, Step, StepId, Template, input_references, references_of,
};

/// Whether the person wrote with their own hand what now stands in the step of this
/// name: in one of its inputs, or in a question as [`ITS_WORDS`] or [`ITS_ANSWERS`].
pub(crate) type Wrote<'a> = &'a dyn Fn(&StepId, &str) -> bool;

/// The words a question asks.
pub(crate) const ITS_WORDS: &str = "question";
/// What it takes for an answer: yes or no, its choices, or its boxes.
pub(crate) const ITS_ANSWERS: &str = "answer";

/// What is new in what an **If** goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Decides {
    AsBefore,
    /// It looks at another result, whatever the test.
    ByAnotherResult,
    /// It holds the same result against something else.
    ByAnotherTest,
}

/// Whether a question can be the one that an old one is now.
type Fits<'a> = fn(&Questions<'a>, &AskStep, &AskStep) -> bool;

/// The questions of a workflow, beside the same ones as they were.
pub(super) struct Questions<'a> {
    before: &'a Definition,
    after: &'a Definition,
    was: BTreeMap<&'a StepId, &'a AskStep>,
    now: BTreeMap<&'a StepId, &'a AskStep>,
    /// By the name of a question as it was: the name of the one it is now. That is another
    /// name where a person sees no difference.
    again: BTreeMap<&'a StepId, &'a StepId>,
    wrote: Wrote<'a>,
}

impl<'a> Questions<'a> {
    pub(super) fn new(was: &'a Definition, now: &'a Definition, wrote: Wrote<'a>) -> Self {
        let mut questions = Self {
            before: was,
            after: now,
            was: asked_in(was),
            now: asked_in(now),
            again: BTreeMap::new(),
            wrote,
        };
        questions.find_again();
        questions
    }

    /// Finds each question again: the one that looks the same, by the same name if it can
    /// be, and otherwise what stands under its name now. Each new one is one old one.
    fn find_again(&mut self) {
        let in_order = |definition: &'a Definition, all: &BTreeMap<&'a StepId, &'a AskStep>| {
            let rows = definition.outline().into_iter();
            let asked = rows.filter_map(|row| match row.step {
                Step::AskMeFirst(ask) => Some(ask),
                Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
            });
            let is_known =
                |ask: &&'a AskStep| all.get(&ask.id).is_some_and(|one| std::ptr::eq(*one, *ask));
            asked.filter(is_known).collect::<Vec<_>>()
        };
        let mut left = in_order(self.before, &self.was);
        let mut free = in_order(self.after, &self.now);
        let looks_the_same_there: Fits<'a> =
            |all, old, new| old.id == new.id && all.look_the_same(old, new);
        let looks_the_same: Fits<'a> = |all, old, new| all.look_the_same(old, new);
        let is_there: Fits<'a> = |_, old, new| old.id == new.id;
        for fits in [looks_the_same_there, looks_the_same, is_there] {
            left.retain(|old| {
                let Some(at) = free.iter().position(|new| fits(self, old, new)) else {
                    return true;
                };
                self.again.insert(&old.id, &free.remove(at).id);
                false
            });
        }
    }

    /// The name of the question that `id` is now, when it is still asked.
    pub(super) fn again(&self, id: &StepId) -> Option<&'a StepId> {
        self.again.get(id).copied()
    }

    /// Whether the question called `was` is there under the other name `now`, and nobody
    /// who is asked can tell the difference.
    fn has_the_new_name(&self, was: &StepId, now: &StepId) -> bool {
        was != now && self.again(was) == Some(now)
    }

    /// Whether the question called `now` is one that had another name.
    fn is_an_old_one(&self, now: &StepId) -> bool {
        let mut again = self.again.iter();
        again.any(|(was, name)| *name == now && *was != now)
    }

    /// Whether the question called `now` is one that had another name, and nothing is handed
    /// on under the name it has now.
    fn only_has_another_name(&self, now: &StepId) -> bool {
        let is_used = || {
            let rows = self.after.outline().into_iter();
            let mut used = rows.flat_map(|row| references_of(row.step));
            used.any(|from| from.step == *now)
        };
        self.is_an_old_one(now) && !is_used()
    }

    /// Whether `now` asks the same people the same as `old`, for no longer, and goes on
    /// without an answer only where that did.
    pub(super) fn look_the_same(&self, old: &AskStep, now: &AskStep) -> bool {
        let goes_on = |ask: &AskStep| matches!(ask.on_expiry, OnExpiry::Skip);
        self.are_the_same_words(old, now)
            && are_shown_alike(&old.answer, &now.answer)
            && may_answer(now).is_subset(&may_answer(old))
            && longest_wait(now) <= longest_wait(old)
            && (goes_on(old) || !goes_on(now))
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
        hold_the_same(was, now, &|was, now| self.is_the_same_answer(was, now))
    }

    /// Whether `now` is the very same call as `old`, with the same handed over.
    pub(super) fn is_the_same_call(&self, old: &DoStep, now: &DoStep) -> bool {
        let is_handed_the_same = || {
            let mut each = now.inputs.iter();
            each.all(|(name, now)| {
                let was = old.inputs.get(name);
                was.is_some_and(|was| was == now || self.hands_the_same(was, now))
            })
        };
        old.action == now.action
            && old.connection == now.connection
            && old.inputs.len() == now.inputs.len()
            && is_handed_the_same()
    }

    /// What the **If** `id` goes by, beside the same one as it was. One that follows a
    /// box to its new name goes by the same.
    pub(super) fn decides(&self, id: &StepId) -> Decides {
        let (Some(Step::If(old)), Some(Step::If(now))) =
            (self.before.find(id), self.after.find(id))
        else {
            return Decides::AsBefore;
        };
        self.goes_by(old, now)
    }

    /// Whether two **If** steps go by the same: the same answer or result, and the same test.
    pub(super) fn go_by_the_same(&self, old: &IfStep, now: &IfStep) -> bool {
        self.goes_by(old, now) == Decides::AsBefore
    }

    fn goes_by(&self, old: &IfStep, now: &IfStep) -> Decides {
        let alike = |was: &Reference, now: &Reference| {
            self.is_the_same_to_them(was, now)
                && (was.step != now.step || !self.is_one_of_several_that_changed(&now.step))
        };
        let held_against = |one: &IfStep| {
            let mut used = Vec::new();
            if let Comparison::Equals { value }
            | Comparison::Contains { value }
            | Comparison::IsMoreThan { value } = &one.test
            {
                input_references(value, &mut used);
            }
            !used.is_empty()
        };
        if !alike(&old.left, &now.left) {
            Decides::ByAnotherResult
        } else if is_the_same_test(&old.test, &now.test, &alike) {
            Decides::AsBefore
        } else if held_against(old) || held_against(now) {
            Decides::ByAnotherResult
        } else {
            Decides::ByAnotherTest
        }
    }

    /// Whether `was` and `now` are one result to whoever gives the answers: of a form what
    /// is written in the same box, by the words beside it. That a question asks or takes
    /// something else is said of the question itself, and is no difference here.
    ///
    /// This looks at no question another one shows, so it ends for a workflow that is not
    /// ready as well, where two can show each other.
    fn is_the_same_to_them(&self, was: &Reference, now: &Reference) -> bool {
        match (self.was.get(&was.step), self.now.get(&now.step)) {
            (None, None) => was == now,
            (Some(old), Some(new)) => {
                (was.step == now.step || self.has_the_new_name(&was.step, &now.step))
                    && ((was == now && (self.wrote)(&now.step, ITS_ANSWERS))
                        || is_written_in_the_same_box((old, &was.field), (new, &now.field)))
            }
            // An answer in the place of what a step gave, or the other way round.
            (Some(_), None) | (None, Some(_)) => false,
        }
    }

    /// Whether the question `id` asks something else, and another one does or is new. Two
    /// can have traded names: each says that it asks something else, and still nobody can
    /// tell from that which of them is looked at now.
    fn is_one_of_several_that_changed(&self, id: &StepId) -> bool {
        let is_another = |one: &AskStep| {
            let old = self.was.get(&one.id);
            old.is_none_or(|old| old.question != one.question)
        };
        self.now.get(id).is_some_and(|now| is_another(now))
            && !(self.wrote)(id, ITS_WORDS)
            && self
                .now
                .values()
                .any(|one| one.id != *id && is_another(one))
    }

    fn is_the_same_answer(&self, was: &Reference, now: &Reference) -> bool {
        if was == now {
            return !self.is_another_answer(now);
        }
        // The same box of the same question, under another name.
        let (Some(old), Some(new)) = (self.was.get(&was.step), self.now.get(&now.step)) else {
            return false;
        };
        if self.has_the_new_name(&was.step, &now.step) {
            return is_written_in_the_same_box((old, &was.field), (new, &now.field));
        }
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
            // One that looks the same as an old one is that one, but not for whoever used
            // what something else gave under this name.
            let is_a_new_name = self.before.find(&reference.step).is_none();
            return !(is_a_new_name && self.is_an_old_one(&reference.step));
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
                match reference.field.first() {
                    Some(name) => words_beside(old, name) != words_beside(now, name),
                    None => !name_the_same_boxes(old, now),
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
        !self.only_has_another_name(ask)
            && (self.asks_otherwise(old, now) || self.takes_otherwise(old, now))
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
        // Words of theirs can show an answer, and which one that is they did not write.
        let shows_another = || {
            let mut shown = shown_in(&now.question).into_iter();
            shown.any(|one| self.was.contains_key(&one.step) && !self.is_the_same_to_them(one, one))
        };
        !self.are_the_same_words(old, now) && (!(self.wrote)(&now.id, ITS_WORDS) || shows_another())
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
        self.is_the_same_to_them(was, now)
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

/// Whether both inputs hold the same, where the results in them are `alike`.
fn hold_the_same(was: &Input, now: &Input, alike: &dyn Fn(&Reference, &Reference) -> bool) -> bool {
    match (was, now) {
        (Input::From(was), Input::From(now)) => alike(was, now),
        (Input::Template(was), Input::Template(now)) => are_the_same_words(was, now, alike),
        (
            Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. },
            Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. },
        ) => was == now,
    }
}

fn is_the_same_test(
    was: &Comparison,
    now: &Comparison,
    alike: &dyn Fn(&Reference, &Reference) -> bool,
) -> bool {
    match (was, now) {
        (Comparison::Equals { value: was }, Comparison::Equals { value: now })
        | (Comparison::Contains { value: was }, Comparison::Contains { value: now })
        | (Comparison::IsMoreThan { value: was }, Comparison::IsMoreThan { value: now }) => {
            hold_the_same(was, now, alike)
        }
        (
            Comparison::Equals { .. }
            | Comparison::Contains { .. }
            | Comparison::IsMoreThan { .. }
            | Comparison::IsEmpty
            | Comparison::IsOneOf { .. },
            Comparison::Equals { .. }
            | Comparison::Contains { .. }
            | Comparison::IsMoreThan { .. }
            | Comparison::IsEmpty
            | Comparison::IsOneOf { .. },
        ) => was == now,
    }
}

/// Whether a person writes both answers in the same place: the box with the same words
/// beside it, or the only place there is. Each is a question and the name in its result.
fn is_written_in_the_same_box(
    (old, was): (&AskStep, &[String]),
    (new, now): (&AskStep, &[String]),
) -> bool {
    let ([old_name], [name]) = (was, now) else {
        // All of it, under the names it has.
        return was == now
            && match (&old.answer, &new.answer) {
                (AskKind::Form { fields: old }, AskKind::Form { fields: new }) => {
                    name_the_same_boxes(old, new)
                }
                (
                    AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
                    AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
                ) => true,
            };
    };
    if old_name == ANSWERED || name == ANSWERED {
        return old_name == name;
    }
    let is_the_only_one = |ask: &AskStep, name: &String| match &ask.answer {
        AskKind::Approval | AskKind::Choice { .. } => true,
        AskKind::Form { fields } => matches!(fields.as_slice(), [only] if only.name == *name),
    };
    if is_the_only_one(old, old_name) && is_the_only_one(new, name) {
        return true;
    }
    match (&old.answer, &new.answer) {
        (AskKind::Form { fields: old }, AskKind::Form { fields: new }) => {
            let beside = words_beside(old, old_name);
            beside.is_some() && beside == words_beside(new, name)
        }
        (
            AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
            AskKind::Approval | AskKind::Choice { .. } | AskKind::Form { .. },
        ) => false,
    }
}

/// Whether every name is that of the box with the same words beside it.
fn name_the_same_boxes(old: &[FormField], now: &[FormField]) -> bool {
    old.len() == now.len()
        && now
            .iter()
            .all(|one| words_beside(old, &one.name) == words_beside(now, &one.name))
}

/// The words beside the box called `name`, and which one it is of those with the same.
fn words_beside<'a>(fields: &'a [FormField], name: &str) -> Option<(&'a str, usize)> {
    seen_box(fields, name).map(|(beside, _)| beside)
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
