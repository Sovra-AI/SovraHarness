//! Which text boxes a part of the workflow has, and what becomes of the text
//! in one that a choice takes away.
//!
//! The time of day goes when a workflow starts every few minutes instead, and
//! what was typed for it goes too. Nobody can see it any more, so there is
//! nothing to keep it for, and a question about saving it would have nothing
//! to show. A box that is only folded away, or that stands in a part that is
//! not on screen, is still there.

use sovra_core::workflows::{
    AskKind, Comparison, Definition, Input, InputSpec, OnExpiry, Overlap, Shape, StartTime, Step,
    StepId, TextRule, WaitFor, When, Who,
};

use super::super::step_words::shape_of;
use super::edits::compared_shape;
use super::parts::Owner;
use super::start::Limit;
use super::{FieldId, Key, StepEditor};

/// Whether a card shows a field at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kept {
    InSight,
    /// It is behind **More**, or behind **Limits** for what starts a workflow.
    InMore,
}

impl Kept {
    pub(super) const fn of(field: &FieldId) -> Self {
        match field {
            FieldId::Action
            | FieldId::Ask(_)
            | FieldId::FormLabel(_)
            | FieldId::Who
            | FieldId::WhoName
            | FieldId::Expires
            | FieldId::Expiry
            | FieldId::ElseName
            | FieldId::ElseExpires
            | FieldId::WaitLimit
            | FieldId::Limit(_)
            | FieldId::Overlap
            | FieldId::Label
            | FieldId::Note => Self::InMore,
            FieldId::ActionSearch
            | FieldId::How(_)
            | FieldId::Typed(_)
            | FieldId::Folder(_)
            | FieldId::Text(_)
            | FieldId::SourceSearch
            | FieldId::AnswerKind
            | FieldId::Choice(_)
            | FieldId::LookAt
            | FieldId::Compare
            | FieldId::CompareValue
            | FieldId::OneOf(_)
            | FieldId::WaitKind
            | FieldId::WaitFor
            | FieldId::WaitUntil
            | FieldId::AtTime
            | FieldId::StartKind
            | FieldId::Clock
            | FieldId::Every
            | FieldId::OnceAt => Self::InSight,
        }
    }
}

/// Whether an input is text a person writes, with values from earlier steps in
/// it: not one of a few, and no place, which is written here in full.
pub(super) fn is_written(wanted: &InputSpec) -> bool {
    wanted.shape == Shape::Text
        && wanted.choices.is_empty()
        && wanted.place.is_none()
        && wanted.rule != Some(TextRule::OwnForm)
}

/// Whether an input is given what is typed in a plain box: a number, a list of
/// words, an app's own form, or a place that is written and not chosen.
fn is_typed(wanted: &InputSpec) -> bool {
    if !wanted.choices.is_empty() || is_a_folder(wanted) || is_written(wanted) {
        return false;
    }
    match &wanted.shape {
        Shape::Text | Shape::Number => true,
        Shape::List(of) => **of == Shape::Text,
        Shape::YesNo | Shape::Record(_) => false,
    }
}

/// Whether an input is a folder, which is chosen and not typed.
pub(super) fn is_a_folder(wanted: &InputSpec) -> bool {
    wanted.place.is_some() && wanted.rule == Some(TextRule::FolderLocation)
}

/// The longest `step` waits for a date, when that is not simply as long as a
/// run may take.
pub(super) fn limit_of_its_own(definition: &Definition, step: Option<&Step>) -> Option<u64> {
    let Some(Step::Wait(wait)) = step else {
        return None;
    };
    match wait.wait {
        WaitFor::Until { at_most_ms, .. } => {
            (at_most_ms != definition.limits.run_time_ms).then_some(at_most_ms)
        }
        WaitFor::Duration { .. } => None,
    }
}

