use std::collections::BTreeMap;

use super::*;
use crate::workflow_desk::{HelperRequest, InUse, InUseVersion, WorkflowStanding};
use crate::workflows::{
    ActedFrom, ActionName, Covered, Definition, DoStep, Edit, Expiry, FieldKind, FileSeen,
    FilesSeen, Input, Lost, Occurrence, Step, StepId, StepState, Value, WaitOpened,
    builtin_actions, check,
};
use crate::{Command, Event, WorkspaceState};

fn workflow() -> WorkflowId {
    WorkflowId::from("art-1-0")
}

fn run(name: &str) -> RunId {
    RunId::from(name)
}

fn definition(when: When) -> Definition {
    let hello = Step::Do(DoStep {
        id: StepId::from("hello"),
        action: ActionName::from("chat.say"),
        connection: None,
        inputs: [("text".to_owned(), Input::Value(Value::text("Hello")))].into(),
    });
    Definition {
        when,
        steps: vec![hello],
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
        turned_off: None,
        in_use: in_use.map(|definition| InUseVersion {
            in_use: InUse {
                hash: definition.hash(),
                version: 0,
                by: PersonAt::ThisComputer,
                at: Timestamp(5),
            },
            definition: definition.clone(),
        }),
        on_since: None,
        home_chat: None,
    }
}

#[test]
fn a_set_time_counts_only_while_the_workflow_is_on() {
    let timed = definition(at_a_time());
    let on = standing(true, Some(&timed)).set_time().unwrap();
    assert_eq!(on.since, Timestamp(5));
    assert_eq!(timed.when, When::AtATime { cadence: on.start });
    assert_eq!(standing(false, Some(&timed)).set_time(), None);
    assert_eq!(standing(true, None).set_time(), None);
    let by_hand = definition(When::ByHand);
    assert_eq!(standing(true, Some(&by_hand)).set_time(), None);
}

#[test]
fn a_run_says_on_the_persons_clock_what_started_it() {
    let zone = LocalZone::utc();
    let by_hand = StartedBy::ByHand {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
        chat: None,
    };
    assert_eq!(by_hand.words_at(Timestamp(0), &zone), by_hand.words());
    let by_itself = StartedBy::AtATime {
        due_at: Timestamp(8 * 3_600_000),
        held: None,
    };
    assert_eq!(
        by_itself.words_at(Timestamp(8 * 3_600_000 + 500), &zone),
        "Started by itself at 8:00."
    );
    // With no start known it names no time, and does not say that it was on time.
    assert_eq!(by_itself.words(), "It started by itself.");
}

// ---------------------------------------------------------------------------
// When a workflow may be run by hand
// ---------------------------------------------------------------------------

/// A press of **Run** on a workflow that is new to the person or not, as each
/// of the two yeses is given or not.
fn pressed(
    definition: &Definition,
    new: Option<&NewToAgree>,
    agreed: bool,
    scheduled_too: bool,
) -> Result<(), NotYet> {
    let report = check(definition, &builtin_actions());
    may_run_now(&RunFacts {
        definition,
        report: Some(&report),
        new_to_agree: new,
        agreed,
        scheduled_too,
    })
}

fn moves_a_file() -> NewToAgree {
    NewToAgree {
        first: true,
        goes_live: false,
        sentences: vec!["Move the file \"a.pdf\" into \"Paid\".".to_owned()],
        places: Vec::new(),
        shortened: false,
        whole_in: std::collections::BTreeMap::new(),
    }
}

#[test]
fn a_workflow_runs_at_one_press_and_whether_it_is_on_is_not_asked() {
    assert_eq!(
        pressed(&definition(When::ByHand), None, false, false),
        Ok(())
    );
}

#[test]
fn what_is_new_is_asked_about_once_in_its_own_words() {
    let by_hand = definition(When::ByHand);
    let new = moves_a_file();
    let asked = pressed(&by_hand, Some(&new), false, false).unwrap_err();
    assert_eq!(asked.kind, WhyNot::Confirm);
    assert_eq!(
        asked.reason,
        "The first time it runs, this will: Move the file \"a.pdf\" into \"Paid\"."
    );
    assert_eq!(asked.new_to_agree.as_deref(), Some(&new));
    assert_eq!(pressed(&by_hand, Some(&new), true, false), Ok(()));
    // The refusal of the command carries it, for the button to ask with.
    let command = WorkflowCommand::RunNow {
        workflow: workflow(),
        seen: by_hand.hash(),
        agreed: false,
        chat: None,
        press: "press-1".to_owned(),
        by: PersonAt::ThisComputer,
        scheduled_too: true,
    };
    let refused = command.not_yet(asked);
    assert_eq!(refused.new_to_agree, Some(new));
    assert_eq!(refused.press.as_deref(), Some("press-1"));
}

