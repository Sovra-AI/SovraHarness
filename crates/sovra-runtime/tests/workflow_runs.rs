//! Running workflows through the runtime's `Client`: a press of **Run**, a run
//! watched step by step, a question answered, a stop, and what the bell and
//! the screens are told.
//!
//! The desk is the real one. The store for runs is the in-memory one the
//! driver's own tests use, and the runner is a script that records what it
//! was asked to do.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use sovra_core::notifications::{Notification, NotificationEvent, NotificationKind};
use sovra_core::workflow_desk::{
    DeskCommand, DeskEvent, DeskState, HelperRequest, PersonAt, Proposer, WorkflowView,
};
use sovra_core::workflow_runs::{
    QuestionKind, QuestionRow, RunAsked, RunRefusal, RunsState, StartAnswer, StopWhat,
    WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{
    ActionCall, ActionName, ActionOutcome, ActionRunner, Answer, AskKind, AskStep, DefinitionHash,
    DoStep, Edit, Input, Limits, OnExpiry, Overlap, RunEvent, RunId, SequenceRef, Slot, Step,
    StepId, StepState, Template, Value, Who, WorkflowId, WorkflowStore, builtin_actions,
};
use sovra_core::{AgentConfig, Command, Event, MemoryStore};
use sovra_runtime::workflows::DriverSettings;
use sovra_runtime::{
    Client, RuntimeServices, WorkflowActions, WorkflowServices, WorkflowStoreGiver,
    WorkflowStoreTaker, workflow_store_handoff,
};

use crate::workflow_desk::{DiskStore, Events, recv, stop, wait_ready};
use crate::workflows::support::{Disk, Life, Store};

// ---------------------------------------------------------------------------
// A runner that does what it is told and writes down what it was asked
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    action: String,
    run: RunId,
    inputs: BTreeMap<String, Value>,
}

/// Carries out every built-in action by saying it did, and keeps a list.
#[derive(Default)]
struct Script {
    calls: Mutex<Vec<Call>>,
}

impl Script {
    fn calls(&self) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn said(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|call| call.action == "chat.say")
            .filter_map(|call| match call.inputs.get("text") {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }
}

#[async_trait]
impl ActionRunner for Script {
    fn actions(&self) -> Vec<ActionName> {
        builtin_actions().names().cloned().collect()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Call {
                action: call.action.to_string(),
                run: call.run.clone(),
                inputs: call.inputs.clone(),
            });
        let result = match call.action.as_str() {
            "note.save" => Value::record([("note", Value::text("note-1"))]),
            _ => Value::record([]),
        };
        ActionOutcome::Happened { result }
    }

    async fn already_happened(&self, _: &ActionCall) -> ActionOutcome {
        ActionOutcome::CannotTell {
            reason: "This place cannot be asked.".to_owned(),
        }
    }
}

// ---------------------------------------------------------------------------
// A computer: what outlives a runtime, and the runtime started on it
// ---------------------------------------------------------------------------

fn settings() -> DriverSettings {
    DriverSettings {
        longest_nap: Duration::from_millis(40),
        retry_nap: Duration::from_millis(20),
        settle_wait: Duration::from_millis(200),
        save_pause: Duration::from_millis(2),
        start_wait: Duration::from_millis(300),
        ..DriverSettings::default()
    }
}

/// Where runs are kept and what carries actions out. Both outlive a runtime,
/// as a disk and the world do.
struct Computer {
    disk: Arc<Disk>,
    script: Arc<Script>,
    settings: DriverSettings,
    /// Where workflows themselves are kept, when they are to outlive a
    /// runtime too.
    saved: Option<(tempfile::TempDir, Arc<DiskStore>)>,
}

impl Computer {
    fn new() -> Self {
        Self {
            disk: Arc::new(Disk::default()),
            script: Arc::new(Script::default()),
            settings: settings(),
            saved: None,
        }
    }

    /// One whose workflows are still there after a restart.
    fn that_keeps_workflows() -> Self {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let store = DiskStore::at(folder.path());
        Self {
            saved: Some((folder, store)),
            ..Self::new()
        }
    }

    fn store(&self) -> Arc<dyn WorkflowStore> {
        Arc::new(Store::on(&self.disk, &Life::long()))
    }

    /// Starts Sovra and waits until it can run workflows. The driver comes
    /// up behind the runtime, and until it has, every command is answered
    /// "still starting up": a test that is not about that waits here, however
    /// busy the computer is.
    fn start(&self) -> Screen {
        let mut screen = self.start_with(WorkflowStoreTaker::ready(self.store()));
        screen.until("the driver to come up", |screen| {
            screen
                .told
                .iter()
                .any(|event| matches!(event, WorkflowEvent::Standing(_)))
                .then_some(())
        });
        screen
    }

    /// Starts Sovra with the store for runs still to be handed over.
    fn start_before_the_store(&self) -> (Screen, WorkflowStoreGiver) {
        let (giver, taker) = workflow_store_handoff();
        (self.start_with(taker), giver)
    }

    fn start_with(&self, store: WorkflowStoreTaker) -> Screen {
        let memory = self.saved.as_ref().map(|(_, saved)| {
            let saved = Arc::clone(saved);
            let factory: sovra_runtime::MemoryFactory =
                Box::new(move || Box::pin(async move { Ok(saved as Arc<dyn MemoryStore>) }));
            factory
        });
        let client = sovra_runtime::start_with_services(
            "9.9.9",
            AgentConfig::default(),
            RuntimeServices {
                memory,
                workflows: Some(WorkflowServices {
                    store,
                    actions: WorkflowActions::Runner(
                        Arc::clone(&self.script) as Arc<dyn ActionRunner>
                    ),
                    settings: self.settings,
                }),
                ..RuntimeServices::default()
            },
        )
        .expect("the runtime starts");
        Screen::of(client)
    }
}

