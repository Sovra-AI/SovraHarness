//! Where a person goes to put right what the checker found.
//!
//! A finding says what is wrong and often what to do about it: "Give the
//! workflow more time", "Add one directly before step 2". This says which part
//! of the pane that is done in, so that the line has a button that opens it.
//! It reads the kind of a finding and the steps it names, never its words.

use sovra_core::workflows::{
    ActionCatalogue, AskKind, AskStep, Definition, Edit, Finding, FindingKind, MAX_WAIT_MS,
    OnExpiry, SequenceRef, Severity, Slot, Step, StepId, Template, WaitFor, Who, apply_edits,
};

use sovra_core::{LocalZone, Timestamp};

use super::EditorSubject;
use super::new_step::NEW_ANSWER_MS;

/// One part of the pane a finding is put right in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Fix {
    /// It is done in this part of the step editor.
    Open(EditorSubject),
    /// The workflow needs another name.
    Rename,
    /// A run has to be able to wait until the date `step` waits for.
    MoreTime { step: StepId, run_time_ms: u64 },
}

/// The time it is. Whether a run can still reach a date depends on it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Clock<'a> {
    pub(super) now: Timestamp,
    pub(super) zone: &'a LocalZone,
}

impl Fix {
    /// Every part `finding` about `definition` can be put right in, the
    /// likeliest first. Empty when no part of the pane does it.
    pub(super) fn all(finding: &Finding, definition: &Definition, clock: Clock<'_>) -> Vec<Self> {
        let step = || {
            finding
                .step
                .clone()
                .filter(|step| definition.find(step).is_some())
                .map(|step| Self::Open(EditorSubject::Step(step)))
        };
        let limits = Some(Self::Open(EditorSubject::Limits));
        let one = match finding.kind {
            // "Raise the limit, or remove the step."
            FindingKind::Limits => return limits.into_iter().chain(step()).collect(),
            // "Give the workflow more time, or the step less." A wait that no
            // workflow may have is put right in its step alone.
            FindingKind::Waiting => {
                let own = finding.step.as_ref().and_then(|step| definition.find(step));
                let runs_out = own.is_none_or(|step| {
                    let longest = longest_wait_ms(step);
                    longest > definition.limits.run_time_ms && longest <= MAX_WAIT_MS
                });
                // One press where the date is out of reach.
                let more = finding.step.as_ref().and_then(|step| {
                    let run_time_ms = definition.time_to_reach(step, clock.now, clock.zone)?;
                    Some(Self::MoreTime {
                        step: step.clone(),
                        run_time_ms,
                    })
                });
                return more
                    .into_iter()
                    .chain(limits.into_iter().filter(|_| runs_out))
                    .chain(step())
                    .collect();
            }
            // "Start it less often, or raise the limit." One that cannot be
            // used at all is put right in When alone.
            FindingKind::StartTime => {
                let warns = finding.severity == Severity::Warning;
                return [Self::Open(EditorSubject::When)]
                    .into_iter()
                    .chain(limits.filter(|_| warns))
                    .collect();
            }
            FindingKind::NoSteps => Some(Self::Open(EditorSubject::NewStep(Slot::new(
                SequenceRef::Top,
                0,
            )))),
            FindingKind::NeedsAskFirst | FindingKind::CarriesOut => finding
                .step
                .as_ref()
                .and_then(|step| question_before(definition, step)),
            // The step that cannot be put back is the one to move.
            FindingKind::AfterFinal => finding
                .other
                .clone()
                .filter(|step| definition.find(step).is_some())
                .map(|step| Self::Open(EditorSubject::Step(step)))
                .or_else(step),
            // The same kind covers the description and the short name, which
            // nothing in the pane changes.
            FindingKind::Names => definition.title.trim().is_empty().then_some(Self::Rename),
            FindingKind::Format | FindingKind::TooManySteps => None,
            FindingKind::TooDeep
            | FindingKind::StepName
            | FindingKind::UnknownAction
            | FindingKind::NotAllowed
            | FindingKind::UndoOnlyAction
            | FindingKind::UndeclaredClass
            | FindingKind::Connection
            | FindingKind::Input
            | FindingKind::PlaceFromEarlierStep
            | FindingKind::Blank
            | FindingKind::Reference
            | FindingKind::Comparison
            | FindingKind::Question
            | FindingKind::SecretLooking
            | FindingKind::HiddenCharacters
            | FindingKind::LineBreak
            | FindingKind::UsesOwnApproval
            | FindingKind::NeverRuns
            | FindingKind::EmptyIf => step(),
        };
        one.into_iter().collect()
    }

