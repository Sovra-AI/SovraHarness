//! A workflow, and the list of workflows, as the helper reads them.
//!
//! Everything is bounded, so one large workflow cannot flood a model's
//! context: what does not fit is counted, with how to ask for it. And every
//! word that came out of a workflow sits under `quoted`, apart from what
//! Sovra itself says about the workflow, so text a person or a file wrote
//! cannot pass for an instruction.

use serde_json::{Value as Json, json};

use super::{
    EasyWorkflow, MAX_BLANKS_SHOWN, MAX_FINDINGS_SHOWN, MAX_LINE_CHARS, MAX_LINES_SHOWN,
    MAX_SAVED_FORM_BYTES, MAX_WORKFLOWS_LISTED, QUOTED_NOTICE,
};
use crate::connected_text::clip_text;
use crate::text_search::Needle;
use crate::workflow_desk::{NextStep, WorkflowRow, WorkflowView};
use crate::workflows::{
    Comparison, Definition, EditorOnly, Input, MAX_READ_DEPTH, Severity, Step, StepId, When,
    in_quotes, that_fit,
};

/// Which part of a workflow is asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadAsk<'a> {
    /// How many lines of the step list to leave out from the top, when an
    /// earlier reading said there were more.
    pub skip: usize,
    /// One step that is wanted by itself.
    pub step: Option<&'a StepId>,
    /// Whether steps are given as Sovra saves them, for the few parts of a
    /// step that have no easy form.
    pub saved: bool,
}

fn clipped(text: &str) -> String {
    clip_text(text, MAX_LINE_CHARS)
}

/// The person's workflows as a list: at most [`MAX_WORKFLOWS_LISTED`], with
/// the rest counted. `find` keeps the ones whose name holds it.
pub fn listing(rows: &[WorkflowRow], find: Option<&str>) -> Json {
    let wanted = Needle::new(find.unwrap_or_default());
    let matching: Vec<&WorkflowRow> = rows
        .iter()
        .filter(|row| wanted.found_in(&row.shown_as))
        .collect();
    let listed: Vec<Json> = matching
        .iter()
        .take(MAX_WORKFLOWS_LISTED)
        .map(|row| {
            let mut entry = json!({
                "workflow": row.id.as_str(),
                "on": row.on,
                "ready_to_turn_on": row.problem.is_none()
                    && !row.proposal_waiting
                    && row.next.is_none_or(|next| next == NextStep::TurnOn),
                "change_waiting_for_person": row.proposal_waiting,
                "changed_since_turned_on": row.changes_not_in_use,
                "quoted": { "name": clipped(&row.shown_as) },
            });
            if let Some(problem) = &row.problem {
                entry["cannot_be_opened"] = json!(clipped(problem));
            }
            entry
        })
        .collect();
    let mut told = json!({
        "workflows": listed,
        "count": matching.len(),
        "notice": QUOTED_NOTICE,
    });
    let more = matching.len().saturating_sub(MAX_WORKFLOWS_LISTED);
    if more > 0 {
        told["more"] = json!(format!(
            "and {more} more; ask for workflow_list with \"find\" set to a word from the name."
        ));
    }
    told
}

/// Beside the changes that wait. Without it a model takes them for something
/// in its way, and refuses whatever else it is asked for.
const ABOUT_WAITING: &str = "You suggested these earlier. The person accepts or declines them \
     beside the chat about this workflow. Until then the workflow cannot be turned on, and that \
     is all: they stop no other change. Make what the person asks for now.";

/// Where a workflow stands, in a sentence the helper can pass on.
fn standing(view: &WorkflowView) -> &'static str {
    match (view.on, view.in_use.is_some()) {
        (true, _) if view.changes_not_in_use => {
            "This workflow is on. It has changes that are not in use yet: only the person can \
             put them into use, on the Workflows page."
        }
        (true, _) => "This workflow is on.",
        (false, _) if view.definition.when == When::ByHand => {
            "This workflow starts when the person presses Run. Do not call it on or off."
        }
        (false, true) => {
            "This workflow is off. It has been on before. Only the person can turn it on, on \
             the Workflows page."
        }
        (false, false) => {
            "This workflow is a draft: it is off and has never been turned on, so it does \
             nothing yet. Only the person can turn it on, on the Workflows page, after reading \
             what it can do."
        }
    }
}