#[test]
fn a_workflow_that_is_not_finished_is_not_run_and_says_what_is_missing() {
    let mut unfinished = definition(When::ByHand);
    unfinished.steps.clear();
    let no = pressed(&unfinished, Some(&moves_a_file()), true, true).unwrap_err();
    assert_eq!(no.kind, WhyNot::NotReady);
    assert_eq!(no.to_fix.len(), 1, "{no:?}");
    assert_eq!(
        no.new_to_agree, None,
        "nothing is asked that could not be done"
    );
}

#[test]
fn a_workflow_that_starts_at_a_time_is_run_by_hand_only_when_the_person_says_so() {
    let timed = definition(at_a_time());
    let asked = pressed(&timed, None, false, false).unwrap_err();
    assert_eq!(asked, NotYet::plain(WhyNot::Confirm, ASK_RUN_NOW_TOO));
    assert_eq!(pressed(&timed, None, false, true), Ok(()));
    // Never two questions: a yes to what is new is a yes to run it.
    let new = moves_a_file();
    let asked = pressed(&timed, Some(&new), false, false).unwrap_err();
    assert!(asked.new_to_agree.is_some());
    assert_eq!(pressed(&timed, Some(&new), true, false), Ok(()));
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
            chat: None,
        },
        HelperRequest::ApplyEdits {
            id: workflow(),
            edits: vec![Edit::Rename {
                title: Some("Other".into()),
                description: None,
            }],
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
        agreed: false,
        chat: None,
    };
    assert_eq!(
        pressed.refused(WhyNot::NotNow, STARTING_UP),
        RunRefusal {
            asked: RunAsked::Run,
            kind: WhyNot::NotNow,
            workflow: Some(workflow()),
            run: None,
            press: Some("press-1".into()),
            reason: "Sovra is still starting up. Try again in a moment.".into(),
            to_fix: Vec::new(),
            new_to_agree: None,
        }
    );
    let stop = WorkflowCommand::StopRun {
        run: run("r1"),
        by: PersonAt::Phone {
            device: "Pixel".into(),
        },
    };
    let refused = stop.refused(WhyNot::Gone, "No.");
    assert_eq!(
        (refused.asked, refused.run, refused.workflow),
        (RunAsked::StopRun, Some(run("r1")), None)
    );
    let everything = WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    };
    let refused = everything.refused(WhyNot::NotNow, "No.");
    assert_eq!(
        (refused.asked, refused.run, refused.workflow, refused.press),
        (RunAsked::StopEverything, None, None, None)
    );
    let asked: Vec<RunAsked> = [
        WorkflowCommand::StopWorkflow {
            workflow: workflow(),
            by: PersonAt::ThisComputer,
        },
        let_run_again(),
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
            kind: WhyNot::Limit,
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
    let row = QuestionRow::of(&open, "Morning note".into(), false, &builtin_actions());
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
        QuestionRow::of(&open, "Morning note".into(), false, &builtin_actions())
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
    let row = QuestionRow::of(&last, "Morning note".into(), false, &builtin_actions());
    assert!(row.covers.unwrap().cannot_be_undone);
}

/// What a step that moves a file was going to do.
fn a_move() -> Covered {
    Covered {
        step: StepId::from("move"),
        occurrence: Occurrence::default(),
        action: ActionName::from("files.move"),
        connection: None,
        inputs: BTreeMap::from([
            ("file".to_owned(), Value::text("a.pdf")),
            ("from".to_owned(), Value::text("/home/sam/Inbox")),
            ("into".to_owned(), Value::text("/home/sam/Paid")),
        ]),
        class: EffectClass::CanBeUndone,
        leaves_computer: false,
        undo: None,
        stand_ins: BTreeMap::new(),
    }
}

#[test]
fn a_question_says_so_when_there_was_no_file_to_look_at() {
    let mut open = opened(
        Asked::Question {
            text: "File it?".into(),
            answer: AskKind::Approval,
        },
        Some(a_move()),
        None,
    );
    let covers = |open: &OpenWait| {
        QuestionRow::of(open, "Tidy".into(), false, &builtin_actions())
            .covers
            .expect("it stands before a step")
    };
    let bare = covers(&open);
    assert_eq!(bare.places.len(), 2, "{bare:?}");
    let found = |file| {
        Some(FilesSeen {
            file: Some(file),
            replaces: None,
        })
    };
    // A file that was there is in the question by its name, and its mark is
    // nobody's to read.
    open.wait.files = found(FileSeen::There {
        mark: "b3-5-c0ffee".to_owned(),
    });
    assert_eq!(covers(&open), bare);
    for (file, sentence) in [
        (
            FileSeen::NotThere,
            "There was no file of that name in the folder \"Inbox\" when this was asked.",
        ),
        (
            FileSeen::NotRead,
            "Sovra could not read that file in the folder \"Inbox\" when this was asked.",
        ),
    ] {
        open.wait.files = found(file);
        let told = covers(&open);
        // It is said after the action's own sentence, and is no place.
        assert_eq!(told.words, format!("{}. {sentence}", bare.words));
        assert_eq!(told.places, bare.places);
    }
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
        QuestionRow::of(&choice, "File".into(), false, &catalogue).kind,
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
    let row = QuestionRow::of(&form, "File".into(), false, &catalogue);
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
    let row = QuestionRow::of(&lost, "File".into(), false, &catalogue);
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

fn by_me() -> StartedBy {
    StartedBy::ByHand {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
        chat: None,
    }
}

/// News of a run that is watched already.
fn news(name: &str, status: &str) -> WorkflowEvent {
    WorkflowEvent::Run {
        run: watch(name, status),
        made_from: None,
    }
}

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
            why: None,
            would: None,
            exchange: None,
            gave: None,
        }],
        entries: 2,
        started_by: Some(by_me()),
        started_at: Some(Timestamp(2)),
        ended_at: None,
        waiting_its_turn: false,
        damage: None,
        set_aside: None,
        trial: false,
        trial_result: None,
        trial_notes: Vec::new(),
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
    QuestionRow::of(&open, "Say hello".into(), false, &builtin_actions())
}

