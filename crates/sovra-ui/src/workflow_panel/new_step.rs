//! A new step as the **+** in the picture adds it: the kinds a person picks
//! from, in plain words, and the step each one starts as.
//!
//! A new step holds only what a person could not be asked to accept unseen.
//! What it needs and nobody has said yet is left as a blank, which the checker
//! reports and the pane lists, so a half-made step is never mistaken for a
//! finished one. Whether the step may go where it was put is decided by the
//! checked edits (`sovra_core::workflows::apply_edits`), not here.

use std::collections::BTreeMap;

use sovra_core::workflows::{
    ActionCatalogue, ActionName, AskKind, AskStep, Comparison, Definition, DoStep, Edit, IfStep,
    Input, OnExpiry, Reference, SequenceRef, Slot, Step, StopStep, Template, WaitFor, WaitStep,
    Who,
};

/// How long a new **Wait** waits, and how long a new question waits for its
/// answer, until the person says otherwise.
pub(super) const NEW_WAIT_MS: u64 = 60_000;
pub(super) const NEW_ANSWER_MS: u64 = 3_600_000;
/// What a new **Stop** says until the person writes their own words.
const NEW_STOP_WORDS: &str = "This workflow stopped here";

/// The kinds of step a person can add, in the order the chooser shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepKind {
    Do,
    AskMeFirst,
    If,
    Wait,
    Stop,
}

impl StepKind {
    /// A stable name for the kind's button.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Do => "do",
            Self::AskMeFirst => "ask",
            Self::If => "if",
            Self::Wait => "wait",
            Self::Stop => "stop",
        }
    }
}

/// The steps whose results a step put at `slot` could look at, nearest last:
/// the steps before it in its own list, and before each **If** around it.
fn earlier<'a>(
    steps: &'a [Step],
    sequence: &SequenceRef,
    slot: &Slot,
    found: &mut Vec<&'a Step>,
) -> bool {
    if *sequence == slot.sequence {
        found.extend(steps.iter().take(slot.index));
        return true;
    }
    for (at, step) in steps.iter().enumerate() {
        let Step::If(inner) = step else {
            continue;
        };
        let mark = found.len();
        found.extend(&steps[..at]);
        let of = || inner.id.clone();
        if earlier(&inner.then, &SequenceRef::Then { of: of() }, slot, found)
            || earlier(
                &inner.otherwise,
                &SequenceRef::Otherwise { of: of() },
                slot,
                found,
            )
        {
            return true;
        }
        found.truncate(mark);
    }
    false
}

/// The nearest earlier step that gives something an **If** can look at.
fn nearest_result(definition: &Definition, slot: &Slot) -> Option<Reference> {
    let mut found = Vec::new();
    earlier(&definition.steps, &SequenceRef::Top, slot, &mut found);
    found.into_iter().rev().find_map(|step| match step {
        Step::Do(_) | Step::AskMeFirst(_) => Some(Reference {
            step: step.id().clone(),
            field: Vec::new(),
        }),
        Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
    })
}

/// Why a kind cannot be added at `slot`, in plain words, when it cannot.
pub(crate) fn cannot_add(
    definition: &Definition,
    kind: StepKind,
    slot: &Slot,
) -> Option<&'static str> {
    match kind {
        StepKind::If if nearest_result(definition, slot).is_none() => Some(
            "This looks at what an earlier step gave, and there is none before this place. Add \
             another step first.",
        ),
        StepKind::Do | StepKind::AskMeFirst | StepKind::If | StepKind::Wait | StepKind::Stop => {
            None
        }
    }
}

/// A new step of `kind` for the gap `slot`, named so that no other step has
/// its name. `action` is the action a **Do** uses and what a list calls it, and is
/// not read for any other kind. `None` when the kind cannot be added there ([`cannot_add`]) or
/// a **Do** was asked for with no action.
pub(crate) fn new_step(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    kind: StepKind,
    action: Option<(ActionName, &str)>,
    slot: &Slot,
) -> Option<Step> {
    Some(match kind {
        StepKind::Do => {
            let (name, title) = action?;
            // Everything the action must be given starts as a blank that
            // asks for it by the words a picker shows.
            let inputs: BTreeMap<String, Input> = catalogue
                .get(&name)
                .into_iter()
                .flat_map(|spec| spec.inputs.iter())
                .filter(|(_, input)| input.required)
                .map(|(input, spec)| {
                    let ask = if spec.label.trim().is_empty() {
                        format!("What is the {input}?")
                    } else {
                        format!("{}?", spec.label.trim())
                    };
                    (input.clone(), Input::Blank { ask })
                })
                .collect();
            Step::Do(DoStep {
                id: definition.new_step_id(title),
                action: name,
                connection: None,
                inputs,
            })
        }
        StepKind::AskMeFirst => Step::AskMeFirst(AskStep {
            id: definition.new_step_id("ask"),
            // No question yet: the checker says so until one is written.
            question: Template::plain(""),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            expires_after_ms: NEW_ANSWER_MS,
            on_expiry: OnExpiry::Refuse,
        }),
        StepKind::If => Step::If(IfStep {
            id: definition.new_step_id("if"),
            left: nearest_result(definition, slot)?,
            test: Comparison::IsEmpty,
            then: Vec::new(),
            otherwise: Vec::new(),
        }),
        StepKind::Wait => Step::Wait(WaitStep {
            id: definition.new_step_id("wait"),
            wait: WaitFor::Duration { ms: NEW_WAIT_MS },
        }),
        StepKind::Stop => Step::Stop(StopStep {
            id: definition.new_step_id("stop"),
            message: Template::plain(NEW_STOP_WORDS),
        }),
    })
}

