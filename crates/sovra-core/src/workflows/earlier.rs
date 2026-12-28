//! What a step may use from the steps before it, for a picker to offer.
//!
//! A person who fills in a step picks from what earlier steps give back. This
//! lists what fits there, and it does not work that out a second time: it has
//! the checker walk the workflow, stops where the step stands, and asks the
//! checker's own rules of every result there is. So what a picker offers is
//! what the checker accepts, and the names it shows are the words the step's
//! sentence will use.

use super::builtin::BuiltinAction;
use super::check::{Standing, class_as_written, own_question, standing_at};
use super::definition::{ANSWERED, AskKind, Definition, Input, Reference, Shape, Step, StepId};
use super::effects::ActionCatalogue;
use super::instruction::{ToldTheAi, WasRead};
use super::summary::{MadeBy, reference_words};

/// What an earlier result is wanted for, which decides the kinds that fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted<'a> {
    /// To be given whole to an input of this kind.
    Fill(&'a Shape),
    /// To be put into a piece of text.
    InText,
    /// To be looked at by an **If**.
    LookAt,
}

impl Wanted<'_> {
    fn takes(self, shape: &Shape) -> bool {
        match self {
            Self::Fill(wanted) => shape == wanted,
            Self::InText => shape.is_plain(),
            Self::LookAt => true,
        }
    }
}

/// One thing an earlier step gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierResult {
    pub reference: Reference,
    pub shape: Shape,
    /// "the text from step 1": what a sentence about a step that uses it
    /// calls it ([`result_words`](super::result_words)).
    pub words: String,
    /// Whether a list for a person shows it. A mark Sovra puts on a file is
    /// left out: it may be used, and a workflow that does goes on working,
    /// but it says nothing to anybody.
    pub offered: bool,
}

/// An earlier step, with everything it gives back that fits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierStep {
    pub step: StepId,
    /// "1", "2.1": the number a person sees.
    pub number: String,
    /// What fits, the thing the step is there for first: the text of a step
    /// that reads a file, before whether it was cut short. The details of a
    /// question come in the order they are asked for. Never empty.
    pub fields: Vec<EarlierResult>,
}

/// What the step called `user` may use from the steps before it, for
/// `wanted`, in reading order.
///
/// `input` is the input being filled in, when `user` is a **Do** step. It
/// matters three times. A place is written in the workflow and never handed on by a
/// step, so nothing is offered for one. For what the AI is told to do nothing is
/// offered that was read ([`WasRead`]). And an input that comes from an
/// earlier step can make a call stricter, which decides whether the question
/// directly before the step covers it: a covered step may not use the answer
/// to its own question.
///
/// Offered are results of steps that have certainly run by then, and of those
/// only what is certainly there: a question that carries on when nobody
/// answers offers no choice. A group of details is offered part by part and
/// never as a whole, because no input takes one. Empty for a step that is not
/// in the workflow.
pub fn earlier_results(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    user: &StepId,
    input: Option<&str>,
    wanted: Wanted<'_>,
) -> Vec<EarlierStep> {
    let Some(standing) = standing_at(definition, catalogue, user) else {
        return Vec::new();
    };
    if is_a_place(&standing, catalogue, input) {
        return Vec::new();
    }
    let not_its_own = forbidden_answer(&standing, catalogue, input);
    let tells_the_ai = tells_the_ai(&standing, input).then(|| WasRead::of(definition));
    let numbers = definition.numbers();
    let mut steps: Vec<EarlierStep> = Vec::new();
    for row in definition.outline() {
        let step = row.step.id();
        // The first step keeps a name that is used twice, as everywhere else.
        let listed = steps.iter().any(|earlier| earlier.step == *step);
        let was_read = tells_the_ai.as_ref().is_some_and(|read| read.has(step));
        if listed || was_read || not_its_own == Some(step) {
            continue;
        }
        let Some(whole) = standing.gives(step) else {
            continue;
        };
        let made_by = MadeBy::step(Some(row.step));
        let mut parts = Vec::new();
        parts_of(whole, &mut Vec::new(), &mut parts);
        parts.sort_by_key(|field| place_of(made_by, field));
        let fields: Vec<EarlierResult> = parts
            .into_iter()
            .map(|field| Reference {
                step: step.clone(),
                field,
            })
            .filter_map(|reference| {
                let shape = standing.may_use(&reference)?;
                wanted.takes(shape).then(|| EarlierResult {
                    shape: shape.clone(),
                    words: reference_words(&numbers, made_by, &reference),
                    offered: !is_a_mark(made_by, &reference.field),
                    reference,
                })
            })
            .collect();
        if !fields.is_empty() {
            steps.push(EarlierStep {
                step: step.clone(),
                number: row.number,
                fields,
            });
        }
    }
    steps
}

