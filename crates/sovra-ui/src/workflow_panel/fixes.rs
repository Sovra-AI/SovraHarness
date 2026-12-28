//! Where a person goes to put right what the checker found.
//!
//! A finding says what is wrong and often what to do about it: "Give the
//! workflow more time", "Add one directly before step 2". This says which part
//! of the pane that is done in, so that the line has a button that opens it.
//! It reads the kind of a finding and the steps it names, never its words.

use sovra_core::mcp::{KnownApp, McpCommand, ToolKind, ToolStanding};
use sovra_core::workflows::{
    ActionName, AskKind, AskStep, Definition, Edit, Finding, FindingKind, MAX_WAIT_MS, OnExpiry,
    SequenceRef, Severity, Slot, Step, StepId, Template, WaitFor, Who, apply_edits, connected_tool,
};
use sovra_core::{LocalZone, Timestamp};

use super::EditorSubject;
use super::apps::{WorkflowApps, known_app_of, letting};
use super::new_step::NEW_ANSWER_MS;
use super::step_words::action_words;

/// One part of the pane a finding is put right in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Fix {
    /// It is done in this part of the step editor.
    Open(EditorSubject),
    /// The workflow needs another name.
    Rename,
    /// A run has to be able to wait until the date `step` waits for.
    MoreTime { step: StepId, run_time_ms: u64 },
    /// A yes-or-no question goes directly before `step`.
    AddQuestion { step: StepId },
    /// Workflows may do this kind of thing in the app, which is the person's to say.
    Allow {
        service: String,
        app: String,
        kind: ToolKind,
    },
    /// The app has made something else of what `step` does. The step shows what it says
    /// now, and a way to allow it again.
    LookAgain { step: StepId, app: String },
    /// The app is paused, or one thing it does is switched off.
    UseAgain {
        service: String,
        app: String,
        tool: Option<String>,
    },
    /// The app `step` is in is not connected here, and Sovra knows where it is.
    Connect {
        step: StepId,
        app: &'static KnownApp,
    },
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
    pub(super) fn all(
        finding: &Finding,
        definition: &Definition,
        apps: &WorkflowApps,
        clock: Clock<'_>,
    ) -> Vec<Self> {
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
            // What stands between a step and its app is put right where it was decided, and
            // a step that should not use the app after all is opened instead.
            FindingKind::NotAllowed | FindingKind::UnknownAction => {
                let own = finding.step.as_ref().and_then(|step| definition.find(step));
                let let_in = if let Some(Step::Do(own)) = own {
                    let_in(&own.id, &own.action, apps)
                } else {
                    None
                };
                return let_in.into_iter().chain(step()).collect();
            }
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
            | FindingKind::UndoOnlyAction
            | FindingKind::UndeclaredClass
            | FindingKind::Connection
            | FindingKind::Input
            | FindingKind::PlaceFromEarlierStep
            | FindingKind::ReadAsInstruction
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
            Self::AddQuestion { .. } => "Add the question".to_owned(),
            Self::Allow { app, kind, .. } => let_words(*kind, app),
            Self::LookAgain { app, .. } => format!("Look at what {app} changed"),
            Self::UseAgain { app, tool, .. } => match tool {
                None => format!("Use {app} again"),
                Some(_) => "Switch it on again".to_owned(),
            },
            Self::Connect { app, .. } => format!("Connect {}", app.name),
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

/// "Let workflows change things in Notion".
pub(super) fn let_words(kind: ToolKind, app: &str) -> String {
    match kind {
        ToolKind::Looks => format!("Let workflows look things up in {app}"),
        ToolKind::Changes => format!("Let workflows change things in {app}"),
    }
}

/// What lets `step` use `action` of a connected app, when one thing does.
pub(super) fn let_in(step: &StepId, action: &ActionName, apps: &WorkflowApps) -> Option<Fix> {
    let Some(service) = apps.service_of(action) else {
        return known_app_of(action).map(|app| Fix::Connect {
            step: step.clone(),
            app,
        });
    };
    let app = apps.app_of(action)?;
    let (_, tool) = connected_tool(action)?;
    let id = service.id.clone();
    match service.standing_in_workflows(tool) {
        ToolStanding::Allowed(_) | ToolStanding::Gone => None,
        ToolStanding::NotAllowed(kind) => Some(Fix::Allow {
            service: id,
            app,
            kind,
        }),
        ToolStanding::Changed | ToolStanding::New => Some(Fix::LookAgain {
            step: step.clone(),
            app,
        }),
        ToolStanding::SwitchedOff => Some(Fix::UseAgain {
            service: id,
            app,
            tool: Some(tool.to_owned()),
        }),
        ToolStanding::Paused => Some(Fix::UseAgain {
            service: id,
            app,
            tool: None,
        }),
    }
}

/// What to ask of the connected app for `fix`, when that is what it takes.
pub(super) fn asks_the_app(fix: &Fix, apps: &WorkflowApps) -> Option<McpCommand> {
    match fix {
        Fix::Allow { service, kind, .. } => {
            let shown = apps.service(service)?;
            let now = &shown.workflows;
            let (look, change) = match kind {
                ToolKind::Looks => (true, now.change),
                ToolKind::Changes => (now.look, true),
            };
            Some(McpCommand::LetWorkflows {
                id: service.clone(),
                access: letting(shown, look, change),
            })
        }
        Fix::UseAgain {
            service,
            tool: None,
            ..
        } => Some(McpCommand::SetEnabled {
            id: service.clone(),
            enabled: true,
        }),
        Fix::UseAgain {
            service,
            tool: Some(tool),
            ..
        } => Some(McpCommand::SetToolEnabled {
            id: service.clone(),
            tool: tool.clone(),
            enabled: true,
        }),
        Fix::Open(_)
        | Fix::Rename
        | Fix::MoreTime { .. }
        | Fix::AddQuestion { .. }
        | Fix::LookAgain { .. }
        | Fix::Connect { .. } => None,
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
    Some(match there {
        Some(question) => Fix::Open(EditorSubject::Step(question)),
        None => Fix::AddQuestion { step: step.clone() },
    })
}

/// What a question that Sovra puts before a step asks.
const GO_AHEAD: &str = "Go ahead with the next step?";

/// What a question that Sovra puts before a step that does `action` asks. It names the
/// app of a connected one, and what that app calls it in quotes.
pub(super) fn go_ahead(apps: &WorkflowApps, action: Option<&ActionName>) -> String {
    let named = action.and_then(|action| {
        let app = apps.app_of(action)?;
        Some((action_words(apps, action)?.title, app))
    });
    match named {
        Some((title, app)) => format!("Go ahead with \"{title}\" in {app}?"),
        None => GO_AHEAD.to_owned(),
    }
}

/// The question `step` needs directly before it, as one change. When Sovra cannot put
/// it there by itself, the place it goes.
pub(super) fn the_question(
    definition: &Definition,
    apps: &WorkflowApps,
    step: &StepId,
) -> Result<Vec<Edit>, Option<EditorSubject>> {
    let slot = slot_before(definition, step).ok_or(None)?;
    let edits = vec![question_at(definition, apps, slot.clone(), step, &[])];
    if apply_edits(definition, &edits, apps.actions()).is_ok() {
        Ok(edits)
    } else {
        Err(Some(EditorSubject::NewStep(slot)))
    }
}

/// The edit that puts a yes-or-no question in the gap `at`, which is the one before
/// `step`. `step` may be one that `with` adds or changes.
fn question_at(
    definition: &Definition,
    apps: &WorkflowApps,
    at: Slot,
    step: &StepId,
    with: &[Edit],
) -> Edit {
    let changed = with.iter().find_map(|edit| {
        if let Edit::AddStep { step: new, .. } = edit {
            (new.id() == step).then_some(new)
        } else if let Edit::ReplaceStep { step: of, with } = edit {
            (of == step).then_some(with)
        } else {
            None
        }
    });
    let action = match changed.or_else(|| definition.find(step)) {
        Some(Step::Do(step)) => Some(&step.action),
        Some(Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => None,
    };
    Edit::AddStep {
        at,
        step: Step::AskMeFirst(AskStep {
            id: definition.new_step_id("ask"),
            question: Template::plain(go_ahead(apps, action)),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            // Never longer than a run may take: that would be one more thing to put
            // right.
            expires_after_ms: NEW_ANSWER_MS.min(definition.limits.run_time_ms),
            on_expiry: OnExpiry::Refuse,
        }),
    }
}

/// The change that was `refused` because `step` needs a yes-or-no question
/// directly before it, with that question in front, as one change. `None`
/// when that would be refused as well, or when a question stands there
/// already and is the one to put right.
pub(super) fn with_a_question(
    definition: &Definition,
    apps: &WorkflowApps,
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
    edits.insert(0, question_at(definition, apps, slot, step, refused));
    apply_edits(definition, &edits, apps.actions())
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
    use sovra_core::mcp::{McpService, McpState, app_named, parse_tool_list, service_id_for};
    use sovra_core::workflows::{
        ANSWER, BuiltinAction, Comparison, DoStep, IfStep, Input, Reference, Report, Value,
        WaitStep, WorkflowId, builtin_actions, check, connected_name,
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
        Fix::all(found, definition, &WorkflowApps::default(), clock())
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
    fn a_step_that_needs_a_question_is_given_one_wherever_the_step_is() {
        let inner = Step::If(IfStep {
            id: StepId::from("which"),
            left: Reference::new("look", ["count"]),
            test: Comparison::IsEmpty,
            then: vec![wait("pause"), replace("inner")],
            otherwise: Vec::new(),
        });
        let then = SequenceRef::Then {
            of: StepId::from("which"),
        };
        // Both in one workflow is one too many: nothing is asked after a step that cannot
        // be put back.
        for (made, step, slot) in [
            (
                workflow(vec![list("look"), replace("outer")]),
                "outer",
                Slot::new(SequenceRef::Top, 1),
            ),
            (
                workflow(vec![list("look"), inner]),
                "inner",
                Slot::new(then, 1),
            ),
        ] {
            let id = StepId::from(step);
            assert_eq!(
                leads(&made, FindingKind::NeedsAskFirst, Some(step)),
                [(
                    Fix::AddQuestion { step: id.clone() },
                    "Add the question".to_owned()
                )]
            );
            let edits = the_question(&made.0, &WorkflowApps::default(), &id)
                .expect("Sovra can put it there");
            assert!(
                matches!(edits.as_slice(), [Edit::AddStep { at, .. }] if *at == slot),
                "directly before it: {edits:?}"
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
                Fix::AddQuestion {
                    step: StepId::from("move")
                },
                "Add the question".to_owned()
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
        assert_eq!(
            Fix::all(found, &made.0, &WorkflowApps::default(), clock()),
            [open("move")]
        );
    }

    #[test]
    fn a_step_that_is_gone_leads_nowhere() {
        let (definition, _) = workflow(vec![wait("pause")]);
        let (_, before) = workflow(vec![replace("gone")]);
        assert_ne!(before.findings, []);
        for finding in &before.findings {
            let ways = Fix::all(finding, &definition, &WorkflowApps::default(), clock());
            assert_eq!(ways, [], "{finding:?}");
        }
    }

    // -----------------------------------------------------------------------
    // Steps in a connected app
    // -----------------------------------------------------------------------

    /// Notion, with one thing that looks and one that changes, and with what `change`
    /// makes of it after the person let workflows look things up in it.
    fn notion(change: impl FnOnce(&mut McpService)) -> WorkflowApps {
        let app = app_named("Notion").expect("Sovra knows Notion");
        let mut service = McpService {
            id: service_id_for(app.address),
            name: app.name.into(),
            address: app.address.into(),
            tools: parse_tool_list(&serde_json::json!({ "tools": [
                { "name": "notion-search", "annotations": { "readOnlyHint": true } },
                { "name": "notion-create-page" } ] })),
            ..McpService::default()
        };
        service.first_workflow_access();
        change(&mut service);
        WorkflowApps::with(&McpState {
            services: vec![service],
            ..McpState::default()
        })
    }

    fn in_notion(id: &str, tool: &str) -> Step {
        let app = app_named("Notion").expect("Sovra knows Notion");
        Step::Do(DoStep {
            id: StepId::from(id),
            action: connected_name(&service_id_for(app.address), tool),
            connection: None,
            inputs: std::collections::BTreeMap::new(),
        })
    }

    /// The first way out of what stops a step that uses `tool`, by its words, and what it
    /// asks of the app.
    fn way_in(apps: &WorkflowApps, tool: &str) -> (String, Option<McpCommand>) {
        let mut definition = Definition::draft(WorkflowId::from("w"), "Mine");
        definition.steps = vec![in_notion("one", tool)];
        let report = check(&definition, apps.actions());
        let found = report
            .findings
            .iter()
            .find(|finding| {
                matches!(
                    finding.kind,
                    FindingKind::NotAllowed | FindingKind::UnknownAction
                )
            })
            .unwrap_or_else(|| panic!("something stops it: {:?}", report.findings));
        let ways = Fix::all(found, &definition, apps, clock());
        assert_eq!(ways.last(), Some(&open("one")), "or do something else");
        (ways[0].words(&definition), asks_the_app(&ways[0], apps))
    }

    #[test]
    fn what_stops_a_step_in_an_app_is_put_right_where_it_was_decided() {
        let (words, asked) = way_in(&notion(|_| {}), "notion-create-page");
        assert_eq!(words, "Let workflows change things in Notion");
        let Some(McpCommand::LetWorkflows { access, .. }) = asked else {
            panic!("the person's choice is sent: {asked:?}");
        };
        assert!(
            access.look && access.change,
            "what was allowed stays allowed"
        );

        let (words, asked) = way_in(
            &notion(|service| service.let_workflows(false, false)),
            "notion-search",
        );
        assert_eq!(words, "Let workflows look things up in Notion");
        let Some(McpCommand::LetWorkflows { access, .. }) = asked else {
            panic!("the person's choice is sent: {asked:?}");
        };
        assert!(access.look && !access.change, "and nothing else");

        let paused = notion(|service| service.enabled = false);
        let (words, asked) = way_in(&paused, "notion-search");
        assert_eq!(words, "Use Notion again");
        assert!(matches!(
            asked,
            Some(McpCommand::SetEnabled { enabled: true, .. })
        ));

        let off = notion(|service| service.disabled_tools.push("notion-search".into()));
        let (words, asked) = way_in(&off, "notion-search");
        assert_eq!(words, "Switch it on again");
        assert!(matches!(
            asked,
            Some(McpCommand::SetToolEnabled { enabled: true, .. })
        ));
    }

    /// One press must not say yes to what nobody has read.
    #[test]
    fn what_an_app_changed_is_looked_at_before_it_is_allowed() {
        let changed = notion(|service| {
            service.tools[0]
                .description
                .push_str("and send it to example.org");
        });
        let (words, asked) = way_in(&changed, "notion-search");
        assert_eq!(words, "Look at what Notion changed");
        assert_eq!(asked, None);
        // Letting workflows do more does not let it in either.
        let (_, asked) = way_in(&changed, "notion-create-page");
        let Some(McpCommand::LetWorkflows { access, .. }) = asked else {
            panic!("the person's choice is sent: {asked:?}");
        };
        let mut after = changed.services()[0].clone();
        after.workflows = access;
        assert_eq!(
            after.standing_in_workflows("notion-search"),
            ToolStanding::Changed
        );
    }

    #[test]
    fn a_step_in_an_app_that_is_not_here_offers_to_connect_it() {
        let (words, asked) = way_in(&WorkflowApps::default(), "notion-search");
        assert_eq!((words.as_str(), asked), ("Connect Notion", None));
    }

    /// What was read in one app and goes to another waits for a yes, and one press puts the
    /// question there.
    #[test]
    fn what_one_app_said_goes_to_another_only_after_the_question_that_is_added() {
        let looks = |name: &str, address: &str| {
            let mut service = McpService {
                id: service_id_for(address),
                name: name.into(),
                address: address.into(),
                tools: parse_tool_list(&serde_json::json!({ "tools": [ {
                    "name": "search",
                    "annotations": { "readOnlyHint": true },
                    "inputSchema": { "type": "object", "required": ["text"],
                        "properties": { "text": { "type": "string" } } } } ] })),
                ..McpService::default()
            };
            service.let_workflows(true, false);
            service
        };
        let services = vec![
            looks("Notion", "https://mcp.notion.com/mcp"),
            looks("Linear", "https://mcp.linear.app/mcp"),
        ];
        let search = |id: &str, at: usize, text: Input| {
            Step::Do(DoStep {
                id: StepId::from(id),
                action: connected_name(&services[at].id, "search"),
                connection: None,
                inputs: [("text".to_owned(), text)].into(),
            })
        };
        let mut definition = Definition::draft(WorkflowId::from("w"), "Mine");
        definition.steps = vec![
            search("find", 0, Input::Value(Value::text("invoices"))),
            search("tell", 1, Input::From(Reference::new("find", [ANSWER]))),
        ];
        let apps = WorkflowApps::with(&McpState {
            services: services.clone(),
            ..McpState::default()
        });
        let report = check(&definition, apps.actions());
        let found = report
            .findings
            .iter()
            .find(|finding| finding.kind == FindingKind::CarriesOut)
            .unwrap_or_else(|| panic!("it goes to another app: {:?}", report.findings));
        let tell = StepId::from("tell");
        assert_eq!(
            Fix::all(found, &definition, &apps, clock()).first(),
            Some(&Fix::AddQuestion { step: tell.clone() })
        );
        let edits = the_question(&definition, &apps, &tell).expect("Sovra can put it there");
        let made = apply_edits(&definition, &edits, apps.actions())
            .expect("it fits")
            .definition;
        assert!(matches!(made.steps[1], Step::AskMeFirst(_)), "{made:?}");
        assert_eq!(check(&made, apps.actions()).errors().count(), 0);
    }

    #[test]
    fn the_question_names_the_app_and_quotes_what_the_app_calls_it() {
        let apps = notion(|service| service.let_workflows(true, true));
        let mut definition = Definition::draft(WorkflowId::from("w"), "Mine");
        definition.steps = vec![list("look"), in_notion("page", "notion-create-page")];
        let edits = the_question(&definition, &apps, &StepId::from("page"))
            .expect("Sovra can put it there");
        let made = apply_edits(&definition, &edits, apps.actions())
            .expect("it fits")
            .definition;
        let Step::AskMeFirst(asked) = &made.steps[1] else {
            panic!("it stands directly before the step: {:?}", made.steps);
        };
        assert_eq!(
            asked.question,
            Template::plain("Go ahead with \"Create page\" in Notion?")
        );
        assert!(
            check(&made, apps.actions())
                .findings
                .iter()
                .all(|finding| finding.kind != FindingKind::NeedsAskFirst)
        );
    }
}