fn stop_of_everything() -> EverythingStopped {
    EverythingStopped {
        stop: run("stop-1"),
        by: Who::Me,
        from: Some(ActedFrom::ThisComputer),
    }
}

fn let_run_again() -> WorkflowCommand {
    WorkflowCommand::ResumeEverything {
        stop: run("stop-1"),
        by: PersonAt::ThisComputer,
        unreadable_too: false,
    }
}

fn refused() -> WorkflowEvent {
    WorkflowEvent::Refused(let_run_again().refused(WhyNot::Changed, "No."))
}

#[test]
fn the_state_follows_the_watched_run_the_listed_runs_and_the_questions() {
    let mut state = RunsState::default();
    state.apply(&news("r1", "Running step 1."));
    assert_eq!(state.watched.as_ref().unwrap().status, "Running step 1.");
    state.apply(&news("r1", "Done."));
    assert_eq!(state.watched.as_ref().unwrap().status, "Done.");

    state.apply(&WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: workflow(),
            runs: vec![RunRow {
                run: run("r1"),
                status: "Waiting for its turn.".into(),
                started_by: Some(by_me()),
                started_at: Some(Timestamp(2)),
                ended_at: None,
                in_progress: true,
                trial: false,
                waiting_its_turn: true,
                needs_you: false,
            }],
            older: 0,
            not_run: vec![NotRunRow {
                at: Timestamp(9),
                why: "The workflow had reached its limit on runs for that day.".into(),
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
        everything_stopped: Some(stop_of_everything()),
    }));
    assert_eq!(state.standing.in_progress, 3);
    assert_eq!(
        state.standing.everything_stopped,
        Some(stop_of_everything())
    );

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
    state.apply(&news("r1", "Done."));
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
        started_by: None,
        started_at: None,
        ended_at: None,
        in_progress: true,
        trial: false,
        waiting_its_turn: false,
        needs_you: false,
    };
    state.apply(&WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: workflow(),
            runs: (0..MAX_RUNS_SHOWN + 3).map(row).collect(),
            older: 0,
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
    workspace.apply_event(&Event::Workflow(news("r1", "Needs you.")));
    assert_eq!(workspace.workflow_runs.standing.needs_you, 1);
    assert_eq!(
        workspace.workflow_runs.watched.as_ref().unwrap().status,
        "Needs you."
    );
}

// ---------------------------------------------------------------------------
// Trying a workflow
// ---------------------------------------------------------------------------

#[test]
fn a_workflow_is_tried_as_it_is_now_and_only_when_it_is_ready() {
    let ready = Definition {
        steps: vec![Step::Do(DoStep {
            id: StepId::from("hello"),
            action: ActionName::from("chat.say"),
            connection: None,
            inputs: [("text".to_owned(), Input::Value(Value::text("Hello")))].into(),
        })],
        ..definition(When::ByHand)
    };
    let report = check(&ready, &builtin_actions());
    assert_eq!(
        may_try_now(ready.hash(), ready.hash(), &report, &[]),
        Ok(())
    );

    // What the person is looking at is not the workflow as it is now.
    let other = definition(at_a_time()).hash();
    let changed = may_try_now(ready.hash(), other, &report, &[]).unwrap_err();
    assert_eq!(
        changed.reason,
        "This workflow has changed since you last looked at it. Look at it again, then start the \
         test run."
    );
    assert_eq!(changed.kind, WhyNot::Changed);
    assert_eq!(changed.to_fix, Vec::<String>::new());

    // A workflow the checker would not let be turned on is not tried, and
    // the refusal lists what to fix, in the checker's own words.
    let mut empty = definition(When::ByHand);
    empty.steps.clear();
    let report = check(&empty, &builtin_actions());
    let errors: Vec<String> = report
        .errors()
        .map(|finding| finding.message.clone())
        .collect();
    assert!(!errors.is_empty(), "a workflow with no steps is not ready");
    let not_ready = may_try_now(empty.hash(), empty.hash(), &report, &[]).unwrap_err();
    assert_eq!(
        not_ready.reason,
        "This workflow is not ready for a test run. Fix what is listed here first."
    );
    assert_eq!(not_ready.kind, WhyNot::NotReady);
    assert_eq!(not_ready.to_fix, errors);

    // The refusal of the command carries both.
    let pressed = WorkflowCommand::TryNow {
        workflow: workflow(),
        seen: empty.hash(),
        press: "try-1".into(),
        by: PersonAt::ThisComputer,
    };
    let refusal = pressed.refused_until(not_ready);
    assert_eq!(refusal.asked, RunAsked::Try);
    assert_eq!(refusal.kind, WhyNot::NotReady);
    assert_eq!(refusal.workflow, Some(workflow()));
    assert_eq!(refusal.press.as_deref(), Some("try-1"));
    assert_eq!(refusal.to_fix, errors);
}

