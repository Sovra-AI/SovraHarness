//! What a change of the helper's does that nobody asked for: a step that is there
//! twice, and a step that is gone or does another thing.
//!
//! A small AI that is to change one thing can write the whole workflow once more, or
//! write it again and forget the last step, or make a line in the chat out of the
//! notification it is to take out. Nobody asked for two of the same notification or for
//! none, and nobody reads twelve steps to find that out. So Sovra compares. For a step
//! twice the helper has to ask the person first. What it left out or made into another
//! thing it has to send a second time. A person who changes a step by hand is asked
//! nothing.

use std::collections::BTreeMap;

use serde_json::{Value as Json, json};

use super::Refused;
use crate::workflows::{Definition, Sentence, Step, StepId, in_quotes};

/// How much of the person's message is said back to the helper.
const MAX_SAID_CHARS: usize = 300;
/// How many of the steps that would go are named with the call that takes only them out.
const MAX_WAYS_OUT: usize = 3;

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

/// One step that would not be there any more as what it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Gone {
    pub step: StepId,
    /// What a step of this name would do instead, when there is one.
    pub now: Option<String>,
}

/// The steps of `before` that are not in `after`, or do another thing there, in their
/// order.
pub fn steps_gone(before: &Definition, after: &Definition) -> Vec<Gone> {
    before
        .outline()
        .into_iter()
        .filter_map(|row| {
            let id = row.step.id();
            let now = after.find(id).map(what_it_does);
            (now != Some(what_it_does(row.step))).then(|| Gone {
                step: id.clone(),
                now: now.map(str::to_owned),
            })
        })
        .collect()
}