/// What a person's screen would show: every event folded by the reducers the
/// screens use, and the events about runs in the order they came.
struct Screen {
    client: Client,
    events: Events,
    runs: RunsState,
    desk: DeskState,
    bell: Vec<Notification>,
    told: Vec<WorkflowEvent>,
    read: usize,
}

impl Screen {
    fn of(client: Client) -> Self {
        let events = client.events();
        wait_ready(&events);
        Self {
            client,
            events,
            runs: RunsState::default(),
            desk: DeskState::default(),
            bell: Vec::new(),
            told: Vec::new(),
            read: 0,
        }
    }

    /// Reads one event and folds it into what the screen shows.
    fn take_one(&mut self) -> Event {
        let event = recv(&self.events);
        match &event {
            Event::Workflow(event) => {
                self.runs.apply(event);
                self.told.push(event.clone());
            }
            Event::WorkflowDesk(event) => self.desk.apply(event),
            Event::Notifications(NotificationEvent::Inbox(inbox)) => {
                self.bell = inbox.items().to_vec();
            }
            _ => {}
        }
        event
    }

    /// Reads events until `look` finds what it is after in what the screen
    /// shows. `_what` says what that is, for whoever reads a test that hangs
    /// here: the wait itself fails when the runtime goes quiet.
    fn until<T>(&mut self, _what: &str, look: impl Fn(&Self) -> Option<T>) -> T {
        loop {
            if let Some(found) = look(self) {
                return found;
            }
            self.take_one();
        }
    }

    /// The next event about runs that `pick` takes, skipping the others.
    fn next<T>(&mut self, pick: impl Fn(&WorkflowEvent) -> Option<T>) -> T {
        loop {
            while self.read < self.told.len() {
                self.read += 1;
                if let Some(found) = pick(&self.told[self.read - 1]) {
                    return found;
                }
            }
            self.take_one();
        }
    }

    fn refusal(&mut self) -> RunRefusal {
        self.next(|event| match event {
            WorkflowEvent::Refused(refusal) => Some(refusal.clone()),
            _ => None,
        })
    }

    fn desk(&mut self, command: DeskCommand) -> DeskEvent {
        self.client
            .send(Command::WorkflowDesk(command))
            .expect("the runtime takes desk commands");
        loop {
            if let Event::WorkflowDesk(event) = self.take_one() {
                return event;
            }
        }
    }

    fn send(&self, command: WorkflowCommand) {
        self.client
            .send(Command::Workflow(command))
            .expect("the runtime takes run commands");
    }

    /// Makes a workflow with these steps, as the person would.
    fn build(&mut self, title: &str, steps: Vec<Step>) -> Box<WorkflowView> {
        let DeskEvent::Created { view, .. } = self.desk(DeskCommand::CreateDraft {
            request_id: 1,
            title: title.into(),
            description: String::new(),
            by: Proposer::Person,
        }) else {
            panic!("a workflow is made");
        };
        let edits = steps
            .into_iter()
            .enumerate()
            .map(|(index, step)| Edit::AddStep {
                at: Slot::new(SequenceRef::Top, index),
                step,
            })
            .collect();
        self.change(&view.id, edits)
    }

    fn change(&mut self, id: &WorkflowId, edits: Vec<Edit>) -> Box<WorkflowView> {
        match self.desk(DeskCommand::ApplyEdits {
            id: id.clone(),
            edits,
            by: Proposer::Person,
        }) {
            DeskEvent::Changed { view, .. } => view,
            other => panic!("the person's change is made: {other:?}"),
        }
    }

    fn turn_on(&mut self, view: &WorkflowView) -> Box<WorkflowView> {
        match self.desk(DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: PersonAt::ThisComputer,
        }) {
            DeskEvent::TurnedOn { view } => view,
            other => panic!("turned on: {other:?}"),
        }
    }

    /// A workflow that is on: it says "Starting", asks "Go ahead?", then
    /// says "Done".
    fn asking_workflow(&mut self, title: &str) -> Box<WorkflowView> {
        let made = self.build(
            title,
            vec![say("first", "Starting"), ask("ask"), say("last", "Done")],
        );
        self.turn_on(&made)
    }

    fn press(&self, view: &WorkflowView, press: &str) {
        self.run(&view.id, view.hash, press, false);
    }

    fn run(&self, id: &WorkflowId, seen: DefinitionHash, press: &str, scheduled_too: bool) {
        self.send(WorkflowCommand::RunNow {
            workflow: id.clone(),
            seen,
            press: press.into(),
            by: PersonAt::ThisComputer,
            scheduled_too,
        });
    }

    fn start_answer(&mut self) -> StartAnswer {
        self.next(|event| match event {
            WorkflowEvent::StartAnswered { answer, .. } => Some(answer.clone()),
            _ => None,
        })
    }

    /// Presses **Run** and gives back the run that started.
    fn started(&mut self, view: &WorkflowView, press: &str) -> RunId {
        self.press(view, press);
        match self.start_answer() {
            StartAnswer::Started { run } => run,
            other => panic!("the run starts: {other:?}"),
        }
    }

    /// The question `run` is waiting on, once the screen shows it.
    fn question(&mut self, run: &RunId) -> QuestionRow {
        let run = run.clone();
        self.until("the run to ask", move |screen| {
            screen
                .runs
                .questions
                .iter()
                .find(|question| question.run == run)
                .cloned()
        })
    }

    fn answer(&self, question: &QuestionRow, answer: Answer) {
        self.send(WorkflowCommand::Answer {
            run: question.run.clone(),
            wait: question.wait.clone(),
            answer,
            content: question.content,
            by: PersonAt::ThisComputer,
        });
    }

    /// Waits until the watched run is `run` and has ended, and gives back
    /// where it stands.
    fn ended(&mut self, run: &RunId) -> String {
        let run = run.clone();
        self.until("the run to end", move |screen| {
            screen
                .runs
                .watched
                .as_ref()
                .filter(|watched| watched.run == run && !watched.in_progress)
                .map(|watched| watched.status.clone())
        })
    }

    fn quiet(&mut self) {
        self.until("nothing left in progress", |screen| {
            (screen.runs.standing.in_progress == 0).then_some(())
        });
    }

    fn close(self) {
        stop(&self.client, &self.events);
    }
}