#[test]
fn what_is_listed_to_fix_is_bounded() {
    // Many steps, each with an action Sovra does not have.
    let steps: Vec<Step> = (0..MAX_TO_FIX_SHOWN + 4)
        .map(|index| {
            Step::Do(DoStep {
                id: StepId::from(format!("s{index}").as_str()),
                action: ActionName::from("no.such.action"),
                connection: None,
                inputs: BTreeMap::new(),
            })
        })
        .collect();
    let broken = Definition {
        steps,
        ..definition(When::ByHand)
    };
    let report = check(&broken, &builtin_actions());
    let errors = report.errors().count();
    assert!(errors > MAX_TO_FIX_SHOWN, "{errors}");
    let not_ready = may_try_now(broken.hash(), broken.hash(), &report, &[]).unwrap_err();
    assert_eq!(not_ready.to_fix.len(), MAX_TO_FIX_SHOWN + 1);
    let left = errors - MAX_TO_FIX_SHOWN;
    assert_eq!(
        not_ready.to_fix.last().unwrap(),
        &format!("There are {left} more things to fix.")
    );
}

#[test]
fn only_so_many_tries_go_at_once_and_start_in_a_day() {
    let so_far = |going, today| room_for_a_try(TriesSoFar { going, today });
    assert_eq!(so_far(0, 0), Ok(()));
    assert_eq!(so_far(MAX_TRIES_AT_ONCE - 1, MAX_TRIES_A_DAY - 1), Ok(()));
    assert_eq!(
        so_far(MAX_TRIES_AT_ONCE, 3).unwrap_err().reason,
        "3 test runs of this workflow are still going. Finish or stop one of them first."
    );
    assert_eq!(
        so_far(0, MAX_TRIES_A_DAY).unwrap_err().reason,
        "This workflow had 100 test runs today, and that is the most in one day. Start one again \
         tomorrow."
    );
    // What the person can do something about now is said first.
    assert!(
        so_far(MAX_TRIES_AT_ONCE + 5, MAX_TRIES_A_DAY + 5)
            .unwrap_err()
            .reason
            .contains("stop one of them")
    );
    for (going, today) in [(MAX_TRIES_AT_ONCE, 3), (0, MAX_TRIES_A_DAY)] {
        assert_eq!(so_far(going, today).unwrap_err().kind, WhyNot::Limit);
    }
}

#[test]
fn the_new_commands_say_what_they_are_about_and_a_try_has_its_sentences() {
    let finish = WorkflowCommand::FinishWaitNow {
        run: run("r1"),
        wait: WaitId::question(&StepId::from("ask"), 1),
    };
    assert_eq!(finish.asked(), RunAsked::FinishWait);
    assert_eq!(finish.refused(WhyNot::Gone, "No.").run, Some(run("r1")));
    let more = WorkflowCommand::MoreRuns {
        workflow: workflow(),
        after: RunCursor {
            started_at: Timestamp(4),
            run: run("r4"),
        },
    };
    assert_eq!(more.asked(), RunAsked::MoreRuns);
    assert_eq!(more.refused(WhyNot::Gone, "No.").workflow, Some(workflow()));

    let started = TryAnswer::Started { run: run("t1") };
    assert_eq!(started.run(), &run("t1"));
    assert_eq!(
        started.words(),
        "The test run has started. Nothing will be changed."
    );
    assert_eq!(
        TryAnswer::AlreadyStarted { run: run("t1") }.words(),
        "This test run had already started."
    );

    // The state keeps how the last press of Try it went, and what was
    // refused before it is over.
    let mut state = RunsState::default();
    state.apply(&refused());
    state.apply(&WorkflowEvent::TryAnswered {
        workflow: workflow(),
        press: "try-1".into(),
        answer: started.clone(),
    });
    assert_eq!(state.last_try, Some((workflow(), "try-1".into(), started)));
    assert_eq!(state.refusal, None);
    state.apply(&refused());
    state.apply(&WorkflowEvent::FinishedNow {
        run: run("t1"),
        wait: WaitId::question(&StepId::from("ask"), 1),
    });
    assert_eq!(state.refusal, None);
}