    /// The words on the button.
    pub(super) fn words(&self, definition: &Definition) -> String {
        let number = |step: &StepId| definition.numbers().remove(step);
        match self {
            Self::Rename => "Rename it".to_owned(),
            Self::MoreTime { run_time_ms, .. } => match run_time_ms.div_ceil(86_400_000) {
                1 => "Give a run 1 day".to_owned(),
                days => format!("Give a run {days} days"),
            },
            Self::Open(EditorSubject::When) => "Open When".to_owned(),
            Self::Open(EditorSubject::Limits) => "Open its limits".to_owned(),
            Self::Open(EditorSubject::Step(step)) => match number(step) {
                Some(number) => format!("Open step {number}"),
                None => "Open the step".to_owned(),
            },
            Self::Open(EditorSubject::NewStep(slot)) => {
                let before = definition
                    .sequence(&slot.sequence)
                    .and_then(|steps| steps.get(slot.index))
                    .and_then(|step| number(step.id()));
                match before {
                    Some(number) => format!("Add a step before step {number}"),
                    None => "Add a step".to_owned(),
                }
            }
        }
    }
}

/// Where the question a step needs before it is put right: in the question
/// that stands there, when it asks yes or no and only does the wrong thing
/// when nobody answers, and in a new step before it otherwise.
fn question_before(definition: &Definition, step: &StepId) -> Option<Fix> {
    let slot = slot_before(definition, step)?;
    let before = slot
        .index
        .checked_sub(1)
        .and_then(|at| definition.sequence(&slot.sequence)?.get(at));
    let there = before.and_then(|before| match before {
        Step::AskMeFirst(asked) => (matches!(asked.answer, AskKind::Approval)
            && matches!(asked.on_expiry, OnExpiry::Skip))
        .then(|| asked.id.clone()),
        Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
    });
    Some(Fix::Open(match there {
        Some(question) => EditorSubject::Step(question),
        None => EditorSubject::NewStep(slot),
    }))
}

/// What a question that Sovra puts before a step asks.
pub(super) const GO_AHEAD: &str = "Go ahead with the next step?";

/// The change that was `refused` because `step` needs a yes-or-no question
/// directly before it, with that question in front, as one change. `None`
/// when that would be refused as well, or when a question stands there
/// already and is the one to put right.
pub(super) fn with_a_question(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    step: &StepId,
    refused: &[Edit],
) -> Option<Vec<Edit>> {
    // A step that is being added is in no list yet: the gap is its own.
    let new = refused
        .iter()
        .position(|edit| matches!(edit, Edit::AddStep { step: new, .. } if new.id() == step));
    let mut edits = refused.to_vec();
    let slot = if let Some(at) = new
        && let Some(Edit::AddStep { at: place, .. }) = edits.get_mut(at)
    {
        let own = place.clone();
        place.index += 1;
        own
    } else {
        slot_before(definition, step)?
    };
    let before = slot
        .index
        .checked_sub(1)
        .and_then(|at| definition.sequence(&slot.sequence)?.get(at));
    if matches!(before, Some(Step::AskMeFirst(_))) {
        return None;
    }
    edits.insert(
        0,
        Edit::AddStep {
            at: slot,
            step: Step::AskMeFirst(AskStep {
                id: definition.new_step_id("ask"),
                question: Template::plain(GO_AHEAD),
                answer: AskKind::Approval,
                who: vec![Who::Me],
                // Never longer than a run may take: that would be one more
                // thing to put right.
                expires_after_ms: NEW_ANSWER_MS.min(definition.limits.run_time_ms),
                on_expiry: OnExpiry::Refuse,
            }),
        },
    );
    apply_edits(definition, &edits, catalogue)
        .is_ok()
        .then_some(edits)
}

/// The longest `step` can wait, for its time or for an answer.
fn longest_wait_ms(step: &Step) -> u64 {
    match step {
        Step::Wait(wait) => match wait.wait {
            WaitFor::Duration { ms } => ms,
            WaitFor::Until { at_most_ms, .. } => at_most_ms,
        },
        Step::AskMeFirst(asked) => match &asked.on_expiry {
            OnExpiry::Refuse | OnExpiry::Skip => asked.expires_after_ms,
            OnExpiry::AskSomeoneElse {
                expires_after_ms, ..
            } => asked.expires_after_ms.saturating_add(*expires_after_ms),
        },
        Step::Do(_) | Step::If(_) | Step::Stop(_) => 0,
    }
}