// ---------------------------------------------------------------------------
// Building workflows
// ---------------------------------------------------------------------------

fn say(name: &str, text: &str) -> Step {
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from("chat.say"),
        connection: None,
        inputs: [("text".to_owned(), Input::Value(Value::text(text)))].into(),
    })
}

/// A yes-or-no question to the person, open for ten minutes. Silence is no.
fn ask(name: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from(name),
        question: Template::plain("Go ahead?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 10 * 60_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn kinds(disk: &Disk, run: &RunId) -> Vec<&'static str> {
    crate::workflows::support::kinds(&disk.events(run))
}

// ---------------------------------------------------------------------------
// Run, watch, answer, finish
// ---------------------------------------------------------------------------

#[test]
fn a_workflow_is_run_by_hand_watched_answered_and_finishes() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Morning note");

    screen.press(&on, "press-1");
    let WorkflowEvent::StartAnswered {
        workflow,
        press,
        answer: StartAnswer::Started { run },
    } = screen
        .next(|event| matches!(event, WorkflowEvent::StartAnswered { .. }).then(|| event.clone()))
    else {
        panic!("the run starts");
    };
    assert_eq!((workflow, press.as_str()), (on.id.clone(), "press-1"));

    // The run that was started is the one watched, with no further asking.
    let question = screen.question(&run);
    assert_eq!(question.title, "Morning note");
    assert_eq!(question.words, "Go ahead?");
    assert_eq!(question.kind, QuestionKind::YesOrNo);
    assert_eq!(question.workflow, on.id);
    assert!(question.expires_at.is_some());
    let watched = screen.until("the run to be shown waiting", |screen| {
        screen.runs.watched.clone().filter(|watched| {
            watched
                .steps
                .iter()
                .any(|step| step.state == StepState::NeedsYou)
        })
    });
    assert_eq!(watched.run, run);
    assert_eq!(watched.title, "Morning note");
    assert_eq!(watched.definition, Some(on.hash));
    assert!(watched.in_progress);
    let states: Vec<StepState> = watched.steps.iter().map(|step| step.state).collect();
    assert_eq!(
        states,
        [StepState::Done, StepState::NeedsYou, StepState::NotReached]
    );
    assert_eq!(computer.script.said(), ["Starting"]);

    // How things stand, for the bell and for staying alive.
    screen.until("the standing to show the question", |screen| {
        let standing = &screen.runs.standing;
        (standing.in_progress == 1 && standing.needs_you == 1 && standing.questions == 1)
            .then_some(())
    });
    let item = screen.until("the bell to say a workflow needs the person", |screen| {
        screen.bell.first().cloned()
    });
    assert_eq!(item.title, "Morning note needs you");
    assert_eq!(item.body, "Go ahead?");
    assert_eq!(item.kind, NotificationKind::Workflow);
    assert!(!item.read);

    // Asking for the questions again neither adds an item nor changes it.
    screen.send(WorkflowCommand::ListQuestions);
    let questions = screen.next(|event| match event {
        WorkflowEvent::Questions { questions, .. } if !questions.is_empty() => {
            Some(questions.clone())
        }
        _ => None,
    });
    let again = screen.next(|event| match event {
        WorkflowEvent::Questions { questions, .. } => Some(questions.clone()),
        _ => None,
    });
    assert_eq!(
        questions, again,
        "the same question read again is the same row"
    );
    assert_eq!(screen.bell.len(), 1);

    screen.answer(&question, Answer::Yes);
    screen.next(|event| match event {
        WorkflowEvent::Answered { run: answered, .. } if *answered == run => Some(()),
        _ => None,
    });
    let status = screen.ended(&run);
    assert_ne!(status, "");
    let watched = screen.runs.watched.clone().unwrap();
    assert!(
        watched
            .steps
            .iter()
            .all(|step| step.state == StepState::Done)
    );
    assert_eq!(computer.script.said(), ["Starting", "Done"]);
    assert_eq!(
        kinds(&computer.disk, &run),
        [
            "started",
            "planned",
            "finished-step",
            "asked",
            "answered",
            "planned",
            "finished-step",
            "ended"
        ]
    );

    // Nothing waits any more: the question's row and its bell item are gone.
    screen.until("the question to leave the screen and the bell", |screen| {
        (screen.runs.questions.is_empty()
            && screen.bell.is_empty()
            && screen.runs.standing.in_progress == 0
            && screen.runs.standing.needs_you == 0)
            .then_some(())
    });
    screen.close();
}