/// The changes that make an empty workflow the same as `of`, for a copy of it.
/// Every step keeps the name it has: names are a workflow's own.
pub(crate) fn what_makes(of: &Definition) -> Vec<Edit> {
    let empty = Definition::draft(of.id.clone(), "");
    let mut edits: Vec<Edit> = of
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| Edit::AddStep {
            at: Slot::new(SequenceRef::Top, index),
            step: step.clone(),
        })
        .collect();
    if of.when != empty.when {
        edits.push(Edit::SetWhen { when: of.when });
    }
    if of.limits != empty.limits {
        edits.push(Edit::SetLimits { limits: of.limits });
    }
    let (labels, notes) = (&of.editor.labels, &of.editor.notes);
    edits.extend(labels.iter().map(|(step, label)| Edit::SetLabel {
        step: step.clone(),
        label: label.clone(),
    }));
    edits.extend(notes.iter().map(|(step, note)| Edit::SetNote {
        step: step.clone(),
        note: note.clone(),
    }));
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::workflows::{
        Edit, PickableAction, WorkflowId, apply_edits, builtin_actions, pickable_actions,
    };

    fn top(index: usize) -> Slot {
        Slot::new(SequenceRef::Top, index)
    }

    fn add(
        definition: &Definition,
        kind: StepKind,
        action: Option<PickableAction>,
        slot: &Slot,
    ) -> Definition {
        let catalogue = builtin_actions();
        let action = action.map(|pick| (pick.action.action_name(), pick.title));
        let step = new_step(definition, &catalogue, kind, action, slot)
            .unwrap_or_else(|| panic!("{kind:?} can be added at {slot:?}"));
        apply_edits(
            definition,
            &[Edit::AddStep {
                at: slot.clone(),
                step,
            }],
            &catalogue,
        )
        .unwrap_or_else(|refusal| panic!("{kind:?} was refused: {}", refusal.reason))
        .definition
    }

    #[test]
    fn every_kind_and_every_action_is_accepted_into_an_empty_workflow() {
        let draft = Definition::draft(WorkflowId::from("w"), "Mine");
        for kind in [StepKind::AskMeFirst, StepKind::Wait, StepKind::Stop] {
            assert_eq!(cannot_add(&draft, kind, &top(0)), None);
            let made = add(&draft, kind, None, &top(0));
            assert_eq!(made.steps.len(), 1, "{kind:?}");
        }
        for action in pickable_actions() {
            let made = add(&draft, StepKind::Do, Some(action), &top(0));
            let Step::Do(step) = &made.steps[0] else {
                panic!("{} did not add a Do", action.title);
            };
            // Whatever it must be given is a blank that asks a question.
            for (name, input) in &step.inputs {
                assert!(
                    matches!(input, Input::Blank { ask } if ask.ends_with('?')),
                    "{} / {name}: {input:?}",
                    action.title
                );
            }
        }
        // A Do with no action picked is not a step.
        assert!(new_step(&draft, &builtin_actions(), StepKind::Do, None, &top(0)).is_none());
    }

    #[test]
    fn a_wait_and_a_stop_leave_nothing_to_fill_in() {
        // Added from the picture alone, these two make a workflow that can be
        // turned on without opening either step.
        let draft = Definition::draft(WorkflowId::from("w"), "Mine");
        let made = add(&draft, StepKind::Wait, None, &top(0));
        let made = add(&made, StepKind::Stop, None, &top(1));
        let report = sovra_core::workflows::check(&made, &builtin_actions());
        assert!(report.is_ready(), "{:?}", report.findings);
    }

    #[test]
    fn an_if_looks_at_the_nearest_step_before_it_and_needs_one() {
        let draft = Definition::draft(WorkflowId::from("w"), "Mine");
        assert!(cannot_add(&draft, StepKind::If, &top(0)).is_some());
        assert!(new_step(&draft, &builtin_actions(), StepKind::If, None, &top(0)).is_none());

        let list = pickable_actions()
            .into_iter()
            .find(|action| action.title == "List the files in a folder")
            .expect("the built-in list action");
        let one = add(&draft, StepKind::Do, Some(list), &top(0));
        let listed = one.steps[0].id().clone();
        // Before that step there is still nothing to look at.
        assert!(cannot_add(&one, StepKind::If, &top(0)).is_some());
        assert_eq!(cannot_add(&one, StepKind::If, &top(1)), None);
        let two = add(&one, StepKind::If, None, &top(1));
        let Step::If(branch) = &two.steps[1] else {
            panic!("an If was added");
        };
        assert_eq!(branch.left.step, listed);

        // Inside that If, a second If still sees the step before the first.
        let inside = Slot::new(
            SequenceRef::Otherwise {
                of: branch.id.clone(),
            },
            0,
        );
        assert_eq!(cannot_add(&two, StepKind::If, &inside), None);
        let three = add(&two, StepKind::If, None, &inside);
        let Step::If(outer) = &three.steps[1] else {
            panic!("the first If is still there");
        };
        let Step::If(inner) = &outer.otherwise[0] else {
            panic!("the second If is inside the first");
        };
        assert_eq!(inner.left.step, listed);
        assert_ne!(inner.id, outer.id, "a new step never takes a name in use");
    }
}