/// Where `field` stands among what its step gives back. What stands in the
/// same place keeps the order of the names.
fn place_of(made_by: MadeBy<'_>, field: &[String]) -> usize {
    let Some(name) = field.first() else {
        return 0;
    };
    match made_by {
        MadeBy::Action(action) => {
            let main = BuiltinAction::named(action).and_then(BuiltinAction::main_output);
            usize::from(main != Some(name.as_str()))
        }
        // The answer itself, and then whether there was one.
        MadeBy::Question(_) if name == ANSWERED => usize::MAX,
        MadeBy::Question(AskKind::Form { fields }) => fields
            .iter()
            .position(|asked| asked.name == *name)
            .unwrap_or(fields.len()),
        MadeBy::Question(AskKind::Approval | AskKind::Choice { .. }) | MadeBy::Nothing => 0,
    }
}

/// Whether `field` is a mark Sovra puts on a file.
fn is_a_mark(made_by: MadeBy<'_>, field: &[String]) -> bool {
    match (made_by, field) {
        (MadeBy::Action(action), [name]) => {
            BuiltinAction::named(action).is_some_and(|action| action.is_a_mark(name))
        }
        (MadeBy::Action(_) | MadeBy::Question(_) | MadeBy::Nothing, _) => false,
    }
}

/// Whether the input being filled in names a place.
fn is_a_place(standing: &Standing<'_>, catalogue: &ActionCatalogue, input: Option<&str>) -> bool {
    let (Step::Do(step), Some(input)) = (standing.step, input) else {
        return false;
    };
    catalogue
        .get(&step.action)
        .and_then(|spec| spec.inputs.get(input))
        .is_some_and(|spec| spec.place.is_some())
}

/// Whether the input being filled in says what the AI is to do.
fn tells_the_ai(standing: &Standing<'_>, input: Option<&str>) -> bool {
    let (Step::Do(step), Some(input)) = (standing.step, input) else {
        return false;
    };
    ToldTheAi::by(&step.action).is_some_and(|told| told.order == input)
}

/// The question whose answer this step may not use, when there is one.
fn forbidden_answer<'a>(
    standing: &Standing<'a>,
    catalogue: &ActionCatalogue,
    input: Option<&str>,
) -> Option<&'a StepId> {
    let Step::Do(step) = standing.step else {
        return None;
    };
    let asked = own_question(standing.previous)?;
    // The step as it would be with that answer in it: a value nobody knows
    // yet is judged at its strictest.
    let mut inputs = step.inputs.clone();
    if let Some(input) = input {
        let answer = Reference {
            step: asked.id.clone(),
            field: Vec::new(),
        };
        inputs.insert(input.to_owned(), Input::From(answer));
    }
    class_as_written(catalogue.get(&step.action), &inputs)
        .changes()
        .then_some(&asked.id)
}

/// The path to every named part of `shape` that is not itself a group.
fn parts_of(shape: &Shape, path: &mut Vec<String>, found: &mut Vec<Vec<String>>) {
    match shape {
        Shape::Record(fields) => {
            for (name, inner) in fields {
                path.push(name.clone());
                parts_of(inner, path, found);
                path.pop();
            }
        }
        // What a step gives back is a group with names. One that is not has
        // no part to point at.
        Shape::Text | Shape::Number | Shape::YesNo | Shape::List(_) => {
            if !path.is_empty() {
                found.push(path.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests;