#[test]
fn a_no_ends_the_run_and_what_came_after_the_question_is_not_done() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Ask first");
    let run = screen.started(&on, "press-1");
    let question = screen.question(&run);
    screen.answer(&question, Answer::No);
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Starting"], "nothing after the no");
    let last = &screen.runs.watched.as_ref().unwrap().steps[2];
    assert_eq!(last.state, StepState::NotReached);
    screen.close();
}

// ---------------------------------------------------------------------------
// When a press is refused
// ---------------------------------------------------------------------------

#[test]
fn a_press_is_refused_unless_the_workflow_is_on_and_is_what_the_person_sees() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Greet", vec![say("hello", "Hello")]);

    // Never turned on.
    screen.press(&made, "press-1");
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::Run);
    assert_eq!(refused.workflow, Some(made.id.clone()));
    assert_eq!(refused.press.as_deref(), Some("press-1"));
    assert_eq!(
        refused.reason,
        "This workflow is off. Turn it on before you run it."
    );

    // On, and the person is looking at a working copy that is not in use.
    let on = screen.turn_on(&made);
    let changed = screen.change(
        &on.id,
        vec![Edit::Rename {
            title: Some("Greet warmly".into()),
            description: None,
        }],
    );
    screen.press(&changed, "press-2");
    assert_eq!(
        screen.refusal().reason,
        "What you are looking at is not the version of this workflow that is in use. Turn it \
         on as it is now, then run it."
    );

    // A press with no name of its own cannot be told from another.
    screen.run(&on.id, on.hash, "  ", false);
    assert_eq!(
        screen.refusal().reason,
        "Sovra could not tell this press of Run from another. Press Run again."
    );

    // A workflow that is not there.
    screen.run(&WorkflowId::from("art-0-0"), on.hash, "press-3", false);
    assert_eq!(screen.refusal().reason, "That workflow is no longer here.");

    // Turned off again.
    assert!(matches!(
        screen.desk(DeskCommand::TurnOff { id: on.id.clone() }),
        DeskEvent::TurnedOff { .. }
    ));
    screen.press(&on, "press-4");
    assert_eq!(
        screen.refusal().reason,
        "This workflow is off. Turn it on before you run it."
    );
    assert_eq!(computer.script.calls(), Vec::new(), "nothing was ever run");
    assert_eq!(computer.disk.runs(), Vec::new());
    screen.close();
}

#[test]
fn a_workflow_that_starts_at_a_time_runs_by_hand_only_when_the_person_says_so() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Every weekday", vec![say("hello", "Hello")]);
    let when =
        serde_json::from_str(r#"{"at_a_time":{"cadence":{"weekdays":{"hour":9,"minute":0}}}}"#)
            .unwrap();
    let timed = screen.change(&made.id, vec![Edit::SetWhen { when }]);
    let on = screen.turn_on(&timed);

    screen.press(&on, "press-1");
    assert_eq!(
        screen.refusal().reason,
        "This workflow starts by itself at its time. To run it now as well, choose Run now."
    );
    screen.run(&on.id, on.hash, "press-2", true);
    let StartAnswer::Started { run } = screen.start_answer() else {
        panic!("the person chose to run it now");
    };
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Hello"]);
    screen.close();
}

// ---------------------------------------------------------------------------
// Every way a press can go
// ---------------------------------------------------------------------------

#[test]
fn the_same_press_delivered_twice_starts_one_run() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Once");
    let run = screen.started(&on, "press-1");
    screen.question(&run);

    screen.press(&on, "press-1");
    assert_eq!(
        screen.start_answer(),
        StartAnswer::AlreadyStarted { run: run.clone() }
    );
    assert_eq!(computer.disk.runs(), [run]);
    assert_eq!(computer.script.said(), ["Starting"]);
    screen.close();
}

#[test]
fn a_second_run_is_skipped_queued_or_not_run_as_the_workflows_limits_say() {
    let computer = Computer::new();
    let mut screen = computer.start();

    // A new workflow skips a run while one is going.
    let skipping = screen.asking_workflow("Skips");
    let first = screen.started(&skipping, "press-1");
    screen.question(&first);
    screen.press(&skipping, "press-2");
    let skipped = screen.start_answer();
    assert_eq!(skipped, StartAnswer::Skipped);
    assert_eq!(
        skipped.words(),
        "A run of this workflow is still going, so this one was skipped."
    );

    // One set to queue records the run and has it wait its turn.
    let made = screen.build("Queues", vec![say("first", "Starting"), ask("ask")]);
    let queueing = screen.change(
        &made.id,
        vec![Edit::SetLimits {
            limits: Limits {
                overlap: Overlap::Queue,
                runs_per_day: 2,
                ..Limits::starter()
            },
        }],
    );
    let queueing = screen.turn_on(&queueing);
    let going = screen.started(&queueing, "press-3");
    screen.question(&going);
    screen.press(&queueing, "press-4");
    let StartAnswer::Queued { run: waiting } = screen.start_answer() else {
        panic!("the second run waits its turn");
    };
    assert_ne!(waiting, going);
    // The press watches the run it belongs to, which says it is waiting.
    let watched = screen.until("the waiting run to be shown", |screen| {
        screen
            .runs
            .watched
            .clone()
            .filter(|watched| watched.run == waiting)
    });
    assert!(watched.waiting_its_turn);
    assert_eq!(watched.status, "Waiting for its turn.");

    // A third today is past the workflow's daily limit: it is not run, and
    // is listed with the reason.
    screen.press(&queueing, "press-5");
    let StartAnswer::NotRun { why } = screen.start_answer() else {
        panic!("the daily limit holds");
    };
    assert_eq!(
        why,
        "This workflow has reached its limit on runs for today."
    );

    screen.send(WorkflowCommand::ListRuns {
        workflow: queueing.id.clone(),
    });
    let listed = screen.next(|event| match event {
        WorkflowEvent::Runs { runs } if runs.not_run.len() == 1 && runs.runs.len() == 2 => {
            Some(runs.clone())
        }
        _ => None,
    });
    assert_eq!(listed.workflow, queueing.id);
    assert_eq!(listed.not_run[0].why, why);
    let going_row = listed.runs.iter().find(|row| row.run == going).unwrap();
    assert!(going_row.needs_you && !going_row.waiting_its_turn);
    let waiting_row = listed.runs.iter().find(|row| row.run == waiting).unwrap();
    assert!(waiting_row.waiting_its_turn && !waiting_row.needs_you);
    assert_eq!(waiting_row.status, "Waiting for its turn.");
    screen.close();
}