impl StepEditor {
    /// Whether the part `key` names has the box it names, in `definition` and
    /// with what the person chose. What is no text box is always there.
    pub(super) fn has_box(&self, definition: &Definition, key: &Key) -> bool {
        let (part, field) = key;
        let step = part
            .strip_prefix("step:")
            .and_then(|step| definition.find(&StepId::from(step)));
        let input = |name: &str| {
            let Some(Step::Do(step)) = step else {
                return None;
            };
            let wanted = self.apps.actions().get(&step.action)?.inputs.get(name)?;
            Some((wanted, step.inputs.get(name)))
        };
        let asked = if let Some(Step::AskMeFirst(asked)) = step {
            Some(asked)
        } else {
            None
        };
        let compared = if let Some(Step::If(compared)) = step {
            Some(compared)
        } else {
            None
        };
        let waits_until = if let Some(Step::Wait(wait)) = step {
            Some(matches!(wait.wait, WaitFor::Until { .. }))
        } else {
            None
        };
        let starts = match definition.when {
            When::AtATime { cadence } => Some(cadence),
            When::ByHand => None,
        };
        match field {
            // One that is given something whole shows that, and no box.
            FieldId::Typed(name) => input(name).is_some_and(|(wanted, given)| {
                is_typed(wanted) && !matches!(given, Some(Input::From(_) | Input::Template(_)))
            }),
            FieldId::Text(Owner::Input(name)) => {
                input(name).is_some_and(|(wanted, _)| is_written(wanted))
            }
            FieldId::Text(Owner::Question) => asked.is_some(),
            FieldId::Text(Owner::Message) => matches!(step, Some(Step::Stop(_))),
            FieldId::Folder(name) => {
                input(name).is_some_and(|(wanted, _)| is_a_folder(wanted))
                    && self.typed_folders.contains(key)
            }
            FieldId::Ask(name) => {
                input(name).is_some_and(|(_, given)| matches!(given, Some(Input::Blank { .. })))
            }
            FieldId::Choice(at) => asked.is_some_and(
                |asked| matches!(&asked.answer, AskKind::Choice { options } if *at < options.len()),
            ),
            FieldId::FormLabel(at) => asked.is_some_and(
                |asked| matches!(&asked.answer, AskKind::Form { fields } if *at < fields.len()),
            ),
            FieldId::WhoName => {
                asked.is_some_and(|asked| !matches!(asked.who.as_slice(), [Who::Me] | []))
            }
            FieldId::Expires => asked.is_some(),
            FieldId::ElseName | FieldId::ElseExpires => asked
                .is_some_and(|asked| matches!(asked.on_expiry, OnExpiry::AskSomeoneElse { .. })),
            FieldId::CompareValue => compared.is_some_and(|step| {
                let looked_at = shape_of(definition, self.apps.actions(), &step.id, &step.left);
                match &step.test {
                    Comparison::Equals { .. }
                    | Comparison::Contains { .. }
                    | Comparison::IsMoreThan { .. } => {
                        compared_shape(&step.test, looked_at.as_ref()) != Shape::YesNo
                    }
                    Comparison::IsEmpty | Comparison::IsOneOf { .. } => false,
                }
            }),
            FieldId::OneOf(at) => compared.is_some_and(
                |step| matches!(&step.test, Comparison::IsOneOf { values } if *at < values.len()),
            ),
            FieldId::WaitFor => waits_until == Some(false),
            FieldId::WaitUntil => waits_until == Some(true),
            // Without a limit of its own a wait has the time a run has.
            FieldId::WaitLimit => limit_of_its_own(definition, step).is_some(),
            FieldId::AtTime => {
                waits_until == Some(true)
                    || (step.is_none() && matches!(starts, Some(StartTime::OnceAt { .. })))
            }
            FieldId::Clock => matches!(
                starts,
                Some(
                    StartTime::Daily { .. } | StartTime::Weekdays { .. } | StartTime::Weekly { .. }
                )
            ),
            FieldId::Every => matches!(
                starts,
                Some(StartTime::EveryHours { .. } | StartTime::EveryMinutes { .. })
            ),
            FieldId::OnceAt => matches!(starts, Some(StartTime::OnceAt { .. })),
            // How many may wait their turn is asked only where any may.
            FieldId::Limit(limit) => {
                *limit != Limit::Queue || definition.limits.overlap == Overlap::Queue
            }
            FieldId::Action
            | FieldId::ActionSearch
            | FieldId::How(_)
            | FieldId::SourceSearch
            | FieldId::AnswerKind
            | FieldId::Who
            | FieldId::Expiry
            | FieldId::LookAt
            | FieldId::Compare
            | FieldId::WaitKind
            | FieldId::StartKind
            | FieldId::Overlap
            | FieldId::Label
            | FieldId::Note => true,
        }
    }

    /// Whether something is typed for `input` of the part shown, or said about it, that a
    /// person would miss if the input were folded away.
    pub(super) fn has_words_about(&self, input: &str) -> bool {
        let part = self.subject_key();
        let about = |key: &Key| {
            key.0 == part
                && match &key.1 {
                    FieldId::How(of)
                    | FieldId::Typed(of)
                    | FieldId::Folder(of)
                    | FieldId::Ask(of)
                    | FieldId::Text(Owner::Input(of)) => of == input,
                    _ => false,
                }
        };
        self.drafts.keys().chain(self.problems.keys()).any(about)
            || self.refused_at().is_some_and(|key| about(&key))
    }

    /// Lets go of what was typed in the boxes of `part` that a choice of the
    /// person's has taken away. For after the choice: once the workflow holds
    /// it, or at once when there is nothing to save.
    ///
    /// A step that is gone keeps what was typed in it: Undo brings it back.
    pub(super) fn let_go_with_boxes(&mut self, part: &str) {
        if !self.is_there(part) {
            return;
        }
        let gone: Vec<FieldId> = self
            .drafts
            .keys()
            .chain(self.problems.keys())
            .chain(self.units.keys())
            .filter(|key| key.0 == part && !self.has_box(&self.definition, key))
            .map(|(_, field)| field.clone())
            .collect();
        for field in gone {
            self.let_go(part, &field);
        }
        if part == self.subject_key() {
            let definition = self.definition.clone();
            let mut fields = std::mem::take(&mut self.fields);
            fields.retain(|field, _| self.has_box(&definition, &(part.to_owned(), field.clone())));
            self.fields = fields;
        }
    }

    /// Lets go of what was typed in one box of `part`, and of what is said
    /// about it.
    pub(super) fn let_go(&mut self, part: &str, field: &FieldId) {
        let key = (part.to_owned(), field.clone());
        self.drafts.remove(&key);
        self.turned_down.remove(&key);
        self.problems.remove(&key);
        self.units.remove(&key);
        if part == self.subject_key() {
            self.fields.remove(field);
        }
    }
}