/// The workflow without what only the picture uses, as it is saved.
fn saved_form(definition: &Definition) -> Option<Json> {
    let meaning = Definition {
        editor: EditorOnly::default(),
        ..definition.clone()
    };
    serde_json::to_value(&meaning).ok()
}

fn is_blank(input: &Input) -> Option<&str> {
    match input {
        Input::Blank { ask } => Some(ask),
        Input::Value(_) | Input::From(_) | Input::Template(_) => None,
    }
}

/// Every blank in the workflow, in reading order: the step, the input, and
/// the question to put to the person.
fn blanks(definition: &Definition) -> Vec<Json> {
    let mut found = Vec::new();
    for row in definition.outline() {
        let entry = |input: &str, ask: &str| {
            json!({
                "step_number": row.number,
                "step": row.step.id().as_str(),
                "input": input,
                "question": clipped(ask),
            })
        };
        match row.step {
            Step::Do(step) => {
                for (name, input) in &step.inputs {
                    if let Some(ask) = is_blank(input) {
                        found.push(entry(name, ask));
                    }
                }
            }
            Step::If(step) => {
                let compared = match &step.test {
                    Comparison::Equals { value }
                    | Comparison::Contains { value }
                    | Comparison::IsMoreThan { value } => is_blank(value),
                    Comparison::IsEmpty | Comparison::IsOneOf { .. } => None,
                };
                if let Some(ask) = compared {
                    found.push(entry("value", ask));
                }
            }
            Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => {}
        }
    }
    found
}

/// The ids of the steps directly under an **If**, for asking about each.
fn inside(step: &Step) -> Vec<&str> {
    match step {
        Step::If(found) => found
            .then
            .iter()
            .chain(&found.otherwise)
            .map(|inner| inner.id().as_str())
            .collect(),
        Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => Vec::new(),
    }
}