// ---------------------------------------------------------------------------
// Stopping
// ---------------------------------------------------------------------------

#[test]
fn one_run_is_stopped_and_starts_nothing_more() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Stop me");
    let run = screen.started(&on, "press-1");
    screen.question(&run);

    screen.send(WorkflowCommand::StopRun {
        run: run.clone(),
        by: PersonAt::ThisComputer,
    });
    let (what, stopped) = screen.next(|event| match event {
        WorkflowEvent::Stopped { what, stopped, .. } => Some((what.clone(), stopped.clone())),
        _ => None,
    });
    assert_eq!(what, StopWhat::Run(run.clone()));
    assert_eq!(stopped, std::slice::from_ref(&run));
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Starting"]);
    assert!(kinds(&computer.disk, &run).contains(&"stopped"));
    screen.until("the question to go with its run", |screen| {
        (screen.runs.questions.is_empty() && screen.bell.is_empty()).then_some(())
    });

    // Stopping it again, or a run that never was, is said plainly.
    screen.send(WorkflowCommand::StopRun {
        run: RunId::from("no-such-run"),
        by: PersonAt::ThisComputer,
    });
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::StopRun);
    assert_eq!(refused.run, Some(RunId::from("no-such-run")));
    assert_ne!(refused.reason, "");
    screen.close();
}

#[test]
fn every_run_of_a_workflow_is_stopped_and_the_others_carry_on() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let stopped_one = screen.asking_workflow("Stopped");
    let other_one = screen.asking_workflow("Left alone");
    let stopped_run = screen.started(&stopped_one, "press-1");
    let other_run = screen.started(&other_one, "press-2");
    screen.question(&stopped_run);
    let other_question = screen.question(&other_run);

    screen.send(WorkflowCommand::StopWorkflow {
        workflow: stopped_one.id.clone(),
        by: PersonAt::ThisComputer,
    });
    let (what, stopped) = screen.next(|event| match event {
        WorkflowEvent::Stopped { what, stopped, .. } => Some((what.clone(), stopped.clone())),
        _ => None,
    });
    assert_eq!(what, StopWhat::Workflow(stopped_one.id.clone()));
    assert_eq!(stopped, [stopped_run]);
    screen.until("one run to be left", |screen| {
        (screen.runs.standing.in_progress == 1).then_some(())
    });
    // Stopping a workflow's runs does not turn it off: it can run again.
    let again = screen.started(&stopped_one, "press-3");
    screen.question(&again);

    screen.answer(&other_question, Answer::Yes);
    screen.send(WorkflowCommand::OpenRun {
        run: other_run.clone(),
    });
    screen.ended(&other_run);
    screen.close();
}

#[test]
fn everything_is_stopped_until_the_person_lets_workflows_run_again_and_a_restart_keeps_it() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Stop everything");
    let run = screen.started(&on, "press-1");
    screen.question(&run);

    screen.send(WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    });
    let (what, stopped, not_remembered) = screen.next(|event| match event {
        WorkflowEvent::Stopped {
            what,
            stopped,
            not_remembered,
            ..
        } => Some((what.clone(), stopped.clone(), not_remembered.clone())),
        _ => None,
    });
    assert_eq!(what, StopWhat::Everything);
    assert_eq!(stopped, [run]);
    assert_eq!(not_remembered, None, "it is written down");
    screen.until("everything to be shown as stopped", |screen| {
        let standing = &screen.runs.standing;
        (standing.everything_stopped == Some(Who::Me) && standing.in_progress == 0).then_some(())
    });

    // A press now is not run, and says why.
    screen.press(&on, "press-2");
    assert_eq!(
        screen.start_answer(),
        StartAnswer::NotRun {
            why: "Every workflow is stopped until you let them run again.".into()
        }
    );
    screen.close();

    // It holds after Sovra is closed and opened again.
    let mut screen = computer.start();
    screen.until("the stop to be there after a restart", |screen| {
        (screen.runs.standing.everything_stopped == Some(Who::Me)).then_some(())
    });
    screen.press(&on, "press-3");
    assert!(matches!(screen.start_answer(), StartAnswer::NotRun { .. }));

    screen.send(WorkflowCommand::ResumeEverything);
    screen.next(|event| matches!(event, WorkflowEvent::Resumed).then_some(()));
    screen.until("workflows to be let run again", |screen| {
        screen
            .runs
            .standing
            .everything_stopped
            .is_none()
            .then_some(())
    });
    let run = screen.started(&on, "press-4");
    screen.question(&run);
    screen.close();
}