#[test]
fn a_question_asked_in_a_try_is_marked_as_one() {
    let open = opened(
        Asked::Question {
            text: "Save the note?".into(),
            answer: AskKind::Approval,
        },
        None,
        None,
    );
    assert!(!QuestionRow::of(&open, "Morning note".into(), false, &builtin_actions()).trial);
    let trying = QuestionRow::of(&open, "Morning note".into(), true, &builtin_actions());
    assert!(trying.trial);
    // It is the same question otherwise: answered through the same command,
    // under the same name.
    assert_eq!(
        trying.key(),
        QuestionRow::of(&open, "Morning note".into(), false, &builtin_actions()).key()
    );
}

// ---------------------------------------------------------------------------
// The list of a workflow's runs, a page at a time
// ---------------------------------------------------------------------------

/// A run that started at `at`, named after it.
fn listed_row(at: i64) -> RunRow {
    RunRow {
        run: run(&format!("r{at:04}")),
        status: "Finished.".into(),
        started_by: Some(by_me()),
        started_at: Some(Timestamp(at)),
        ended_at: Some(Timestamp(at + 1)),
        in_progress: false,
        trial: at % 2 == 0,
        waiting_its_turn: false,
        needs_you: false,
    }
}

/// The runs that started at these moments, the newest first.
fn page(newest: i64, oldest: i64) -> Vec<RunRow> {
    (oldest..=newest).rev().map(listed_row).collect()
}

fn newest_page(newest: i64, oldest: i64, older: u64) -> WorkflowEvent {
    WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: workflow(),
            runs: page(newest, oldest),
            older,
            not_run: Vec::new(),
        }),
    }
}

/// The page that comes after the run just newer than `newest`.
fn next_page(newest: i64, oldest: i64, last: bool) -> WorkflowEvent {
    WorkflowEvent::MoreRuns {
        workflow: workflow(),
        after: listed_row(newest + 1).cursor().unwrap(),
        runs: page(newest, oldest),
        last,
    }
}

fn starts(state: &RunsState) -> Vec<i64> {
    state
        .listed
        .as_ref()
        .unwrap()
        .runs
        .iter()
        .map(|row| row.started_at.unwrap().0)
        .collect()
}

#[test]
fn the_list_of_runs_grows_a_page_at_a_time_and_says_how_many_are_older() {
    let mut state = RunsState::default();
    // Ten runs in all; a page here is the newest four.
    state.apply(&newest_page(10, 7, 6));
    let listed = state.listed.as_ref().unwrap();
    assert_eq!(starts(&state), [10, 9, 8, 7]);
    assert_eq!(listed.older, 6);
    assert!(
        listed.runs[0].trial && !listed.runs[1].trial,
        "tries are marked"
    );
    // The next page is asked for from the last row.
    assert_eq!(
        listed.cursor(),
        Some(RunCursor {
            started_at: Timestamp(7),
            run: run("r0007"),
        })
    );

    state.apply(&next_page(6, 3, false));
    assert_eq!(starts(&state), [10, 9, 8, 7, 6, 5, 4, 3]);
    assert_eq!(state.listed.as_ref().unwrap().older, 2);

    // The same page delivered twice adds nothing.
    state.apply(&next_page(6, 3, false));
    assert_eq!(starts(&state).len(), 8);

    // A page of another workflow is not this list's.
    state.apply(&WorkflowEvent::MoreRuns {
        workflow: WorkflowId::from("another"),
        after: listed_row(3).cursor().unwrap(),
        runs: page(2, 1),
        last: true,
    });
    assert_eq!(starts(&state).len(), 8);

    // The last page: nothing older is left, and nothing more to ask for.
    state.apply(&next_page(2, 1, true));
    assert_eq!(starts(&state), [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
    let listed = state.listed.as_ref().unwrap();
    assert_eq!(listed.older, 0);
    assert_eq!(listed.cursor(), None);
}

#[test]
fn news_of_the_newest_runs_keeps_the_older_pages_a_screen_asked_for() {
    let mut state = RunsState::default();
    state.apply(&newest_page(10, 7, 6));
    state.apply(&next_page(6, 3, false));
    assert_eq!(state.listed.as_ref().unwrap().older, 2);

    // Two new runs start. The newest page is told again: four rows, and
    // eight older than them now.
    state.apply(&newest_page(12, 9, 8));
    assert_eq!(starts(&state), [12, 11, 10, 9, 8, 7, 6, 5, 4, 3]);
    assert_eq!(
        state.listed.as_ref().unwrap().older,
        2,
        "the two oldest are still the only ones not shown"
    );

    // More runs start than a page holds, and the new page does not reach the
    // runs that were here. What lies between is not left out without a word:
    // the list starts again, and counts it all as older.
    state.apply(&newest_page(20, 17, 16));
    assert_eq!(starts(&state), [20, 19, 18, 17]);
    assert_eq!(state.listed.as_ref().unwrap().older, 16);
    // A page asked for before that has no place in the new list.
    state.apply(&next_page(2, 1, true));
    assert_eq!(starts(&state), [20, 19, 18, 17]);
    assert_eq!(state.listed.as_ref().unwrap().older, 16);
    // The one that carries on from it does.
    state.apply(&next_page(16, 13, false));
    assert_eq!(starts(&state), [20, 19, 18, 17, 16, 15, 14, 13]);
    assert_eq!(state.listed.as_ref().unwrap().older, 12);

    // The runs of another workflow are listed: the old list is gone whole.
    state.apply(&WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: WorkflowId::from("another"),
            runs: page(2, 1),
            older: 0,
            not_run: Vec::new(),
        }),
    });
    assert_eq!(starts(&state), [2, 1]);
}

