use std::collections::BTreeMap;

use super::*;
use crate::workflow_desk::{HelperRequest, InUse, InUseVersion};
use crate::workflows::{
    ActionName, Covered, Definition, Edit, Expiry, FieldKind, Lost, Occurrence, StepId, StepState,
    Value, WaitOpened, builtin_actions,
};
use crate::{Command, Event, WorkspaceState};

fn workflow() -> WorkflowId {
    WorkflowId::from("art-1-0")
}

fn run(name: &str) -> RunId {
    RunId::from(name)
}

fn definition(when: When) -> Definition {
    Definition {
        when,
        ..Definition::draft(workflow(), "Say hello")
    }
}

fn at_a_time() -> When {
    serde_json::from_str(r#"{"at_a_time":{"cadence":{"weekdays":{"hour":9,"minute":0}}}}"#).unwrap()
}

fn standing(on: bool, in_use: Option<&Definition>) -> WorkflowStanding {
    WorkflowStanding {
        id: workflow(),
        title: "Say hello".into(),
        on,
        in_use: in_use.map(|definition| InUseVersion {
            in_use: InUse {
                hash: definition.hash(),
                version: 0,
                by: PersonAt::ThisComputer,
                at: Timestamp(5),
            },
            definition: definition.clone(),
        }),
    }
}

// ---------------------------------------------------------------------------
// When a workflow may be run by hand
// ---------------------------------------------------------------------------

#[test]
fn a_workflow_that_is_on_runs_by_hand_as_the_version_in_use() {
    let by_hand = definition(When::ByHand);
    assert_eq!(
        may_run_now(&standing(true, Some(&by_hand)), by_hand.hash(), false),
        Ok(by_hand.hash())
    );
}

#[test]
fn a_workflow_that_is_off_or_was_never_on_is_not_run() {
    let by_hand = definition(When::ByHand);
    for standing in [
        standing(false, None),
        // Off, with the version that was last in use still known.
        standing(false, Some(&by_hand)),
    ] {
        assert_eq!(
            may_run_now(&standing, by_hand.hash(), true),
            Err("This workflow is off. Turn it on before you run it.".to_owned())
        );
    }
    // On, and nothing that can be run: said, never guessed around.
    assert_eq!(
        may_run_now(&standing(true, None), by_hand.hash(), false),
        Err("This workflow has no version that can be run. Turn it on again.".to_owned())
    );
}

#[test]
fn only_the_version_in_use_is_run() {
    let in_use = definition(When::ByHand);
    let mut working = in_use.clone();
    working.title = "Say hello, changed".into();
    assert_ne!(working.hash(), in_use.hash());
    assert_eq!(
        may_run_now(&standing(true, Some(&in_use)), working.hash(), false),
        Err(
            "What you are looking at is not the version of this workflow that is in use. Turn \
             it on as it is now, then run it."
                .to_owned()
        )
    );
}

#[test]
fn a_workflow_that_starts_at_a_time_is_run_by_hand_only_when_the_person_says_so() {
    let timed = definition(at_a_time());
    let on = standing(true, Some(&timed));
    assert_eq!(
        may_run_now(&on, timed.hash(), false),
        Err(
            "This workflow starts by itself at its time. To run it now as well, choose Run now."
                .to_owned()
        )
    );
    assert_eq!(may_run_now(&on, timed.hash(), true), Ok(timed.hash()));
}

#[test]
fn a_press_needs_a_name_of_a_sensible_length() {
    assert!(press_is_sound("press-1"));
    assert!(press_is_sound(&"p".repeat(MAX_PRESS_BYTES)));
    assert!(!press_is_sound(""));
    assert!(!press_is_sound("   "));
    assert!(!press_is_sound(&"p".repeat(MAX_PRESS_BYTES + 1)));
}

// ---------------------------------------------------------------------------
// Only a person
// ---------------------------------------------------------------------------

/// Sovra's helper holds a `HelperRequest`. Whatever it holds becomes a command
/// for the desk: there is no kind of request that becomes one of these.
#[test]
fn nothing_the_helper_may_ask_starts_stops_or_answers_a_run() {
    let requests = [
        HelperRequest::List,
        HelperRequest::Open { id: workflow() },
        HelperRequest::CreateDraft {
            request_id: 1,
            title: "New".into(),
            description: String::new(),
        },
        HelperRequest::ApplyEdits {
            id: workflow(),
            edits: vec![Edit::Tidy],
        },
    ];
    for request in requests {
        let command = Command::WorkflowDesk(request.into_command());
        assert!(
            !matches!(command, Command::Workflow(_)),
            "a helper reached the runs: {command:?}"
        );
    }
}

#[test]
fn a_refusal_names_what_was_asked_and_what_it_was_about() {
    let pressed = WorkflowCommand::RunNow {
        workflow: workflow(),
        seen: definition(When::ByHand).hash(),
        press: "press-1".into(),
        by: PersonAt::ThisComputer,
        scheduled_too: false,
    };
    assert_eq!(
        pressed.refused(STARTING_UP),
        RunRefusal {
            asked: RunAsked::Run,
            workflow: Some(workflow()),
            run: None,
            press: Some("press-1".into()),
            reason: "Sovra is still starting up. Try again in a moment.".into(),
        }
    );
    let stop = WorkflowCommand::StopRun {
        run: run("r1"),
        by: PersonAt::Phone {
            device: "Pixel".into(),
        },
    };
    let refused = stop.refused("No.");
    assert_eq!(
        (refused.asked, refused.run, refused.workflow),
        (RunAsked::StopRun, Some(run("r1")), None)
    );
    let everything = WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    };
    let refused = everything.refused("No.");
    assert_eq!(
        (refused.asked, refused.run, refused.workflow, refused.press),
        (RunAsked::StopEverything, None, None, None)
    );
    let asked: Vec<RunAsked> = [
        WorkflowCommand::StopWorkflow {
            workflow: workflow(),
            by: PersonAt::ThisComputer,
        },
        WorkflowCommand::ResumeEverything,
        WorkflowCommand::OpenRun { run: run("r1") },
        WorkflowCommand::ListRuns {
            workflow: workflow(),
        },
        WorkflowCommand::ListQuestions,
    ]
    .iter()
    .map(WorkflowCommand::asked)
    .collect();
    assert_eq!(
        asked,
        [
            RunAsked::StopWorkflow,
            RunAsked::ResumeEverything,
            RunAsked::OpenRun,
            RunAsked::ListRuns,
            RunAsked::ListQuestions
        ]
    );
}