// ---------------------------------------------------------------------------
// Answers that are refused
// ---------------------------------------------------------------------------

#[test]
fn an_answer_to_another_question_or_a_second_answer_is_refused_and_runs_nothing() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Answer me");
    let run = screen.started(&on, "press-1");
    let question = screen.question(&run);

    // The hash of something else: not the question the person was shown.
    screen.send(WorkflowCommand::Answer {
        run: run.clone(),
        wait: question.wait.clone(),
        answer: Answer::Yes,
        content: sovra_core::group::ContentHash([9; 32]),
        by: PersonAt::ThisComputer,
    });
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::Answer);
    assert_eq!(refused.run, Some(run.clone()));
    assert_eq!(
        refused.reason,
        "What was asked is not what this answer was given to."
    );
    assert_eq!(
        computer.script.said(),
        ["Starting"],
        "no step ran because of it"
    );

    // An answer of the wrong kind for a yes-or-no question.
    screen.answer(
        &question,
        Answer::Choice {
            option: "Maybe".into(),
        },
    );
    assert_eq!(
        screen.refusal().reason,
        "That answer does not fit the question."
    );

    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    // The question is answered. A second answer has nothing to answer.
    screen.answer(&question, Answer::Yes);
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::Answer);
    assert_eq!(computer.script.said(), ["Starting", "Done"]);
    screen.close();
}

// ---------------------------------------------------------------------------
// Turning off, and turning on a new version
// ---------------------------------------------------------------------------

#[test]
fn turning_a_workflow_off_stops_its_runs_and_no_new_one_starts() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Turned off");
    let run = screen.started(&on, "press-1");
    screen.question(&run);

    assert!(matches!(
        screen.desk(DeskCommand::TurnOff { id: on.id.clone() }),
        DeskEvent::TurnedOff { .. }
    ));
    let (what, stopped) = screen.next(|event| match event {
        WorkflowEvent::Stopped { what, stopped, .. } => Some((what.clone(), stopped.clone())),
        _ => None,
    });
    assert_eq!(what, StopWhat::TurnedOff(on.id.clone()));
    assert_eq!(stopped, std::slice::from_ref(&run));
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Starting"]);
    screen.until("its question to go", |screen| {
        (screen.runs.questions.is_empty() && screen.bell.is_empty()).then_some(())
    });

    screen.press(&on, "press-2");
    assert_eq!(
        screen.refusal().reason,
        "This workflow is off. Turn it on before you run it."
    );
    assert_eq!(computer.disk.runs().len(), 1);
    screen.close();
}

#[test]
fn a_run_finishes_on_the_version_it_started_with_when_a_new_one_is_turned_on() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let first = screen.asking_workflow("First version");
    let run = screen.started(&first, "press-1");
    let question = screen.question(&run);

    // The last step now says something else, and that version is turned on.
    let changed = screen.change(
        &first.id,
        vec![Edit::SetInput {
            step: StepId::from("last"),
            input: "text".into(),
            give: Input::Value(Value::text("Done, the new way")),
        }],
    );
    let second = screen.turn_on(&changed);
    assert_ne!(second.hash, first.hash);

    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    assert_eq!(
        computer.script.said(),
        ["Starting", "Done"],
        "the run kept to what it started with"
    );
    assert_eq!(
        screen.runs.watched.as_ref().unwrap().definition,
        Some(first.hash)
    );

    // A new press runs the new version.
    let run = screen.started(&second, "press-2");
    let question = screen.question(&run);
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    assert_eq!(
        computer.script.said(),
        ["Starting", "Done", "Starting", "Done, the new way"]
    );
    // The first version cannot be asked for any more: it is not in use.
    screen.press(&first, "press-3");
    assert!(screen.refusal().reason.contains("not the version"));
    screen.close();
}

// ---------------------------------------------------------------------------
// Looking at a run
// ---------------------------------------------------------------------------

#[test]
fn a_run_that_is_not_there_cannot_be_opened_and_says_so() {
    let computer = Computer::new();
    let mut screen = computer.start();
    screen.send(WorkflowCommand::OpenRun {
        run: RunId::from("no-such-run"),
    });
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::OpenRun);
    assert_eq!(refused.reason, "That run is no longer here.");

    // A workflow with no runs lists none.
    let on = screen.asking_workflow("Quiet");
    screen.send(WorkflowCommand::ListRuns {
        workflow: on.id.clone(),
    });
    let listed = screen.next(|event| match event {
        WorkflowEvent::Runs { runs } => Some(runs.clone()),
        _ => None,
    });
    assert_eq!((listed.runs.len(), listed.not_run.len()), (0, 0));
    screen.close();
}

// ---------------------------------------------------------------------------
// Many notices, few events
// ---------------------------------------------------------------------------

/// How many times the screens were told about one run.
fn told_about(screen: &Screen, run: &RunId) -> usize {
    screen
        .told
        .iter()
        .filter(|event| matches!(event, WorkflowEvent::Run { run: watched } if watched.run == *run))
        .count()
}