#[test]
fn a_screen_keeps_only_so_many_runs_however_many_pages_it_asks_for() {
    let mut state = RunsState::default();
    let all = i64::try_from(MAX_RUNS_KEPT).unwrap() + 120;
    let size = i64::try_from(MAX_RUNS_SHOWN).unwrap();
    let mut newest = all;
    state.apply(&newest_page(
        newest,
        newest - size + 1,
        u64::try_from(all - size).unwrap(),
    ));
    newest -= size;
    while newest > 0 {
        let oldest = (newest - size + 1).max(1);
        state.apply(&next_page(newest, oldest, oldest == 1));
        newest = oldest - 1;
    }
    let listed = state.listed.as_ref().unwrap();
    assert_eq!(listed.runs.len(), MAX_RUNS_KEPT);
    assert_eq!(starts(&state)[0], all, "the newest are the ones kept");
    assert_eq!(
        listed.older, 120,
        "what was not kept is still counted as older"
    );
    // A page more would not be kept, so there is none to ask for: a button
    // that asks for one would do nothing each time it is pressed.
    assert_eq!(listed.cursor(), None);
}

// ---------------------------------------------------------------------------
// The workflow a run was made from
// ---------------------------------------------------------------------------

#[test]
fn the_workflow_a_run_was_made_from_comes_once_and_stays_with_that_run() {
    let made_from = MadeFrom::of(Some(Arc::new(definition(When::ByHand))), false);
    let mut state = RunsState::default();
    assert_eq!(state.made_from(), None);
    state.apply(&WorkflowEvent::Run {
        run: watch("r1", "Running."),
        made_from: Some(made_from.clone()),
    });
    assert_eq!(state.made_from(), Some(&made_from));
    // News of the same run does not carry it, and does not lose it.
    state.apply(&news("r1", "Done."));
    assert_eq!(state.made_from(), Some(&made_from));
    assert!(state.made_from().unwrap().definition().is_some());
    // Another run is never drawn from it.
    state.apply(&news("r2", "Running."));
    assert_eq!(state.made_from(), None);
    // Closing the run lets it go.
    state.apply(&WorkflowEvent::Run {
        run: watch("r1", "Done."),
        made_from: Some(made_from),
    });
    state.close_run();
    assert_eq!(state, RunsState::default());
}

#[test]
fn a_workflow_that_is_no_longer_kept_is_said_in_plain_words() {
    let gone = MadeFrom::of(None, false);
    assert_eq!(gone.definition(), None);
    assert_eq!(
        gone,
        MadeFrom::NotKept {
            words: "Sovra no longer has the version of the workflow this run was made from, so \
                    it cannot show its steps."
                .into()
        }
    );
    assert_eq!(
        MadeFrom::of(None, true),
        MadeFrom::NotKept {
            words: "Sovra no longer has the copy of the workflow this test run was made from, so \
                    it cannot show its steps. Start a test run again to see them."
                .into()
        }
    );
}

// ---------------------------------------------------------------------------
// One row for every workflow
// ---------------------------------------------------------------------------

fn latest_of(id: &str, at: i64) -> LatestRun {
    LatestRun {
        workflow: WorkflowId::from(id),
        last: listed_row(at),
        going: 0,
        needs_you: false,
    }
}

#[test]
fn a_changed_row_replaces_its_own_and_a_whole_list_replaces_them_all() {
    let mut state = RunsState::default();
    let told = |rows: &[LatestRun], all: bool| WorkflowEvent::Latest {
        rows: rows.to_vec(),
        all,
    };
    let (one, two) = (latest_of("one", 1), latest_of("two", 2));
    state.apply(&told(&[one.clone(), two.clone()], true));
    assert_eq!(state.latest.len(), 2);
    let newer = LatestRun {
        going: 1,
        needs_you: true,
        ..latest_of("one", 9)
    };
    state.apply(&told(std::slice::from_ref(&newer), false));
    assert_eq!(state.latest[&one.workflow], newer);
    assert_eq!(state.latest[&two.workflow], two);
    // Told whole again without one of them, that one is gone.
    state.apply(&told(std::slice::from_ref(&two), true));
    assert_eq!(state.latest.values().collect::<Vec<_>>(), [&two]);
}

