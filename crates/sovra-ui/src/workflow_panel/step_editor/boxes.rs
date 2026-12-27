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
    StepId, Template, TextRule, WaitFor, When, Who,
};

use super::super::step_words::shape_of;
use super::edits::{compared_shape, text_given};
use super::parts::{Owner, Piece, pieces_of};
use super::start::Limit;
use super::{FieldId, How, Key, StepEditor};

/// The ways an input can be given, the one it opens with first.
pub(super) fn ways_to_give(wanted: &InputSpec) -> Vec<How> {
    if wanted.place.is_some() {
        // A place is written in the workflow: never an earlier result.
        return if is_a_folder(wanted) {
            vec![How::Later]
        } else {
            vec![How::Type, How::Later]
        };
    }
    match wanted.shape {
        // One of a few is picked, and nothing is written around it.
        Shape::Text if !wanted.choices.is_empty() => {
            vec![How::Type, How::Earlier, How::Later]
        }
        Shape::Text => vec![How::Type, How::Earlier, How::Text, How::Later],
        Shape::Number | Shape::YesNo => vec![How::Type, How::Earlier, How::Later],
        // A list of words is typed with one on each line.
        Shape::List(_) if is_typed(&wanted.shape) => {
            vec![How::Type, How::Earlier, How::Later]
        }
        Shape::List(_) | Shape::Record(_) => vec![How::Earlier, How::Later],
    }
}

/// Whether a value of this shape can be typed: a list, only when it is one of words.
fn is_typed(shape: &Shape) -> bool {
    match shape {
        Shape::Text | Shape::Number | Shape::YesNo => true,
        Shape::List(of) => **of == Shape::Text,
        Shape::Record(_) => false,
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

/// How many boxes for words text with earlier results in it has.
fn boxes_in(template: &Template) -> usize {
    pieces_of(template)
        .iter()
        .filter(|piece| matches!(piece, Piece::Words(_)))
        .count()
}

impl StepEditor {
    /// How `input` of the part called `part` is given: as the person chose
    /// just now, or else as the workflow has it.
    pub(super) fn way_given(
        &self,
        part: &str,
        input: &str,
        wanted: &InputSpec,
        given: Option<&Input>,
    ) -> How {
        let key = (part.to_owned(), FieldId::How(input.to_owned()));
        let stored = match given {
            Some(Input::Value(_)) => Some(How::Type),
            Some(Input::From(_)) => Some(How::Earlier),
            Some(Input::Template(_)) => Some(How::Text),
            // A blank is there to be filled in, so it opens ready for that:
            // the first of its ways. It stays a blank only where the person
            // said so themselves.
            Some(Input::Blank { .. }) if self.left.contains(&key) => Some(How::Later),
            Some(Input::Blank { .. }) | None => None,
        };
        let ways = ways_to_give(wanted);
        self.how
            .get(&key)
            .copied()
            .or(stored)
            .filter(|how| ways.contains(how))
            .or_else(|| ways.first().copied())
            .unwrap_or(How::Later)
    }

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
            let given = step.inputs.get(name);
            Some((wanted, given, self.way_given(part, name, wanted, given)))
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
            FieldId::Typed(name) => input(name).is_some_and(|(wanted, _, how)| {
                how == How::Type
                    && wanted.shape != Shape::YesNo
                    && wanted.choices.is_empty()
                    && !is_a_folder(wanted)
            }),
            FieldId::Folder(name) => {
                input(name).is_some_and(|(wanted, ..)| is_a_folder(wanted))
                    && self.typed_folders.contains(key)
            }
            FieldId::Ask(name) => input(name).is_some_and(|(_, given, how)| {
                how == How::Later && matches!(given, Some(Input::Blank { .. }))
            }),
            FieldId::Words(Owner::Input(name), at) => input(name).is_some_and(|(_, given, how)| {
                how == How::Text && *at < boxes_in(&text_given(given))
            }),
            FieldId::Words(Owner::Question, at) => {
                asked.is_some_and(|asked| *at < boxes_in(&asked.question))
            }
            FieldId::Words(Owner::Message, at) => {
                if let Some(Step::Stop(stop)) = step {
                    *at < boxes_in(&stop.message)
                } else {
                    false
                }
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
            | FieldId::Pieces(_)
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
            | FieldId::Note
            | FieldId::Remove => true,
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
                    | FieldId::Words(Owner::Input(of), _)
                    | FieldId::Pieces(Owner::Input(of)) => of == input,
                    _ => false,
                }
        };
        self.drafts.keys().chain(self.problems.keys()).any(about)
            || self
                .refused
                .as_ref()
                .and_then(|refused| Some((refused.subject.clone(), refused.field.clone()?)))
                .is_some_and(|key| about(&key))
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
        self.problems.remove(&key);
        self.units.remove(&key);
        if part == self.subject_key() {
            self.fields.remove(field);
        }
    }
}