#[test]
fn a_run_that_writes_many_entries_at_once_is_told_a_few_times() {
    let computer = Computer::new();
    let mut screen = computer.start();
    // Nine lines: a new workflow may use one action ten times in a run.
    let steps: Vec<Step> = (0..9)
        .map(|index| say(&format!("say-{index}"), &format!("Line {index}")))
        .collect();
    let made = screen.build("Chatty", steps);
    let on = screen.turn_on(&made);

    let run = screen.started(&on, "press-1");
    screen.ended(&run);
    screen.quiet();
    assert_eq!(computer.script.said().len(), 9);
    let entries = computer.disk.events(&run).len();
    assert_eq!(entries, 20, "a start, two for each step, an end");
    let told = told_about(&screen, &run);
    assert!(
        (1..=4).contains(&told),
        "{entries} entries were told as {told} events"
    );
    let watched = screen.runs.watched.clone().unwrap();
    assert_eq!(watched.entries, 20);
    assert!(
        watched
            .steps
            .iter()
            .all(|step| step.state == StepState::Done)
    );
    screen.close();
}

#[test]
fn notices_that_were_missed_are_made_up_for_by_reading_again() {
    // A driver that keeps one notice: whoever listens falls behind at once.
    let mut computer = Computer::new();
    computer.settings.notices_kept = 1;
    let mut screen = computer.start();
    let steps: Vec<Step> = (0..9)
        .map(|index| say(&format!("say-{index}"), "Line"))
        .chain([ask("ask")])
        .collect();
    let made = screen.build("Chatty, then asks", steps);
    let on = screen.turn_on(&made);

    let run = screen.started(&on, "press-1");
    // Whatever was missed on the way, what the screen ends up showing is
    // what the run is: nine lines said, and waiting for the person.
    let question = screen.question(&run);
    let watched = screen.until("the watched run to be where the run is", |screen| {
        screen
            .runs
            .watched
            .clone()
            .filter(|watched| watched.entries == 20)
    });
    assert_eq!(
        watched
            .steps
            .iter()
            .filter(|step| step.state == StepState::Done)
            .count(),
        9
    );
    assert_eq!(watched.steps[9].state, StepState::NeedsYou);
    screen.until("the standing to be right", |screen| {
        (screen.runs.standing.in_progress == 1 && screen.runs.standing.needs_you == 1).then_some(())
    });
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    screen.quiet();
    screen.close();
}

// ---------------------------------------------------------------------------
// Starting up
// ---------------------------------------------------------------------------

#[test]
fn a_command_that_arrives_before_the_driver_is_up_is_told_to_try_again() {
    let computer = Computer::new();
    let (mut screen, giver) = computer.start_before_the_store();
    // The app is up and the desk works: a workflow can be made and turned on.
    let on = screen.asking_workflow("Early");

    let every_command = [
        WorkflowCommand::RunNow {
            workflow: on.id.clone(),
            seen: on.hash,
            press: "press-1".into(),
            by: PersonAt::ThisComputer,
            scheduled_too: false,
        },
        WorkflowCommand::StopRun {
            run: RunId::from("r"),
            by: PersonAt::ThisComputer,
        },
        WorkflowCommand::StopWorkflow {
            workflow: on.id.clone(),
            by: PersonAt::ThisComputer,
        },
        WorkflowCommand::StopEverything {
            by: PersonAt::ThisComputer,
        },
        WorkflowCommand::ResumeEverything,
        WorkflowCommand::OpenRun {
            run: RunId::from("r"),
        },
        WorkflowCommand::ListRuns {
            workflow: on.id.clone(),
        },
        WorkflowCommand::ListQuestions,
    ];
    for command in every_command {
        let asked = command.asked();
        screen.send(command);
        let refused = screen.refusal();
        assert_eq!(refused.asked, asked);
        assert_eq!(
            refused.reason,
            "Sovra is still starting up. Try again in a moment."
        );
    }
    assert_eq!(computer.disk.runs(), Vec::new(), "nothing was started");

    // The store arrives, the driver comes up, and the same press works.
    giver.give(computer.store());
    screen.until("the driver to come up", |screen| {
        screen
            .told
            .iter()
            .any(|event| matches!(event, WorkflowEvent::Standing(_)))
            .then_some(())
    });
    let run = screen.started(&on, "press-1");
    screen.question(&run);
    screen.close();
}

#[test]
fn a_run_opened_while_sovra_starts_up_is_shown_once_it_is_up() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Left waiting");
    let left = screen.started(&on, "press-1");
    screen.question(&left);
    screen.close();

    // Sovra starts again, and a screen opens the run before the driver is up.
    let (mut screen, giver) = computer.start_before_the_store();
    screen.send(WorkflowCommand::OpenRun { run: left.clone() });
    assert_eq!(
        screen.refusal().reason,
        "Sovra is still starting up. Try again in a moment."
    );
    assert!(screen.runs.watched.is_none());

    // The driver comes up, and the run is shown without being asked for again.
    giver.give(computer.store());
    screen.until("the run that was opened early to be shown", |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == left && watched.in_progress)
            .map(|_| ())
    });
    screen.close();
}

#[test]
fn a_start_while_unfinished_runs_are_still_being_read_back_is_told_to_try_again() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Left unfinished");
    let left = screen.started(&on, "press-1");
    screen.question(&left);
    screen.close();

    // Sovra starts again, and the run it left cannot be read back yet.
    computer.disk.break_loads(true);
    let mut screen = computer.start();
    screen.press(&on, "press-2");
    assert_eq!(
        screen.refusal().reason,
        "Sovra is still starting up. Try again in a moment."
    );
    assert_eq!(
        computer.disk.runs(),
        std::slice::from_ref(&left),
        "nothing new was started"
    );

    // Once it is read back and taken over, the run it left is counted: a new
    // one is skipped.
    computer.disk.break_loads(false);
    screen.send(WorkflowCommand::OpenRun { run: left.clone() });
    screen.until("the run that was left to be taken over", |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == left && watched.entries == 5)
            .map(|_| ())
    });
    let question = screen.question(&left);
    screen.press(&on, "press-2");
    assert_eq!(screen.start_answer(), StartAnswer::Skipped);
    // And the run that was left is answered and finishes.
    screen.answer(&question, Answer::Yes);
    screen.ended(&left);
    assert_eq!(computer.script.said(), ["Starting", "Done"]);
    screen.close();
}