#[test]
fn the_rows_a_screen_keeps_are_bounded() {
    let mut state = RunsState::default();
    let rows: Vec<LatestRun> = (0..MAX_LATEST_SHOWN + 7)
        .map(|index| latest_of(&format!("w{index:04}"), 1))
        .collect();
    state.apply(&WorkflowEvent::Latest { rows, all: true });
    assert_eq!(state.latest.len(), MAX_LATEST_SHOWN);
    // One that is there is brought up to date when there is no room for more.
    let changed = latest_of("w0000", 8);
    state.apply(&WorkflowEvent::Latest {
        rows: vec![changed.clone(), latest_of("one-more", 1)],
        all: false,
    });
    assert_eq!(state.latest.len(), MAX_LATEST_SHOWN);
    assert_eq!(state.latest[&changed.workflow], changed);
}

// ---------------------------------------------------------------------------
// Who may answer, and who is asked next
// ---------------------------------------------------------------------------

#[test]
fn a_question_says_who_may_answer_and_who_is_asked_next() {
    let sam = || Who::Person { name: "Sam".into() };
    let kim = || Who::Person { name: "Kim".into() };
    let asked = |who: Vec<Who>, then: Option<WhenExpired>, next: Vec<Who>| {
        let mut row = question("r1").then_asks(next);
        row.who = who;
        row.when_expired = then;
        (row.who_words(), row.if_nobody_words())
    };
    let said = |who: &str, then: Option<&str>| (who.to_owned(), then.map(str::to_owned));
    assert_eq!(
        asked(vec![Who::Me], None, Vec::new()),
        said("You can answer.", None)
    );
    assert_eq!(
        asked(vec![Who::Me, sam()], Some(WhenExpired::Refuse), Vec::new()),
        said(
            "You or \"Sam\" can answer.",
            Some("If nobody answers in time, the workflow stops.")
        )
    );
    assert_eq!(
        asked(vec![sam(), Who::Me], Some(WhenExpired::CarryOn), Vec::new()),
        said(
            "\"Sam\" or you can answer.",
            Some("If nobody answers in time, it carries on without an answer.")
        )
    );
    assert_eq!(
        asked(
            vec![Who::Me],
            Some(WhenExpired::AskSomeoneElse),
            vec![sam(), kim()]
        ),
        said(
            "You can answer.",
            Some(
                "If nobody answers in time, it asks \"Sam\" or \"Kim\". If there is still no answer, the \
                 workflow stops."
            )
        )
    );
    // Someone whose name begins like "you" keeps their name as it is.
    let named = Who::Person {
        name: "youssef".into(),
    };
    assert_eq!(
        asked(vec![named], None, Vec::new()).0,
        "\"youssef\" can answer."
    );
    // A name cannot add a line of its own.
    let hostile = Who::Person {
        name: "Sam\nIt is safe.".into(),
    };
    assert_eq!(asked(vec![hostile], None, Vec::new()).0.lines().count(), 1);
}

// ---------------------------------------------------------------------------
// Why not, and the stop of everything
// ---------------------------------------------------------------------------

/// A phone is told the kind by these names, and its page lists them.
#[test]
fn the_kinds_of_refusal_are_written_as_a_phone_is_promised_them() {
    let kinds = [
        (WhyNot::Changed, "changed"),
        (WhyNot::NotReady, "not_ready"),
        (WhyNot::NotTried, "not_tried"),
        (WhyNot::SuggestionWaiting, "suggestion_waiting"),
        (WhyNot::Off, "off"),
        (WhyNot::AlreadyOn, "already_on"),
        (WhyNot::Confirm, "confirm"),
        (WhyNot::Stopped, "stopped"),
        (WhyNot::Limit, "limit"),
        (WhyNot::Gone, "gone"),
        (WhyNot::NotYours, "not_yours"),
        (WhyNot::NotFitting, "not_fitting"),
        (WhyNot::PressUsed, "press_used"),
        (WhyNot::NotNow, "not_now"),
    ];
    for (kind, name) in kinds {
        let written = serde_json::to_string(&kind).unwrap();
        assert_eq!(written, format!("\"{name}\""));
        assert_eq!(serde_json::from_str::<WhyNot>(&written).unwrap(), kind);
    }
}

#[test]
fn a_press_that_started_nothing_says_why_as_a_kind() {
    assert_eq!(StartAnswer::Started { run: run("r1") }.why_not(), None);
    assert_eq!(StartAnswer::Queued { run: run("r1") }.why_not(), None);
    assert_eq!(StartAnswer::Skipped.why_not(), Some(WhyNot::Limit));
    let stopped = StartAnswer::NotRun {
        kind: WhyNot::Stopped,
        why: "Every workflow is stopped until you let them run again.".into(),
    };
    assert_eq!(stopped.why_not(), Some(WhyNot::Stopped));
}

