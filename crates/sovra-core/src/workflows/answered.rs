//! Where an answer goes: said on the question itself, before a person answers it.
//!
//! What they type is theirs, and a choice they press is the workflow's words. In both
//! cases nobody can tell from the question that an app is handed it.

use std::collections::{BTreeMap, BTreeSet};

use super::builtin::BuiltinAction;
use super::connected::app_with_address;
use super::definition::{
    ANSWERED, AskKind, AskStep, Definition, DoStep, Step, StepId, input_references,
};
use super::edit::only_shown_in_a_test_run;
use super::effects::ActionCatalogue;
use super::shown::in_quotes;
use super::summary::all_of_words;

/// One answer of a question: the question, and the box when it has some.
type AnswerIn<'a> = (&'a StepId, Option<&'a str>);

/// `Your answer goes to Notion.` for the question `ask` of `definition`, or `None` when
/// no app is handed the answer. With more than one box it says which:
/// `What you write in "Topic" goes to Notion.`
///
/// `yours` says that the person who reads this answers. A test run hands an app only what
/// it looks for. A yes or a no is never said to go anywhere: it hands over no words. The
/// AI is no app: that it is given answers is said where the workflow says what it does.
pub fn answer_goes_to(
    definition: &Definition,
    ask: &StepId,
    trial: bool,
    yours: bool,
    catalogue: &ActionCatalogue,
) -> Option<String> {
    let Some(Step::AskMeFirst(ask)) = definition.find(ask) else {
        return None;
    };
    let given = apps_given(definition, trial, catalogue);
    let goes = |apps: &BTreeSet<String>| {
        let apps: Vec<String> = apps.iter().cloned().collect();
        format!("goes to {}.", all_of_words(&apps))
    };
    let whole = if yours { "Your answer" } else { "The answer" };
    match &ask.answer {
        AskKind::Approval => None,
        AskKind::Choice { .. } => Some(format!("{whole} {}", goes(given.get(&(&ask.id, None))?))),
        AskKind::Form { fields } => {
            if let [only] = fields.as_slice() {
                return Some(format!(
                    "{whole} {}",
                    goes(given.get(&(&ask.id, Some(&only.name)))?)
                ));
            }
            // The boxes that go to the same apps are said together.
            let mut told: Vec<(&BTreeSet<String>, Vec<String>)> = Vec::new();
            for field in fields {
                let Some(apps) = given.get(&(&ask.id, Some(field.name.as_str()))) else {
                    continue;
                };
                let label = in_quotes(field.label.trim());
                match told.iter_mut().find(|(others, _)| *others == apps) {
                    Some((_, boxes)) => boxes.push(label),
                    None => told.push((apps, vec![label])),
                }
            }
            let written = if yours {
                "What you write in"
            } else {
                "What is written in"
            };
            let told: Vec<String> = told
                .into_iter()
                .map(|(apps, boxes)| format!("{written} {} {}", all_of_words(&boxes), goes(apps)))
                .collect();
            (!told.is_empty()).then(|| told.join(" "))
        }
    }
}

/// Which apps are handed which answers, by themselves or in what the AI or a file step
/// makes of them.
fn apps_given<'a>(
    definition: &'a Definition,
    trial: bool,
    catalogue: &ActionCatalogue,
) -> BTreeMap<AnswerIn<'a>, BTreeSet<String>> {
    let shown_only = if trial {
        only_shown_in_a_test_run(definition, catalogue)
    } else {
        BTreeSet::new()
    };
    let rows = definition.outline();
    let mut asked: BTreeMap<&StepId, &AskStep> = BTreeMap::new();
    let mut made_of: BTreeMap<&StepId, BTreeSet<AnswerIn<'a>>> = BTreeMap::new();
    let mut given: BTreeMap<AnswerIn<'a>, BTreeSet<String>> = BTreeMap::new();
    // A step only uses results of steps before it, so one pass finds all.
    for row in &rows {
        let step = match row.step {
            Step::Do(step) if !shown_only.contains(&step.id) => step,
            Step::AskMeFirst(ask) => {
                asked.entry(&ask.id).or_insert(ask);
                continue;
            }
            Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => continue,
        };
        let answers = answers_in(step, &asked, &made_of);
        if let Some(app) = app_of(step, catalogue) {
            for answer in &answers {
                given.entry(*answer).or_default().insert(app.clone());
            }
        }
        if says_what_it_was_given(step) {
            made_of.insert(&step.id, answers);
        }
    }
    given
}

fn answers_in<'a>(
    step: &'a DoStep,
    asked: &BTreeMap<&StepId, &'a AskStep>,
    made_of: &BTreeMap<&StepId, BTreeSet<AnswerIn<'a>>>,
) -> BTreeSet<AnswerIn<'a>> {
    let mut used = Vec::new();
    for input in step.inputs.values() {
        input_references(input, &mut used);
    }
    let mut answers = BTreeSet::new();
    for from in used {
        let Some(ask) = asked.get(&from.step) else {
            answers.extend(made_of.get(&from.step).into_iter().flatten().copied());
            continue;
        };
        match (&ask.answer, from.field.first()) {
            (_, Some(name)) if name == ANSWERED => {}
            (AskKind::Approval, _) => {}
            (AskKind::Choice { .. }, _) => {
                answers.insert((&ask.id, None));
            }
            (AskKind::Form { fields }, name) => answers.extend(
                fields
                    .iter()
                    .filter(|field| name.is_none_or(|name| field.name == *name))
                    .map(|field| (&ask.id, Some(field.name.as_str()))),
            ),
        }
    }
    answers
}

/// What `step` hands things to, when that is an app and not the AI: `Notion`.
fn app_of(step: &DoStep, catalogue: &ActionCatalogue) -> Option<String> {
    if BuiltinAction::named(&step.action).is_some()
        || !catalogue.facts(&step.action).leaves_computer
    {
        return None;
    }
    let app = catalogue.get(&step.action).and_then(app_with_address);
    Some(app.unwrap_or_else(|| in_quotes(step.action.as_str())))
}

/// Whether what `step` gives back has in it what it was given.
fn says_what_it_was_given(step: &DoStep) -> bool {
    match BuiltinAction::named(&step.action) {
        Some(
            BuiltinAction::AiAnswer
            | BuiltinAction::FilesCopy
            | BuiltinAction::FilesMove
            | BuiltinAction::FilesMakeFolder,
        ) => true,
        Some(
            BuiltinAction::AiYesNo
            | BuiltinAction::NotifyShow
            | BuiltinAction::ChatSay
            | BuiltinAction::NoteSave
            | BuiltinAction::NoteRemove
            | BuiltinAction::FilesList
            | BuiltinAction::FilesReadText
            | BuiltinAction::FilesRemoveCopy
            | BuiltinAction::FilesMoveBack,
        )
        | None => false,
    }
}

#[cfg(test)]
mod tests;
