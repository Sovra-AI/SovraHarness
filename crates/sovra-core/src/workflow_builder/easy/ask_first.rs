//! The question before a step that cannot be taken back, put there by Sovra.
//!
//! A step that changes something for good, and one that hands a connected app what an
//! earlier step read, runs only after a yes to a question directly before it. The checker
//! refuses it otherwise. A small AI forgets that question more often than not, and one
//! that is told to add it adds it in the wrong place. There is only one right place, so
//! Sovra puts it there: for its own actions and for those of an app in the same way.
//!
//! This never makes a workflow do more. It adds a question, or keeps one that a change
//! would have taken out, and the desk still checks the whole result.

use super::read::ASKED_FOR_MS;
use super::{narrow, slot_of};
use crate::workflows::{
    ActionCatalogue, AskKind, AskStep, Definition, DoStep, Edit, EffectClass, OnExpiry, Part,
    RefusalKind, SequenceRef, Step, StepId, Template, Who, apply_edits, as_edited, connected_words,
};

/// The most questions one change is given. More steps than this in one call is no change
/// a person would follow.
const MOST: usize = 32;

/// A question that Sovra put before a step, or kept there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedFirst {
    /// The question.
    pub question: StepId,
    /// The step that waits for a yes to it.
    pub before: StepId,
    /// The change would have taken it out.
    pub kept: bool,
}

/// Puts into `edits` the questions they need. Whatever else is wrong with them stays as
/// it is.
pub(super) fn ask_first(
    workflow: &Definition,
    edits: &mut Vec<Edit>,
    catalogue: &ActionCatalogue,
) -> Vec<AskedFirst> {
    let mut asked = Vec::new();
    while asked.len() < MOST {
        let Some(step) = needs_a_question(workflow, edits, catalogue) else {
            break;
        };
        let Some(one) = kept(workflow, edits, catalogue, &step)
            .or_else(|| added(workflow, edits, catalogue, &step))
        else {
            break;
        };
        asked.push(one);
    }
    asked
}

/// The step that is refused because no question stands before it.
fn needs_a_question(
    workflow: &Definition,
    edits: &[Edit],
    catalogue: &ActionCatalogue,
) -> Option<StepId> {
    let refusal = apply_edits(workflow, edits, catalogue).err()?;
    (refusal.kind == RefusalKind::NeedsAskFirst)
        .then(|| refusal.steps.into_iter().next())
        .flatten()
}

/// Leaves out the edit that takes the question before `step` away, when that is what is
/// wrong. The person's own words of the question stay as they are.
fn kept(
    workflow: &Definition,
    edits: &mut Vec<Edit>,
    catalogue: &ActionCatalogue,
    step: &StepId,
) -> Option<AskedFirst> {
    for (at, edit) in edits.iter().enumerate() {
        let Edit::RemoveStep { step: question } = edit else {
            continue;
        };
        if !matches!(workflow.find(question), Some(Step::AskMeFirst(_))) {
            continue;
        }
        let mut without = edits.clone();
        without.remove(at);
        let question = question.clone();
        // A place in a list is counted with everything before it done, so an edit that
        // comes later and names one would mean another place now.
        let is_last_of_its_kind = !edits[at..]
            .iter()
            .any(|edit| matches!(edit, Edit::AddStep { .. } | Edit::MoveStep { .. }));
        let fits = is_last_of_its_kind
            && as_edited(workflow, &without)
                .is_ok_and(|now| before(&now, step).is_some_and(|asks| asks.id == question));
        if fits && needs_a_question(workflow, &without, catalogue).as_ref() != Some(step) {
            *edits = without;
            return Some(AskedFirst {
                question,
                before: step.clone(),
                kept: true,
            });
        }
    }
    None
}

/// Puts a question directly before `step`. One that is there and lets the workflow go on
/// when nobody answers is made one that does not.
fn added(
    workflow: &Definition,
    edits: &mut Vec<Edit>,
    catalogue: &ActionCatalogue,
    step: &StepId,
) -> Option<AskedFirst> {
    let now = as_edited(workflow, edits).ok()?;
    let Some(Step::Do(does)) = now.find(step) else {
        return None;
    };
    if let Some(asks) = before(&now, step)
        && asks.answer == AskKind::Approval
        && asks.on_expiry == OnExpiry::Skip
    {
        let question = asks.id.clone();
        let stricter = AskStep {
            on_expiry: OnExpiry::Refuse,
            ..asks.clone()
        };
        edits.extend(narrow(
            &Step::AskMeFirst(asks.clone()),
            Step::AskMeFirst(stricter),
        ));
        return Some(AskedFirst {
            question,
            before: step.clone(),
            kept: false,
        });
    }
    // One that stood there and was left out of a list that was written again.
    let stood = before(workflow, step).filter(|asks| {
        let still_there = |part: &Part| match part {
            Part::Text(_) => true,
            Part::From(from) => now.find(&from.step).is_some(),
        };
        asks.answer == AskKind::Approval
            && asks.on_expiry != OnExpiry::Skip
            && now.find(&asks.id).is_none()
            && asks.question.0.iter().all(still_there)
    });
    let asks = stood.cloned().unwrap_or_else(|| AskStep {
        id: now.new_step_id("ask"),
        question: Template(vec![Part::Text(asks_for(does, catalogue))]),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: ASKED_FOR_MS,
        on_expiry: OnExpiry::Refuse,
    });
    let question = asks.id.clone();
    edits.push(Edit::AddStep {
        at: slot_of(&now.steps, &SequenceRef::Top, step)?,
        step: Step::AskMeFirst(asks),
    });
    Some(AskedFirst {
        question,
        before: step.clone(),
        kept: false,
    })
}

/// The question that stands directly before `step`.
fn before<'a>(workflow: &'a Definition, step: &StepId) -> Option<&'a AskStep> {
    let slot = slot_of(&workflow.steps, &SequenceRef::Top, step)?;
    let there = workflow
        .sequence(&slot.sequence)?
        .get(slot.index.checked_sub(1)?)?;
    match there {
        Step::AskMeFirst(asks) => Some(asks),
        Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
    }
}

/// The words of the question. What exactly happens after a yes is shown under it by the
/// run itself, with the values the step has by then.
fn asks_for(step: &DoStep, catalogue: &ActionCatalogue) -> String {
    let spec = catalogue.get(&step.action);
    match spec.and_then(|spec| Some((spec, connected_words(spec)?))) {
        Some((spec, (app, _))) if spec.class() == EffectClass::Reads => {
            format!("Shall Sovra give this to {app}?")
        }
        Some((_, (app, _))) => format!("Shall Sovra change this in {app}?"),
        None => "Shall Sovra go on with the next step?".to_owned(),
    }
}