/// The gap directly before `step`.
fn slot_before(definition: &Definition, step: &StepId) -> Option<Slot> {
    let lists =
        std::iter::once(SequenceRef::Top).chain(definition.outline().into_iter().flat_map(|row| {
            let of = row.step.id().clone();
            match row.step {
                Step::If(_) => vec![
                    SequenceRef::Then { of: of.clone() },
                    SequenceRef::Otherwise { of },
                ],
                Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => Vec::new(),
            }
        }));
    for list in lists {
        let at = definition
            .sequence(&list)
            .and_then(|steps| steps.iter().position(|one| one.id() == step));
        if let Some(at) = at {
            return Some(Slot::new(list, at));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::{
        BuiltinAction, Comparison, DoStep, IfStep, Input, Reference, Report, Value, WaitStep,
        WorkflowId, builtin_actions, check,
    };

    use super::*;

    fn wait(id: &str) -> Step {
        Step::Wait(WaitStep {
            id: StepId::from(id),
            wait: WaitFor::Duration { ms: 60_000 },
        })
    }

    fn ask(id: &str, answer: AskKind, on_expiry: OnExpiry) -> Step {
        Step::AskMeFirst(AskStep {
            id: StepId::from(id),
            question: Template::plain("Go on?"),
            answer,
            who: vec![Who::Me],
            expires_after_ms: 60_000,
            on_expiry,
        })
    }

    /// A move that takes the place of a file, which cannot be put back.
    fn replace(id: &str) -> Step {
        let text = |words: &str| Input::Value(Value::text(words));
        Step::Do(DoStep {
            id: StepId::from(id),
            action: BuiltinAction::FilesMove.action_name(),
            connection: None,
            inputs: [
                ("file", text("a.pdf")),
                ("from", text("/home/sam/Inbox")),
                ("into", text("/home/sam/Paid")),
                ("replace", Input::Value(Value::YesNo(true))),
            ]
            .into_iter()
            .map(|(name, input)| (name.to_owned(), input))
            .collect(),
        })
    }

    fn list(id: &str) -> Step {
        Step::Do(DoStep {
            id: StepId::from(id),
            action: BuiltinAction::FilesList.action_name(),
            connection: None,
            inputs: std::iter::once((
                "folder".to_owned(),
                Input::Value(Value::text("/home/sam/Inbox")),
            ))
            .collect(),
        })
    }

    fn clock() -> Clock<'static> {
        static ZONE: std::sync::LazyLock<LocalZone> = std::sync::LazyLock::new(LocalZone::utc);
        Clock {
            now: Timestamp(1_000),
            zone: &ZONE,
        }
    }

    fn workflow(steps: Vec<Step>) -> (Definition, Report) {
        let mut definition = Definition::draft(WorkflowId::from("w"), "Mine");
        definition.limits.run_time_ms = 3_600_000;
        definition.steps = steps;
        let report = check(&definition, &builtin_actions());
        (definition, report)
    }

    /// Where the finding of this kind the checker itself makes leads.
    fn leads(
        (definition, report): &(Definition, Report),
        kind: FindingKind,
        step: Option<&str>,
    ) -> Vec<(Fix, String)> {
        let step = step.map(StepId::from);
        let found = report
            .findings
            .iter()
            .find(|finding| finding.kind == kind && finding.step == step)
            .unwrap_or_else(|| panic!("{kind:?} is found: {:?}", report.findings));
        Fix::all(found, definition, clock())
            .into_iter()
            .map(|fix| {
                let words = fix.words(definition);
                (fix, words)
            })
            .collect()
    }

    fn at(sequence: SequenceRef, index: usize) -> Fix {
        Fix::Open(EditorSubject::NewStep(Slot::new(sequence, index)))
    }

    fn open(step: &str) -> Fix {
        Fix::Open(EditorSubject::Step(StepId::from(step)))
    }

    #[test]
    fn a_wait_longer_than_a_run_may_take_leads_to_the_limits_and_to_the_wait() {
        let hours = |hours: u64| WaitFor::Duration {
            ms: hours * 3_600_000,
        };
        let long = |id: &str, wait| {
            Step::Wait(WaitStep {
                id: StepId::from(id),
                wait,
            })
        };
        let limits = || {
            (
                Fix::Open(EditorSubject::Limits),
                "Open its limits".to_owned(),
            )
        };
        assert_eq!(
            leads(
                &workflow(vec![long("pause", hours(2))]),
                FindingKind::Waiting,
                Some("pause")
            ),
            [limits(), (open("pause"), "Open step 1".to_owned())]
        );
        // No limit of the workflow lets a step wait as long as this.
        assert_eq!(
            leads(
                &workflow(vec![long("pause", hours(24 * 60))]),
                FindingKind::Waiting,
                Some("pause")
            ),
            [(open("pause"), "Open step 1".to_owned())]
        );
        // Each wait fits, and all of them together do not: no one step is it.
        let minutes = |minutes: u64| WaitFor::Duration {
            ms: minutes * 60_000,
        };
        assert_eq!(
            leads(
                &workflow(vec![long("one", minutes(40)), long("two", minutes(40))]),
                FindingKind::Waiting,
                None
            ),
            [limits()]
        );
    }

    #[test]
    fn an_empty_workflow_leads_to_its_first_step() {
        assert_eq!(
            leads(&workflow(Vec::new()), FindingKind::NoSteps, None),
            [(at(SequenceRef::Top, 0), "Add a step".to_owned())]
        );
    }

    #[test]
    fn a_step_that_needs_a_question_leads_to_where_one_goes_wherever_the_step_is() {
        let inner = Step::If(IfStep {
            id: StepId::from("which"),
            left: Reference::new("look", ["count"]),
            test: Comparison::IsEmpty,
            then: vec![wait("pause"), replace("inner")],
            otherwise: Vec::new(),
        });
        let made = workflow(vec![list("look"), replace("outer"), inner]);
        let then = SequenceRef::Then {
            of: StepId::from("which"),
        };
        for (step, fix, words) in [
            ("outer", at(SequenceRef::Top, 1), "Add a step before step 2"),
            ("inner", at(then, 1), "Add a step before step 3.2"),
        ] {
            assert_eq!(
                leads(&made, FindingKind::NeedsAskFirst, Some(step)),
                [(fix, words.to_owned())]
            );
        }
    }

    #[test]
    fn a_question_that_does_the_wrong_thing_is_opened_and_one_of_another_kind_is_not() {
        // It asks yes or no and goes on when nobody answers: that is changed
        // in the question itself.
        let silent = workflow(vec![
            ask("sure", AskKind::Approval, OnExpiry::Skip),
            replace("move"),
        ]);
        assert_eq!(
            leads(&silent, FindingKind::NeedsAskFirst, Some("move")),
            [(open("sure"), "Open step 1".to_owned())]
        );
        // It asks for a choice, which is no yes: another question is needed.
        let options = vec!["One".to_owned(), "Two".to_owned()];
        let choice = workflow(vec![
            ask("sure", AskKind::Choice { options }, OnExpiry::Refuse),
            replace("move"),
        ]);
        assert_eq!(
            leads(&choice, FindingKind::NeedsAskFirst, Some("move")),
            [(
                at(SequenceRef::Top, 1),
                "Add a step before step 2".to_owned()
            )]
        );
    }

    #[test]
    fn a_finding_between_two_steps_leads_to_the_one_to_move() {
        let made = workflow(vec![
            ask("sure", AskKind::Approval, OnExpiry::Refuse),
            replace("move"),
            ask("again", AskKind::Approval, OnExpiry::Refuse),
            replace("last"),
        ]);
        let found = made
            .1
            .findings
            .iter()
            .find(|finding| finding.kind == FindingKind::AfterFinal)
            .expect("something comes after a step that cannot be put back");
        assert_eq!(Fix::all(found, &made.0, clock()), [open("move")]);
    }

    #[test]
    fn a_step_that_is_gone_leads_nowhere() {
        let (definition, _) = workflow(vec![wait("pause")]);
        let (_, before) = workflow(vec![replace("gone")]);
        assert_ne!(before.findings, []);
        for finding in &before.findings {
            assert_eq!(Fix::all(finding, &definition, clock()), [], "{finding:?}");
        }
    }
}
