//! What the person said themselves, of what a step is given.

use super::super::definition::{
    APPROVED, CHOICE, Definition, Input, Part, Reference, Step, StepId, Template, Who,
};
use super::answered::typed;
use super::{Answer, RunState, WaitEnd, WaitId};

/// A question of the run, and what the person this Sovra belongs to answered to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonSaid {
    /// The question as it was asked. `None` when an earlier result stood in it: then
    /// someone else wrote a part of it.
    pub asked: Option<String>,
    pub answered: String,
}

impl RunState {
    /// What the person said, when nothing else of this run is in `input` of `step`.
    ///
    /// Empty as soon as any of it came from somewhere else: a file, an app, an AI, another
    /// person, or what stands in for an answer in a test run. Empty as well when nothing of
    /// the run is in it. Fixed words around an answer are the workflow's own.
    pub fn said_by_the_person(
        &self,
        definition: &Definition,
        step: &StepId,
        input: &str,
    ) -> Vec<PersonSaid> {
        let given = match definition.find(step) {
            Some(Step::Do(step)) => step.inputs.get(input),
            Some(_) | None => None,
        };
        let from: Vec<&Reference> = match given {
            Some(Input::From(reference)) => vec![reference],
            Some(Input::Template(template)) => results_in(template).collect(),
            Some(Input::Value(_) | Input::Blank { .. }) | None => Vec::new(),
        };
        from.into_iter()
            .map(|reference| self.said_in(definition, reference))
            .collect::<Option<Vec<PersonSaid>>>()
            .unwrap_or_default()
    }

    fn said_in(&self, definition: &Definition, reference: &Reference) -> Option<PersonSaid> {
        let Some(Step::AskMeFirst(question)) = definition.find(&reference.step) else {
            return None;
        };
        // Asked again, it is the last time that counts.
        let last = (1..)
            .map_while(|round| self.wait(&WaitId::question(&reference.step, round)))
            .last()?;
        let Some(WaitEnd::Answered {
            by: Who::Me,
            answer,
            ..
        }) = &last.end
        else {
            return None;
        };
        let field = match reference.field.as_slice() {
            [field] => Some(field.as_str()),
            _ => None,
        };
        let answered = match answer {
            Answer::Yes if field == Some(APPROVED) => "yes".to_owned(),
            Answer::No if field == Some(APPROVED) => "no".to_owned(),
            Answer::Choice { option } if field == Some(CHOICE) => option.clone(),
            Answer::Form { values } => typed(values.get(field?)?),
            Answer::Yes | Answer::No | Answer::Choice { .. } | Answer::Decision { .. } => {
                return None;
            }
        };
        let is_its_own = results_in(&question.question).next().is_none();
        Some(PersonSaid {
            asked: is_its_own.then(|| last.opened.asked.words()),
            answered,
        })
    }
}

/// The earlier results that stand in `template`.
fn results_in(template: &Template) -> impl Iterator<Item = &Reference> {
    template.0.iter().filter_map(|part| match part {
        Part::From(reference) => Some(reference),
        Part::Text(_) => None,
    })
}