#[test]
fn every_way_a_press_can_go_has_its_sentence() {
    let said: Vec<String> = [
        StartAnswer::Started { run: run("r1") },
        StartAnswer::Queued { run: run("r1") },
        StartAnswer::AlreadyStarted { run: run("r1") },
        StartAnswer::Skipped,
        StartAnswer::NotRun {
            why: "This workflow has reached its limit on runs for today.".into(),
        },
    ]
    .iter()
    .map(StartAnswer::words)
    .collect();
    assert_eq!(
        said,
        [
            "It has started.",
            "Waiting for its turn.",
            "This run had already started.",
            "A run of this workflow is still going, so this one was skipped.",
            "This workflow has reached its limit on runs for today.",
        ]
    );
    assert_eq!(
        StartAnswer::Queued { run: run("r1") }.run(),
        Some(&run("r1"))
    );
    assert_eq!(StartAnswer::Skipped.run(), None);
}

// ---------------------------------------------------------------------------
// Questions as rows
// ---------------------------------------------------------------------------

fn opened(asked: Asked, covers: Option<Covered>, expiry: Option<Expiry>) -> OpenWait {
    let step = StepId::from("ask");
    let wait = match &asked {
        Asked::Question { .. } => WaitId::question(&step, 1),
        Asked::CannotTell { .. } | Asked::Failed { .. } => WaitId::trouble(&step, 1),
    };
    OpenWait {
        run: run("r1"),
        workflow: workflow(),
        wait: WaitOpened::new(
            &run("r1"),
            definition(When::ByHand).hash(),
            wait,
            asked,
            vec![Who::Me],
            expiry,
            covers,
        ),
    }
}

fn saving_a_note(class: EffectClass) -> Covered {
    Covered {
        step: StepId::from("save"),
        occurrence: Occurrence::default(),
        action: ActionName::from("note.save"),
        connection: None,
        inputs: BTreeMap::from([
            ("title".to_owned(), Value::text("Kept")),
            ("text".to_owned(), Value::text("Hello")),
        ]),
        class,
        leaves_computer: false,
        undo: None,
        stand_ins: BTreeMap::new(),
    }
}