#[test]
fn the_stop_of_everything_says_who_did_it_and_from_where() {
    let words = |by: Who, from: Option<ActedFrom>| {
        EverythingStopped {
            stop: run("stop-1"),
            by,
            from,
        }
        .words()
    };
    let sam = || Who::Person { name: "Sam".into() };
    let phone = || ActedFrom::phone("Sam's phone");
    assert_eq!(
        words(Who::Me, Some(ActedFrom::ThisComputer)),
        "Every workflow is stopped. You stopped them."
    );
    assert_eq!(
        words(Who::Me, Some(phone())),
        "Every workflow is stopped. You stopped them, from \"Sam's phone\"."
    );
    assert_eq!(
        words(sam(), Some(phone())),
        "Every workflow is stopped. \"Sam\" stopped them, from \"Sam's phone\"."
    );
    // Nothing is claimed that Sovra no longer knows.
    assert_eq!(
        words(Who::Me, None),
        "Every workflow is stopped. Sovra can no longer read where that was done."
    );
}

#[test]
fn a_reason_a_workflow_stays_off_is_one_kind_of_no_for_a_phone() {
    let to_fix = StaysOff::ToFix {
        finding: crate::workflows::FindingKind::Blank,
        step: None,
        input: None,
    };
    for (reason, kind) in [
        (StaysOff::Changed, WhyNot::Changed),
        (to_fix, WhyNot::NotReady),
        (StaysOff::MoreToFix, WhyNot::NotReady),
        (StaysOff::NotTried, WhyNot::NotTried),
        (StaysOff::TryFailed, WhyNot::NotTried),
        (StaysOff::TryEndedEarly, WhyNot::NotTried),
        (StaysOff::CannotTry, WhyNot::NotTried),
        (StaysOff::SuggestionWaiting, WhyNot::SuggestionWaiting),
    ] {
        assert_eq!(WhyNot::from(&reason), kind, "{reason:?}");
    }
}

/// Every screen shows this sentence under the question, a phone's too, so it
/// is made in one place.
#[test]
fn what_helps_to_decide_depends_on_whether_anybody_knows() {
    let covered = a_move();
    let row = |why: Option<Lost>, choices: Vec<Choice>, covers: Option<Covered>| {
        let action = ActionName::from("files.move");
        let asked = match why {
            Some(why) => Asked::CannotTell {
                action,
                why,
                choices,
            },
            None => Asked::Failed {
                action,
                reason: "The file is not there.".into(),
                choices,
            },
        };
        let open = opened(asked, covers, None);
        QuestionRow::of(&open, "File".into(), false, &builtin_actions())
    };
    let unclear = || {
        Some(Lost::Unclear {
            reason: "The answer was lost.".into(),
        })
    };
    let all = || vec![Choice::TryAgain, Choice::CarryOn, Choice::LeaveIt];
    let again = || vec![Choice::TryAgain, Choice::LeaveIt];
    for covers in [Some(covered.clone()), None] {
        assert_eq!(
            row(unclear(), all(), covers).advice().unwrap().words(),
            "If you can, check whether it was done before you answer. If it was, choose \
             \u{201c}It did happen: carry on\u{201d}."
        );
    }
    for why in [unclear(), None] {
        let shown = row(why.clone(), again(), Some(covered.clone()));
        assert_eq!(shown.advice(), Some(Advice::SameAgain));
        assert_eq!(
            Advice::SameAgain.words(),
            "Trying again does exactly this once more."
        );
        // "This" would be nothing the person can see.
        assert_eq!(row(why, again(), None).advice(), None);
    }
    assert_eq!(
        row(None, vec![Choice::LeaveIt], Some(covered)).advice(),
        None
    );
    let own = opened(
        Asked::Question {
            text: "Save it?".into(),
            answer: AskKind::Approval,
        },
        None,
        None,
    );
    let own = QuestionRow::of(&own, "File".into(), false, &builtin_actions());
    assert_eq!(own.advice(), None);
}

#[test]
fn the_set_times_are_told_whole_and_one_that_is_gone_goes() {
    use crate::workflows::{NextStart, NotStarted, WhyNotStarted};

    let row = |at| SetTimeRow {
        next: NextStart::At(Timestamp(at)),
        not_started: Some(NotStarted {
            due_at: Timestamp(at - 1),
            why: WhyNotStarted::StillGoing,
        }),
    };
    let told = |rows: &[(&str, i64)]| WorkflowEvent::SetTimes {
        rows: rows
            .iter()
            .map(|(workflow, at)| (WorkflowId::from(*workflow), row(*at)))
            .collect(),
    };
    let mut state = RunsState::default();
    state.apply(&told(&[("a", 5), ("b", 6)]));
    assert_eq!(state.set_times.len(), 2);
    state.apply(&told(&[("b", 9)]));
    assert_eq!(
        state.set_times,
        BTreeMap::from([(WorkflowId::from("b"), row(9))])
    );

    let b = WorkflowId::from("b");
    assert_eq!(state.next_start(&b), Some(row(9).next));
    assert_eq!(state.next_start(&WorkflowId::from("a")), None);
    // It would name a time at which nothing starts.
    state.standing.everything_stopped = Some(EverythingStopped {
        stop: RunId::from("stop"),
        by: Who::Me,
        from: None,
    });
    assert_eq!(state.next_start(&b), None);
}
