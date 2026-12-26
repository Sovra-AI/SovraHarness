//! A step the helper adds although the workflow does just that already.
//!
//! A small AI that is to change one thing can write the whole workflow once
//! more. Nobody asked for a file that is copied twice or two of the same
//! notification, and nobody reads twelve steps to find out that six of them
//! are there again. So Sovra compares, and the helper has to ask the person
//! first. A person who adds a step by hand is asked nothing.

use std::collections::BTreeMap;

use serde_json::Value as Json;

use super::Refused;
use crate::workflows::{Definition, Sentence, Step, StepId, in_quotes};

/// One step that would be there twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Twice {
    /// The new one.
    pub step: StepId,
    /// The one that is there and does the same.
    pub like: StepId,
}

/// The steps `after` has more than `before` that say and set the same as one that is in
/// both. What a step is called does not count, and what it uses of a step that is there
/// twice itself counts as the same.
///
/// A **Wait** and a **Stop** are left out: they do nothing by themselves, and the same
/// pause is right in more than one place.
pub fn steps_twice(before: &Definition, after: &Definition) -> Vec<Twice> {
    let there: Vec<(&StepId, Json)> = before
        .outline()
        .into_iter()
        .filter(|row| does_something(row.step) && after.find(row.step.id()).is_some())
        .map(|row| (row.step.id(), without_names(row.step, &BTreeMap::new())))
        .collect();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut twice = Vec::new();
    for row in after.outline() {
        let id = row.step.id();
        if !does_something(row.step) || before.find(id).is_some() {
            continue;
        }
        let new = without_names(row.step, &names);
        if let Some((like, _)) = there.iter().find(|(_, step)| *step == new) {
            names.insert(id.to_string(), like.to_string());
            twice.push(Twice {
                step: id.clone(),
                like: (*like).clone(),
            });
        }
    }
    twice
}

fn does_something(step: &Step) -> bool {
    match step {
        Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) => true,
        Step::Wait(_) | Step::Stop(_) => false,
    }
}

/// `step` as it is saved, without its own name and those of the steps inside it, and
/// with the first name of each pair in `names` as the second.
fn without_names(step: &Step, names: &BTreeMap<String, String>) -> Json {
    let mut saved = serde_json::to_value(step).unwrap_or_default();
    nameless(&mut saved);
    renamed(&mut saved, names);
    saved
}

fn nameless(step: &mut Json) {
    // The kind of the step is the one name around all of it.
    let inside = step
        .as_object_mut()
        .and_then(|kind| kind.values_mut().next())
        .and_then(Json::as_object_mut);
    let Some(parts) = inside else { return };
    parts.remove("id");
    for under in ["then", "otherwise"] {
        if let Some(Json::Array(steps)) = parts.get_mut(under) {
            steps.iter_mut().for_each(nameless);
        }
    }
}

fn renamed(value: &mut Json, names: &BTreeMap<String, String>) {
    match value {
        Json::Object(parts) => {
            // Where a result is used: `{"step": "list", "field": ["count"]}`.
            let is_a_use = parts.keys().all(|name| name == "step" || name == "field");
            if let Some(Json::String(step)) = parts.get_mut("step").filter(|_| is_a_use)
                && let Some(own) = names.get(step)
            {
                step.clone_from(own);
            }
            parts.values_mut().for_each(|part| renamed(part, names));
        }
        Json::Array(items) => items.iter_mut().for_each(|item| renamed(item, names)),
        Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
    }
}