#[test]
fn a_yes_or_no_question_shows_what_a_yes_lets_through_and_when_it_runs_out() {
    let open = opened(
        Asked::Question {
            text: "Save the note?".into(),
            answer: AskKind::Approval,
        },
        Some(saving_a_note(EffectClass::CanBeUndone)),
        Some(Expiry {
            at: Timestamp(9_000),
            then: WhenExpired::Refuse,
        }),
    );
    let row = QuestionRow::of(&open, "Morning note".into(), &builtin_actions());
    assert_eq!(row.title, "Morning note");
    assert_eq!(row.words, "Save the note?");
    assert_eq!(row.kind, QuestionKind::YesOrNo);
    assert_eq!(row.expires_at, Some(Timestamp(9_000)));
    assert_eq!(row.when_expired, Some(WhenExpired::Refuse));
    assert_eq!(row.content, open.wait.content);
    let covers = row.covers.clone().unwrap();
    assert!(
        covers.words.contains("save a note") && covers.words.contains("Kept"),
        "the real thing, in a sentence: {}",
        covers.words
    );
    assert!(!covers.cannot_be_undone && !covers.leaves_computer);
    // The same question read again is the same row under the same name.
    assert_eq!(
        row,
        QuestionRow::of(&open, "Morning note".into(), &builtin_actions())
    );
    assert_eq!(row.key(), format!("r1:{}", open.wait.wait.key()));

    let last = opened(
        Asked::Question {
            text: "Send it?".into(),
            answer: AskKind::Approval,
        },
        Some(saving_a_note(EffectClass::Final)),
        None,
    );
    let row = QuestionRow::of(&last, "Morning note".into(), &builtin_actions());
    assert!(row.covers.unwrap().cannot_be_undone);
}

#[test]
fn a_choice_a_form_and_a_step_that_went_wrong_each_show_what_can_be_answered() {
    let catalogue = builtin_actions();
    let choice = opened(
        Asked::Question {
            text: "Which folder?".into(),
            answer: AskKind::Choice {
                options: vec!["Paid".into(), "Unpaid".into()],
            },
        },
        None,
        None,
    );
    assert_eq!(
        QuestionRow::of(&choice, "File".into(), &catalogue).kind,
        QuestionKind::Choice {
            options: vec!["Paid".into(), "Unpaid".into()]
        }
    );
    let fields = vec![FormField {
        name: "amount".into(),
        label: "How much?".into(),
        kind: FieldKind::Number,
    }];
    let form = opened(
        Asked::Question {
            text: "Fill this in".into(),
            answer: AskKind::Form {
                fields: fields.clone(),
            },
        },
        None,
        None,
    );
    let row = QuestionRow::of(&form, "File".into(), &catalogue);
    assert_eq!(row.kind, QuestionKind::Form { fields });
    assert_eq!(row.covers, None);

    let lost = opened(
        Asked::CannotTell {
            action: ActionName::from("note.save"),
            why: Lost::NoAnswer,
            choices: vec![Choice::TryAgain, Choice::LeaveIt],
        },
        None,
        None,
    );
    let row = QuestionRow::of(&lost, "File".into(), &catalogue);
    assert!(
        row.words
            .starts_with("Sovra cannot tell whether this happened.")
    );
    assert_eq!(row.expires_at, None, "it waits however long that takes");
    let QuestionKind::Decision { choices } = row.kind else {
        panic!("a decision");
    };
    let labels: Vec<&str> = choices.iter().map(|choice| choice.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Try again. If it did happen, it may happen twice",
            Choice::LeaveIt.label()
        ]
    );
}

// ---------------------------------------------------------------------------
// The state a screen folds
// ---------------------------------------------------------------------------

fn watch(name: &str, status: &str) -> Box<RunWatch> {
    Box::new(RunWatch {
        run: run(name),
        workflow: Some(workflow()),
        title: "Say hello".into(),
        definition: Some(definition(When::ByHand).hash()),
        status: status.into(),
        in_progress: true,
        steps: vec![StepView {
            step: StepId::from("hello"),
            number: "1".into(),
            depth: 0,
            state: StepState::Running,
            tries: 1,
            started_at: Some(Timestamp(3)),
            ended_at: None,
            would: None,
        }],
        entries: 2,
        started_at: Some(Timestamp(2)),
        waiting_its_turn: false,
        damage: None,
        set_aside: None,
    })
}

fn question(name: &str) -> QuestionRow {
    let mut open = opened(
        Asked::Question {
            text: "Go ahead?".into(),
            answer: AskKind::Approval,
        },
        None,
        None,
    );
    open.run = run(name);
    QuestionRow::of(&open, "Say hello".into(), &builtin_actions())
}

fn refused() -> WorkflowEvent {
    WorkflowEvent::Refused(WorkflowCommand::ResumeEverything.refused("No."))
}