/// The one thing that makes a step another one when it changes.
fn what_it_does(step: &Step) -> &str {
    match step {
        Step::Do(step) => step.action.as_str(),
        Step::AskMeFirst(_) => "ask",
        Step::If(_) => "if",
        Step::Wait(_) => "wait",
        Step::Stop(_) => "stop",
    }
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
        // Two are enough to see what went wrong.
        let reasons = twice.iter().take(2).map(|twice| {
            format!(
                "The new step {} is one that is there already, once more: {}",
                in_quotes(twice.step.as_str()),
                line_of(&twice.like, lines)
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

    /// Every step was to be written again, and `gone` are not among them as what they
    /// are. `lines` is the workflow as it is and `after` as it would be, `said` is the
    /// message this answers, and `rest` is what the call changes besides the steps.
    ///
    /// The person's own words settle it, and the calls that would be right are there to
    /// be copied: a small AI told only to write every step once more makes the next slip
    /// in doing so.
    pub fn for_gone(
        gone: &[Gone],
        lines: &[Sentence],
        after: &[Sentence],
        said: &str,
        rest: Option<&Json>,
    ) -> Self {
        let reasons = gone.iter().map(|gone| {
            let (name, is) = (in_quotes(gone.step.as_str()), line_of(&gone.step, lines));
            if gone.now.is_some() {
                let would = line_of(&gone.step, after);
                format!(
                    "\"steps\" makes the step {name} another one. It is: {is} It would be: {would}"
                )
            } else {
                format!("\"steps\" leaves out the step {name}, so it would be gone: {is}")
            }
        });
        let said: String = said.trim().chars().take(MAX_SAID_CHARS).collect();
        // A call that changes something else as well was most likely sent for that, and
        // lost a step on the way. A small AI that is also shown how to take the step out
        // sends both in one, so it is shown the one call. The same call again does both.
        let ways: Vec<String> = match rest {
            Some(rest) => vec![format!("To leave every step as it is: {rest}.")],
            None => gone
                .iter()
                .take(MAX_WAYS_OUT)
                .map(|gone| {
                    let step = gone.step.as_str();
                    format!(
                        "To take {} out and change nothing else: {}.",
                        in_quotes(step),
                        json!({ "edits": [{ "remove": step }] })
                    )
                })
                .collect(),
        };
        let asks = if said.is_empty() {
            "Send what the person asked for and nothing else.".to_owned()
        } else {
            format!(
                "The person wrote: {} Send what does exactly that and nothing else.",
                in_quotes(&said)
            )
        };
        let mut refused = Self::plain("Nothing was changed.").with_fix(format!(
            "{asks} {} Only if they ask for all that this call does, send it again as it was.",
            ways.join(" ")
        ));
        refused.reasons.splice(0..0, reasons);
        refused.steps = gone.iter().map(|gone| gone.step.clone()).collect();
        refused
    }
}

/// The step as the person reads it.
fn line_of(step: &StepId, lines: &[Sentence]) -> String {
    lines
        .iter()
        .find(|line| line.step.as_ref() == Some(step))
        .map_or_else(|| in_quotes(step.as_str()), ToString::to_string)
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

    #[test]
    fn a_step_that_is_gone_is_named_also_when_an_if_took_it_along() {
        let inside = Step::If(IfStep {
            id: "if".into(),
            left: Reference::new("list", ["count"]),
            test: Comparison::IsEmpty,
            then: vec![tell("say", "list")],
            otherwise: vec![],
        });
        let was = workflow(&[list("list", "/home/sam/In"), inside]);
        let only = workflow(&[list("list", "/home/sam/Other")]);
        let gone = |step: &str| Gone {
            step: step.into(),
            now: None,
        };
        assert_eq!(steps_gone(&was, &only), [gone("if"), gone("say")]);
        assert_eq!(steps_gone(&only, &was), []);
        assert_eq!(steps_gone(&was, &was), []);

        let lines = crate::workflows::sentences(
            &was,
            &crate::workflows::builtin_actions(),
            &crate::time_zone::LocalZone::utc(),
        );
        let refused = Refused::for_gone(&[gone("list")], &lines, &[], " Take the list out. ", None);
        assert_eq!(
            refused.reasons,
            [
                "\"steps\" leaves out the step \"list\", so it would be gone: 1. Do: list the \
                 files in \"In\".",
                "Nothing was changed."
            ]
        );
        assert_eq!(
            refused.fix.unwrap(),
            "The person wrote: \"Take the list out.\" Send what does exactly that and nothing \
             else. To take \"list\" out and change nothing else: \
             {\"edits\":[{\"remove\":\"list\"}]}. Only if they ask for all that this call does, \
             send it again as it was."
        );
        assert_eq!(refused.steps, [StepId::from("list")]);
        // Nothing they said is made up when there is nothing to say back.
        let monday = json!({ "when": "every Monday at 10:00" });
        let silent = Refused::for_gone(&[gone("list")], &lines, &[], "", Some(&monday))
            .fix
            .unwrap();
        assert!(
            silent.starts_with("Send what the person asked for and nothing else."),
            "{silent}"
        );
        // The step was most likely lost on the way to the other change. Regression: shown
        // how to take it out as well, a small AI sent both calls as one.
        assert!(
            silent.contains("To leave every step as it is: {\"when\":\"every Monday at 10:00\"}."),
            "{silent}"
        );
        assert!(!silent.contains("To take"), "{silent}");
    }

    #[test]
    fn a_step_that_would_do_another_thing_is_named_with_both() {
        let was = workflow(&[list("list", "/home/sam/In"), tell("tell", "list")]);
        // The same step with other words is still that step.
        let mut worded = was.clone();
        let Step::Do(step) = &mut worded.steps[1] else {
            panic!("a Do step")
        };
        step.inputs.clear();
        assert_eq!(steps_gone(&was, &worded), []);

        let mut turned = was.clone();
        turned.steps[1] = list("tell", "/home/sam/Other");
        let gone = steps_gone(&was, &turned);
        assert_eq!(
            gone,
            [Gone {
                step: "tell".into(),
                now: Some("files.list".into())
            }]
        );
        let lines = |of: &Definition| {
            crate::workflows::sentences(
                of,
                &crate::workflows::builtin_actions(),
                &crate::time_zone::LocalZone::utc(),
            )
        };
        let refused = Refused::for_gone(&gone, &lines(&was), &lines(&turned), "Take it out.", None);
        assert!(
            refused.reasons[0]
                .starts_with("\"steps\" makes the step \"tell\" another one. It is: 2. Do: "),
            "{refused:?}"
        );
        assert!(
            refused.reasons[0].ends_with("It would be: 2. Do: list the files in \"Other\"."),
            "{refused:?}"
        );
        assert!(
            refused
                .fix
                .unwrap()
                .contains("{\"edits\":[{\"remove\":\"tell\"}]}")
        );
    }
}