impl Refused {
    /// The change would put `twice` into the workflow once more, and the person has not
    /// been asked. `lines` is the workflow as it is.
    pub fn for_twice(twice: &[Twice], lines: &[Sentence]) -> Self {
        let line = |twice: &Twice| {
            lines
                .iter()
                .find(|line| line.step.as_ref() == Some(&twice.like))
                .map_or_else(|| in_quotes(twice.like.as_str()), ToString::to_string)
        };
        // Two are enough to see what went wrong.
        let reasons = twice.iter().take(2).map(|twice| {
            format!(
                "The new step {} is one that is there already, once more: {}",
                in_quotes(twice.step.as_str()),
                line(twice)
            )
        });
        let mut refused = Self::plain("Nothing was changed.").with_fix(
            "Send only what is really new or different, and use what the steps that are there \
             give by their own ids. If the person wants the same thing done twice, ask them \
             that and end your reply. After their answer, send it again.",
        );
        refused.reasons.splice(0..0, reasons);
        refused.steps = twice.iter().map(|twice| twice.like.clone()).collect();
        refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::{
        AskKind, AskStep, Comparison, IfStep, Input, OnExpiry, Reference, StopStep, Template,
        Value, WaitFor, WaitStep, Who, WorkflowId,
    };

    fn act(id: &str, action: &str, inputs: &[(&str, Input)]) -> Step {
        Step::Do(crate::workflows::DoStep {
            id: id.into(),
            action: action.into(),
            connection: None,
            inputs: inputs
                .iter()
                .map(|(name, give)| ((*name).to_owned(), give.clone()))
                .collect(),
        })
    }

    fn list(id: &str, folder: &str) -> Step {
        act(
            id,
            "files.list",
            &[("folder", Input::Value(Value::text(folder)))],
        )
    }

    fn tell(id: &str, of: &str) -> Step {
        let count = Input::From(Reference::new(of, ["count"]));
        act(id, "chat.say", &[("text", count)])
    }

    fn workflow(steps: &[Step]) -> Definition {
        let mut made = Definition::draft(WorkflowId::from("w"), "Count");
        made.steps = steps.to_vec();
        made
    }

    fn twice(before: &[Step], after: &[Step]) -> Vec<(String, String)> {
        steps_twice(&workflow(before), &workflow(after))
            .into_iter()
            .map(|twice| (twice.step.to_string(), twice.like.to_string()))
            .collect()
    }

    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(step, like)| ((*step).to_owned(), (*like).to_owned()))
            .collect()
    }

    #[test]
    fn a_workflow_that_is_added_once_more_is_seen_whatever_its_steps_are_called() {
        let was = [list("list", "/home/sam/In"), tell("tell", "list")];
        let mut now = was.to_vec();
        now.push(list("mine", "/home/sam/In"));
        now.push(list("paid", "/home/sam/Paid"));
        now.push(tell("say", "mine"));
        now.push(tell("other", "paid"));
        assert_eq!(
            twice(&was, &now),
            pairs(&[("mine", "list"), ("say", "tell")]),
            "another folder and what is made of it is new"
        );
        assert_eq!(twice(&was, &was), []);
        // One in place of another is there once.
        let other = [list("mine", "/home/sam/In"), tell("say", "mine")];
        assert_eq!(twice(&was, &other), []);
        // Two that are new and alike were both asked for now.
        assert_eq!(twice(&[], &now), []);
    }

    #[test]
    fn a_question_and_an_if_count_and_a_pause_and_a_stop_do_not() {
        let ask = |id: &str| {
            Step::AskMeFirst(AskStep {
                id: id.into(),
                question: Template::plain("Is that right?"),
                answer: AskKind::Approval,
                who: vec![Who::Me],
                expires_after_ms: 3_600_000,
                on_expiry: OnExpiry::Refuse,
            })
        };
        let wait = |id: &str| {
            Step::Wait(WaitStep {
                id: id.into(),
                wait: WaitFor::Duration { ms: 60_000 },
            })
        };
        let stop = |id: &str| {
            Step::Stop(StopStep {
                id: id.into(),
                message: Template::plain("Done"),
            })
        };
        let either = |id: &str, then: &[Step], otherwise: &[Step]| {
            Step::If(IfStep {
                id: id.into(),
                left: Reference::new("list", ["count"]),
                test: Comparison::IsEmpty,
                then: then.to_vec(),
                otherwise: otherwise.to_vec(),
            })
        };
        let first = either("if", &[tell("say", "list")], &[stop("end")]);
        let was = [
            list("list", "/home/sam/In"),
            ask("sure"),
            wait("pause"),
            first,
        ];
        let mut now = was.to_vec();
        now.push(ask("sure-2"));
        now.push(wait("pause-2"));
        now.push(either("if-2", &[tell("say-2", "list")], &[stop("end-2")]));
        assert_eq!(
            twice(&was, &now),
            pairs(&[("sure-2", "sure"), ("if-2", "if"), ("say-2", "say")])
        );
        // Inside an If it is once more as well.
        let mut now = was.to_vec();
        now.push(either("if-3", &[ask("sure-3")], &[]));
        assert_eq!(twice(&was, &now), pairs(&[("sure-3", "sure")]));
    }

    #[test]
    fn the_helper_is_told_which_step_it_is_and_what_to_ask() {
        let was = workflow(&[list("list", "/home/sam/In")]);
        let lines = crate::workflows::sentences(
            &was,
            &crate::workflows::builtin_actions(),
            &crate::time_zone::LocalZone::utc(),
        );
        let again = Twice {
            step: "mine".into(),
            like: "list".into(),
        };
        let refused = Refused::for_twice(&[again], &lines);
        assert_eq!(
            refused.reasons,
            [
                "The new step \"mine\" is one that is there already, once more: 1. Do: list the \
                 files in \"In\".",
                "Nothing was changed."
            ]
        );
        assert!(
            refused
                .fix
                .unwrap()
                .contains("ask them that and end your reply")
        );
        assert_eq!(refused.steps, [StepId::from("list")]);
    }
}