#[test]
fn a_copy_of_sovra_that_cannot_run_workflows_says_so() {
    // No store and no runner were handed over at all.
    let client = sovra_runtime::start("9.9.9").expect("the runtime starts");
    let mut screen = Screen::of(client);
    screen.send(WorkflowCommand::ListQuestions);
    assert_eq!(
        screen.refusal().reason,
        "This copy of Sovra cannot run workflows."
    );
    screen.close();

    // A store was promised and whoever was to open it went away.
    let computer = Computer::new();
    let (mut screen, giver) = computer.start_before_the_store();
    drop(giver);
    let said = loop {
        screen.send(WorkflowCommand::ListQuestions);
        let reason = screen.refusal().reason;
        // Until the runtime has seen that no store is coming, it is "still
        // starting up".
        if reason != "Sovra is still starting up. Try again in a moment." {
            break reason;
        }
    };
    assert_eq!(
        said,
        "Sovra could not open where it keeps workflow runs, so workflows cannot run. Restart \
         Sovra to try again."
    );
    screen.close();
}

#[test]
fn a_workflow_turned_off_before_the_driver_was_up_has_its_runs_stopped_once_it_is() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Off while starting");
    let run = screen.started(&on, "press-1");
    screen.question(&run);
    screen.close();

    let (mut screen, giver) = computer.start_before_the_store();
    assert!(matches!(
        screen.desk(DeskCommand::TurnOff { id: on.id.clone() }),
        DeskEvent::TurnedOff { .. }
    ));
    giver.give(computer.store());
    let (what, stopped) = screen.next(|event| match event {
        WorkflowEvent::Stopped { what, stopped, .. } => Some((what.clone(), stopped.clone())),
        _ => None,
    });
    assert_eq!(what, StopWhat::TurnedOff(on.id.clone()));
    assert_eq!(stopped, std::slice::from_ref(&run));
    screen.quiet();
    assert!(matches!(
        computer.disk.events(&run).last(),
        Some(RunEvent::Finished { .. })
    ));
    screen.close();
}

#[test]
fn a_run_left_waiting_is_there_after_a_restart_and_is_answered_then() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Across a restart");
    let run = screen.started(&on, "press-1");
    let asked = screen.question(&run);
    screen.close();

    let mut screen = computer.start();
    // Nobody asked: the questions and the standing are told when Sovra is up.
    let question = screen.question(&run);
    assert_eq!(question, asked, "the same question, with the same hash");
    screen.until("the bell to have it again", |screen| {
        (screen.bell.len() == 1 && screen.runs.standing.needs_you == 1).then_some(())
    });
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Starting", "Done"]);
    assert_eq!(
        kinds(&computer.disk, &run)
            .iter()
            .filter(|kind| **kind == "resumed")
            .count(),
        1
    );
    screen.close();
}

// ---------------------------------------------------------------------------
// Only a person
// ---------------------------------------------------------------------------

#[test]
fn nothing_the_helper_can_send_starts_stops_or_answers_a_run() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Not the helper's to run");
    let run = screen.started(&on, "press-1");
    screen.question(&run);
    let told_before = screen.told.len();

    let requests = [
        HelperRequest::List,
        HelperRequest::Open { id: on.id.clone() },
        HelperRequest::ApplyEdits {
            id: on.id.clone(),
            edits: vec![Edit::Rename {
                title: Some("Renamed by the helper".into()),
                description: None,
            }],
        },
        HelperRequest::ApplyEdits {
            id: on.id.clone(),
            edits: vec![Edit::RemoveStep {
                step: StepId::from("ask"),
            }],
        },
        HelperRequest::CreateDraft {
            request_id: 2,
            title: "The helper's own".into(),
            description: String::new(),
        },
    ];
    for request in requests {
        let event = screen.desk(request.into_command());
        assert!(!matches!(
            event,
            DeskEvent::TurnedOn { .. } | DeskEvent::TurnedOff { .. }
        ));
    }
    // Ask for something only the runs answer, so everything the helper's
    // requests could have caused has been read by then.
    screen.send(WorkflowCommand::ListQuestions);
    let questions = screen.next(|event| match event {
        WorkflowEvent::Questions { questions, .. } => Some(questions.clone()),
        _ => None,
    });
    assert_eq!(questions.len(), 1, "the question still waits");
    for event in &screen.told[told_before..] {
        assert!(
            !matches!(
                event,
                WorkflowEvent::StartAnswered { .. }
                    | WorkflowEvent::Stopped { .. }
                    | WorkflowEvent::Answered { .. }
                    | WorkflowEvent::Resumed
            ),
            "a helper's request reached the runs: {event:?}"
        );
    }
    assert_eq!(computer.disk.runs(), std::slice::from_ref(&run));
    assert_eq!(computer.script.said(), ["Starting"]);
    assert!(!kinds(&computer.disk, &run).contains(&"answered"));
    screen.close();
}