/// One workflow as the helper reads it.
///
/// - `quoted.steps` is the numbered sentences a person sees, at most
///   [`MAX_LINES_SHOWN`] from `ask.skip`, each beside its step's id.
/// - `quoted.easy_form` is the workflow as a call writes one, when `easy` is
///   given and no larger than [`MAX_SAVED_FORM_BYTES`]. A larger one is read a
///   step at a time with `ask.step`. With `ask.saved` it is `quoted.saved_form`
///   instead, exactly as it is saved.
/// - `quoted.still_blank` and `quoted.findings` are bounded the same way.
/// - What Sovra says about the workflow is outside `quoted`: whether it is
///   on, whether it has ever been, whether it could be turned on, and how
///   many changes wait for the person.
pub fn reading(view: &WorkflowView, easy: Option<&EasyWorkflow>, ask: &ReadAsk<'_>) -> Json {
    let definition = &view.definition;
    let numbers = definition.numbers();
    let mut more: Vec<String> = Vec::new();

    let lines: Vec<Json> = view
        .sentences
        .iter()
        .skip(ask.skip)
        .take(MAX_LINES_SHOWN)
        .map(|sentence| match &sentence.step {
            Some(step) => json!({ "step": step.as_str(), "line": clipped(&sentence.to_string()) }),
            None => json!({ "line": clipped(&sentence.to_string()) }),
        })
        .collect();
    let shown_to = ask.skip.saturating_add(lines.len());
    let left = view.sentences.len().saturating_sub(shown_to);
    if left > 0 {
        more.push(format!(
            "and {left} more lines of steps; ask for workflow_read with \"skip\" set to \
             {shown_to}."
        ));
    }

    let all_blanks = blanks(definition);
    let blank_count = all_blanks.len();
    if blank_count > MAX_BLANKS_SHOWN {
        more.push(format!(
            "and {} more blanks; fill in the ones listed, then read the workflow again.",
            blank_count - MAX_BLANKS_SHOWN
        ));
    }

    let finding_count = view.report.findings.len();
    let findings: Vec<Json> = that_fit(&view.report.findings, MAX_FINDINGS_SHOWN)
        .into_iter()
        .map(|finding| {
            let number = |step: &Option<StepId>| {
                step.as_ref()
                    .and_then(|step| numbers.get(step))
                    .map(String::as_str)
            };
            json!({
                "step_number": number(&finding.step),
                "step": finding.step.as_ref().map(StepId::as_str),
                "other_step": finding.other.as_ref().map(StepId::as_str),
                "kind": finding.kind,
                "stops_it_being_turned_on": finding.severity == Severity::Error,
                "says": clipped(&finding.message),
            })
        })
        .collect();
    if finding_count > MAX_FINDINGS_SHOWN {
        more.push(format!(
            "and {} more findings; fix the ones listed, then read the workflow again.",
            finding_count - MAX_FINDINGS_SHOWN
        ));
    }

    let mut quoted = json!({
        "name": clipped(&definition.title),
        "description": clipped(&definition.description),
        "steps": lines,
        "still_blank": all_blanks.into_iter().take(MAX_BLANKS_SHOWN).collect::<Vec<_>>(),
        "findings": findings,
        // The checker's sentences name steps and repeat a blank's question,
        // so they are the workflow's words as much as Sovra's.
        "cannot_be_turned_on_because": view
            .turn_on_blockers
            .iter()
            .map(|reason| clipped(&reason.text))
            .collect::<Vec<_>>(),
    });

    // Whoever has just written the steps knows them.
    let (name, whole) = if ask.saved {
        ("saved_form", saved_form(definition))
    } else {
        ("easy_form", easy.map(|easy| json!(easy)))
    };
    match whole {
        Some(whole) if whole.to_string().len() <= MAX_SAVED_FORM_BYTES => quoted[name] = whole,
        Some(_) => more.push(
            "The workflow is too large to give whole. Ask for one step at a time: workflow_read \
             with \"step\" set to the step's id."
                .to_owned(),
        ),
        None => {}
    }

    if let Some(wanted) = ask.step {
        let one = |step: &Step| {
            if ask.saved {
                serde_json::to_value(step).ok()
            } else {
                easy?.step(wanted.as_str()).cloned()
            }
        };
        match definition.find(wanted) {
            None => more.push(format!(
                "There is no step called {} in this workflow.",
                in_quotes(&clipped(wanted.as_str()))
            )),
            Some(step) => match one(step) {
                Some(step) if step.to_string().len() <= MAX_SAVED_FORM_BYTES => {
                    quoted["step_asked_for"] = step;
                }
                Some(_) | None => {
                    let ids: Vec<String> = inside(step)
                        .into_iter()
                        .take(MAX_READ_DEPTH)
                        .map(in_quotes)
                        .collect();
                    more.push(format!(
                        "That step is too large to give whole. Ask for the steps under it one \
                         at a time: {}.",
                        ids.join(", ")
                    ));
                }
            },
        }
    }

    let waiting: Vec<Json> = view
        .proposals
        .iter()
        .map(|proposal| {
            let words: Vec<String> = proposal
                .widens
                .iter()
                .take(MAX_FINDINGS_SHOWN)
                .map(|widening| clipped(&widening.words))
                .collect();
            json!({ "would_newly_let_it": words })
        })
        .collect();

    let mut told = json!({
        "workflow": view.id.as_str(),
        "on": view.on,
        "ever_turned_on": view.in_use.is_some(),
        "standing": standing(view),
        "ready_to_turn_on": view.turn_on_blockers.is_empty(),
        "blanks": blank_count,
        "changes_waiting_for_person": view.proposals.len(),
        "quoted": quoted,
        "notice": QUOTED_NOTICE,
    });
    if !waiting.is_empty() {
        told["quoted"]["waiting_for_person"] = json!(waiting);
        told["about_waiting_changes"] = json!(ABOUT_WAITING);
    }
    if !more.is_empty() {
        told["more"] = json!(more);
    }
    told
}