#[test]
fn the_state_follows_the_watched_run_the_listed_runs_and_the_questions() {
    let mut state = RunsState::default();
    state.apply(&WorkflowEvent::Run {
        run: watch("r1", "Running step 1."),
    });
    assert_eq!(state.watched.as_ref().unwrap().status, "Running step 1.");
    state.apply(&WorkflowEvent::Run {
        run: watch("r1", "Done."),
    });
    assert_eq!(state.watched.as_ref().unwrap().status, "Done.");

    state.apply(&WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: workflow(),
            runs: vec![RunRow {
                run: run("r1"),
                status: "Waiting for its turn.".into(),
                started_at: Some(Timestamp(2)),
                waiting_its_turn: true,
                needs_you: false,
            }],
            more_runs: 0,
            not_run: vec![NotRunRow {
                at: Timestamp(9),
                why: "This workflow has reached its limit on runs for today.".into(),
            }],
        }),
    });
    let listed = state.listed.as_ref().unwrap();
    assert_eq!((listed.runs.len(), listed.not_run.len()), (1, 1));

    state.apply(&WorkflowEvent::Questions {
        questions: vec![question("r1"), question("r2")],
        more: 0,
    });
    assert_eq!(state.questions.len(), 2);
    assert_eq!(state.questions_of(&workflow()).count(), 2);
    assert_eq!(state.questions_of(&WorkflowId::from("art-9-9")).count(), 0);

    state.apply(&WorkflowEvent::Standing(RunsStanding {
        in_progress: 3,
        needs_you: 2,
        questions: 2,
        everything_stopped: Some(Who::Me),
    }));
    assert_eq!(state.standing.in_progress, 3);
    assert_eq!(state.standing.everything_stopped, Some(Who::Me));

    state.close_run();
    state.close_runs();
    assert_eq!(
        (state.watched.is_none(), state.listed.is_none()),
        (true, true)
    );
    assert_eq!(state.questions.len(), 2, "closing forgets nothing else");
}

#[test]
fn the_last_refusal_and_failure_stay_until_something_is_done() {
    let mut state = RunsState::default();
    state.apply(&refused());
    state.apply(&WorkflowEvent::Failed {
        message: "Sovra could not read its saved runs.".into(),
    });
    assert_eq!(state.refusal.as_ref().unwrap().reason, "No.");
    assert!(state.notice.is_some());
    // News of a run or of the questions does not clear them.
    state.apply(&WorkflowEvent::Run {
        run: watch("r1", "Done."),
    });
    state.apply(&WorkflowEvent::Questions {
        questions: Vec::new(),
        more: 0,
    });
    assert!(state.refusal.is_some() && state.notice.is_some());

    for done in [
        WorkflowEvent::Resumed,
        WorkflowEvent::Answered {
            run: run("r1"),
            wait: WaitId::question(&StepId::from("ask"), 1),
        },
        WorkflowEvent::Stopped {
            what: StopWhat::Everything,
            stopped: vec![run("r1")],
            not_stopped: Vec::new(),
            not_remembered: None,
        },
        WorkflowEvent::StartAnswered {
            workflow: workflow(),
            press: "press-1".into(),
            answer: StartAnswer::Started { run: run("r2") },
        },
    ] {
        state.apply(&refused());
        state.apply(&done);
        assert_eq!(state.refusal, None, "{done:?}");
        assert_eq!(state.notice, None);
    }
    let (_, press, answer) = state.last_start.clone().unwrap();
    assert_eq!(press, "press-1");
    assert_eq!(answer.run(), Some(&run("r2")));
}

#[test]
fn what_a_screen_is_given_is_bounded() {
    let mut state = RunsState::default();
    let many: Vec<QuestionRow> = (0..MAX_QUESTIONS_SHOWN + 4)
        .map(|index| question(&format!("r{index}")))
        .collect();
    state.apply(&WorkflowEvent::Questions {
        questions: many,
        more: 6,
    });
    assert_eq!(state.questions.len(), MAX_QUESTIONS_SHOWN);
    assert_eq!(state.more_questions, 10);

    let row = |index: usize| RunRow {
        run: run(&format!("r{index}")),
        status: "Running.".into(),
        started_at: None,
        waiting_its_turn: false,
        needs_you: false,
    };
    state.apply(&WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: workflow(),
            runs: (0..MAX_RUNS_SHOWN + 3).map(row).collect(),
            more_runs: 0,
            not_run: (0..MAX_NOT_RUN_SHOWN + 3)
                .map(|at| NotRunRow {
                    at: Timestamp(i64::try_from(at).unwrap()),
                    why: "No.".into(),
                })
                .collect(),
        }),
    });
    let listed = state.listed.unwrap();
    assert_eq!(listed.runs.len(), MAX_RUNS_SHOWN);
    assert_eq!(listed.not_run.len(), MAX_NOT_RUN_SHOWN);
}

#[test]
fn the_workspace_folds_run_events() {
    let mut workspace = WorkspaceState::new(1);
    workspace.apply_event(&Event::Workflow(WorkflowEvent::Standing(RunsStanding {
        in_progress: 1,
        needs_you: 1,
        questions: 1,
        everything_stopped: None,
    })));
    workspace.apply_event(&Event::Workflow(WorkflowEvent::Run {
        run: watch("r1", "Needs you."),
    }));
    assert_eq!(workspace.workflow_runs.standing.needs_you, 1);
    assert_eq!(
        workspace.workflow_runs.watched.as_ref().unwrap().status,
        "Needs you."
    );
}
