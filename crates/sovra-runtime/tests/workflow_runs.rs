//! Running workflows through the runtime's `Client`: a press of **Run**, a run
//! watched step by step, a question answered, a stop, and what the bell and
//! the screens are told.
//!
//! The desk is the real one. The store for runs is the in-memory one the
//! driver's own tests use, and the runner is a script that records what it
//! was asked to do.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use sovra_core::group::ContentHash;
use sovra_core::mcp::{McpEvent, McpState};
use sovra_core::notifications::{Notification, NotificationEvent, NotificationKind};
use sovra_core::workflow_desk::{
    DeskCommand, DeskEvent, DeskState, HelperRequest, PersonAt, Proposer, WorkflowView,
};
use sovra_core::workflow_runs::{
    ASK_RUN_NOW_TOO, CHANGED_BEFORE_THE_RUN, MAX_RUNS_SHOWN, MAX_TRIES_A_DAY, MAX_TRIES_AT_ONCE,
    MadeFrom, QuestionKind, QuestionRow, RunAsked, RunRefusal, RunRow, RunsState, StartAnswer,
    StopWhat, TryAnswer, WhyNot, WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{
    ActionCall, ActionName, ActionOutcome, ActionRunner, Answer, AskKind, AskStep, Definition,
    DefinitionHash, DoStep, Edit, FieldKind, FormField, Input, Limits, OnExpiry, Overlap,
    PersonSaid, Reference, RunId, RunListing, SequenceRef, Slot, StartTime, StartedBy, Step,
    StepId, StepState, Template, TryEnd, Value, WaitFor, WaitStep, When, Who, WorkflowId,
    WorkflowStore, builtin_actions,
};
use sovra_core::{AgentConfig, Command, Event, MemoryStore};
use sovra_runtime::workflows::{DriverSettings, WorkflowClock};
use sovra_runtime::{
    Client, RuntimeServices, WorkflowActions, WorkflowServices, WorkflowStoreGiver,
    WorkflowStoreTaker, workflow_store_handoff,
};

use crate::connected_apps::Kept;
use crate::stand_in_app::somebody_signs_in;
use crate::workflow_desk::{DiskStore, Events, pause, recv, stop, wait_ready};
use crate::workflows::support::{Disk, Life, Store};

mod connected;
mod history;
mod in_a_chat;
mod names;
mod orders;
mod set_times;

// ---------------------------------------------------------------------------
// A runner that does what it is told and writes down what it was asked
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    action: String,
    run: RunId,
    inputs: BTreeMap<String, Value>,
    /// What the person said, of the text an AI is given.
    theirs: Vec<PersonSaid>,
}

/// Words the script does nothing with: it answers that they were refused.
const NOT_DONE: &str = "Keep what cannot be kept";
/// Words the script cannot tell the fate of.
const NOBODY_KNOWS: &str = "Keep what may have been kept";

/// Carries out every built-in action by saying it did, and keeps a list.
#[derive(Default)]
struct Script {
    calls: Mutex<Vec<Call>>,
    /// While there is one, a file that is read is not handed over before it
    /// is told to.
    held: Mutex<Option<Arc<tokio::sync::Notify>>>,
}

impl Script {
    /// Holds back every file that is read from now on. Each `notify_one` on
    /// what comes back lets one go.
    fn hold_reads(&self) -> Arc<tokio::sync::Notify> {
        let gate = Arc::new(tokio::sync::Notify::new());
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&gate));
        gate
    }

    /// Hands every file over at once again.
    fn hold_nothing(&self) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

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
                theirs: call.said.clone(),
            });
        let says = |words: &str| call.inputs.get("text") == Some(&Value::text(words));
        if says(NOT_DONE) {
            return ActionOutcome::DidNotHappen {
                reason: "The notes are full.".to_owned(),
            };
        }
        if says(NOBODY_KNOWS) {
            return ActionOutcome::CannotTell {
                reason: "The line went quiet.".to_owned(),
            };
        }
        let result = match call.action.as_str() {
            "note.save" => Value::record([("note", Value::text("note-1"))]),
            "files.read_text" => {
                let gate = self
                    .held
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                if let Some(gate) = gate {
                    gate.notified().await;
                }
                Value::record([
                    ("text", Value::text("Buy milk")),
                    ("shortened", Value::YesNo(false)),
                ])
            }
            "ai.answer" => Value::record([("answer", Value::text("Tea list"))]),
            "files.move" => Value::record([
                ("file", Value::text("a.pdf")),
                ("fingerprint", Value::text("c0ffee")),
            ]),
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
    /// The clock workflows go by. `None` is the computer's own.
    clock: Option<WorkflowClock>,
    /// Where workflows themselves are kept, when they are to outlive a
    /// runtime too.
    saved: Option<(tempfile::TempDir, Arc<DiskStore>)>,
    /// Where its connected apps are kept, when it has any.
    apps: Option<Kept>,
}

impl Computer {
    fn new() -> Self {
        Self {
            disk: Arc::new(Disk::default()),
            script: Arc::new(Script::default()),
            settings: settings(),
            clock: None,
            saved: None,
            apps: None,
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

    /// The runs on the disk that are not tries: what a test of real runs
    /// counts.
    fn real_runs(&self) -> Vec<RunId> {
        self.disk
            .runs()
            .into_iter()
            .filter(|run| {
                !self
                    .disk
                    .stored(run)
                    .state()
                    .is_ok_and(|state| state.is_trial())
            })
            .collect()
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
                    clock: self.clock.clone(),
                }),
                ..self
                    .apps
                    .as_ref()
                    .map_or_else(Default::default, Kept::services)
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
    apps: McpState,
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
            apps: McpState::default(),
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
            Event::Mcp(event) => {
                if let McpEvent::OpenSignIn { url, .. } = event {
                    somebody_signs_in(url);
                }
                self.apps.apply(event);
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
            match self.take_one() {
                // News about an app, and no answer to anything.
                Event::WorkflowDesk(DeskEvent::CheckedAgain { .. }) => {}
                Event::WorkflowDesk(event) => return event,
                _ => {}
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
            chat: None,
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
            from: PersonAt::ThisComputer,
        }) {
            DeskEvent::Changed { view, .. } => view,
            other => panic!("the person's change is made: {other:?}"),
        }
    }

    /// Says yes to what a test run of it does, when anything is asked.
    fn lets_test(&mut self, view: &WorkflowView) {
        if !view.ask_before_try.is_empty() {
            let answer = self.desk(DeskCommand::LetTryRead {
                id: view.id.clone(),
                seen: view.hash,
            });
            assert!(matches!(answer, DeskEvent::TryAllowed { .. }), "{answer:?}");
        }
    }

    /// Presses **Test run** and gives back the trial run that started.
    fn tried(&mut self, view: &WorkflowView, press: &str) -> RunId {
        self.lets_test(view);
        self.send(WorkflowCommand::TryNow {
            workflow: view.id.clone(),
            seen: view.hash,
            press: press.into(),
            by: PersonAt::ThisComputer,
        });
        self.next(|event| match event {
            WorkflowEvent::TryAnswered {
                answer: TryAnswer::Started { run },
                ..
            } => Some(run.clone()),
            _ => None,
        })
    }

    /// Tries the workflow as it is, says yes to whatever the try asks, and
    /// waits until the desk has noted how it went and nothing of the try is
    /// left on the screen: no question, no item behind the bell, no run in
    /// progress. What the try told is then behind the test, which reads on
    /// from here.
    fn try_it(&mut self, view: &WorkflowView) -> Box<WorkflowView> {
        self.lets_test(view);
        let press = format!("try-first-{}", self.told.len());
        let watching = self
            .runs
            .watched
            .as_ref()
            .map(|watched| watched.run.clone());
        self.send(WorkflowCommand::TryNow {
            workflow: view.id.clone(),
            seen: view.hash,
            press,
            by: PersonAt::ThisComputer,
        });
        let mut answered: Vec<String> = Vec::new();
        let tried = loop {
            let event = self.take_one();
            if let Event::WorkflowDesk(DeskEvent::Tried { view: tried }) = event
                && tried.id == view.id
            {
                break tried;
            }
            for question in self.runs.questions.clone() {
                if question.trial
                    && question.workflow == view.id
                    && !answered.contains(&question.key())
                {
                    answered.push(question.key());
                    self.answer(&question, Answer::Yes);
                }
            }
        };
        let id = view.id.clone();
        self.until("the try to leave the screen", move |screen| {
            let asking = screen
                .runs
                .questions
                .iter()
                .any(|question| question.trial && question.workflow == id);
            let ringing = screen
                .bell
                .iter()
                .any(|item| item.title.starts_with("Trying "));
            (!asking && !ringing).then_some(())
        });
        // Trying moved the screen to the try. A test that was watching a
        // run goes back to it, as a person does.
        if let Some(run) = watching {
            self.send(WorkflowCommand::OpenRun { run: run.clone() });
            self.until(
                "the run that was watched to be shown again",
                move |screen| {
                    screen
                        .runs
                        .watched
                        .as_ref()
                        .filter(|watched| watched.run == run)
                        .map(|_| ())
                },
            );
        }
        self.read = self.told.len();
        tried
    }

    /// Has the workflow run as it is from here on, as a person does who says
    /// yes to what is asked: one that starts by itself is switched on, and any
    /// other is put to use as a press of **Run** puts it to use.
    fn put_to_use(&mut self, view: &WorkflowView) -> Box<WorkflowView> {
        let (id, seen, by) = (view.id.clone(), view.hash, PersonAt::ThisComputer);
        let agreed = true;
        let command = if view.starts_by_itself {
            DeskCommand::TurnOn {
                id,
                seen,
                by,
                agreed,
            }
        } else {
            DeskCommand::PutToUse {
                id,
                seen,
                agreed,
                chat: None,
                by,
            }
        };
        match self.desk(command) {
            DeskEvent::TurnedOn { view } | DeskEvent::PutToUse { view } => view,
            other => panic!("put to use: {other:?}"),
        }
    }

    /// A workflow that was put to use: it says "Starting", asks "Go ahead?",
    /// then says "Done".
    fn asking_workflow(&mut self, title: &str) -> Box<WorkflowView> {
        let made = self.build(
            title,
            vec![say("first", "Starting"), ask("ask"), say("last", "Done")],
        );
        self.put_to_use(&made)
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
            agreed: false,
            chat: None,
        });
    }

    /// Presses **Run** again, with a yes to what was asked.
    fn agrees(&self, view: &WorkflowView, press: &str) {
        self.send(WorkflowCommand::RunNow {
            workflow: view.id.clone(),
            seen: view.hash,
            press: press.into(),
            by: PersonAt::ThisComputer,
            scheduled_too: true,
            agreed: true,
            chat: None,
        });
    }

    /// The run that the last press started.
    fn starts(&mut self) -> RunId {
        match self.start_answer() {
            StartAnswer::Started { run } => run,
            other => panic!("the run starts: {other:?}"),
        }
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
        self.starts()
    }

    /// Lets workflows run again, by the stop this screen was shown.
    fn let_run_again(&mut self) {
        self.lift(PersonAt::ThisComputer, false);
    }

    fn lift(&mut self, by: PersonAt, unreadable_too: bool) {
        let stopped = self.runs.standing.everything_stopped.clone();
        let stop = stopped.expect("the screen shows a stop").stop;
        self.send(WorkflowCommand::ResumeEverything {
            stop,
            by,
            unreadable_too,
        });
    }

    fn follow(&self, runs: &[&RunId]) {
        let runs = runs.iter().map(|run| (*run).clone()).collect();
        self.client
            .send(Command::FollowWorkflowRuns { runs })
            .expect("the runtime takes it");
    }

    /// The next news of the followed `run`, once it says `status`.
    fn hears_of(&mut self, run: &RunId, status: &str) -> RunRow {
        self.next(|event| match event {
            WorkflowEvent::Followed { rows, .. } => rows
                .iter()
                .find(|row| row.run == *run && row.status == status)
                .cloned(),
            _ => None,
        })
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

/// Moves a file, which is something a person is asked about.
fn moves(name: &str, into: &str) -> Step {
    let text = |of: &str, is: &str| (of.to_owned(), Input::Value(Value::text(is)));
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from("files.move"),
        connection: None,
        inputs: [
            text("file", "a.pdf"),
            text("from", "/home/sam/Invoices"),
            text("into", into),
        ]
        .into(),
    })
}

fn add(index: usize, step: Step) -> Edit {
    Edit::AddStep {
        at: Slot::new(SequenceRef::Top, index),
        step,
    }
}

/// Has it start by itself on weekdays at `hour`.
fn on_weekdays(hour: u8) -> Edit {
    let cadence = StartTime::Weekdays { hour, minute: 0 };
    Edit::SetWhen {
        when: When::AtATime { cadence },
    }
}

/// Keeps a note, which is not safe to do twice.
fn keep(name: &str, text: &str) -> Step {
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from("note.save"),
        connection: None,
        inputs: [
            ("title".to_owned(), Input::Value(Value::text("A note"))),
            ("text".to_owned(), Input::Value(Value::text(text))),
        ]
        .into(),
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

/// Regression, seen in a chat: the person answered "Because the move is nearly done.", and
/// the AI step after it told them what "the text indicates". Whoever carries the step out
/// is told that these are the person's own words, and that an AI's are not.
#[test]
fn the_ai_is_told_which_words_are_the_persons_own() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let why = Step::AskMeFirst(AskStep {
        id: StepId::from("why"),
        question: Template::plain("Why?"),
        answer: AskKind::Form {
            fields: vec![FormField {
                name: "answer".to_owned(),
                label: "Your answer".to_owned(),
                kind: FieldKind::Text,
            }],
        },
        who: vec![Who::Me],
        expires_after_ms: 10 * 60_000,
        on_expiry: OnExpiry::Refuse,
    });
    let asks_the_ai = |name: &str, about: &str| {
        let question = Input::Value(Value::text("Reply warmly."));
        let text = Input::From(Reference::new(about, ["answer"]));
        Step::Do(DoStep {
            id: StepId::from(name),
            action: ActionName::from("ai.answer"),
            connection: None,
            inputs: [("question".to_owned(), question), ("text".to_owned(), text)].into(),
        })
    };
    let steps = vec![
        why,
        asks_the_ai("more", "why"),
        asks_the_ai("again", "more"),
    ];
    let made = screen.build("Talk", steps);
    let on = screen.put_to_use(&made);
    screen.press(&on, "press-1");
    let run = screen.starts();
    let question = screen.question(&run);
    let answered = "Because the move is nearly done.";
    let values = [("answer".to_owned(), Value::text(answered))].into();
    screen.answer(&question, Answer::Form { values });
    screen.ended(&run);
    let calls = computer.script.calls();
    let theirs: Vec<_> = calls.iter().map(|call| call.theirs.as_slice()).collect();
    let said = PersonSaid {
        asked: Some("Why?".to_owned()),
        answered: answered.to_owned(),
    };
    assert_eq!(theirs, [[said].as_slice(), &[]]);
}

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
        [StepState::Done, StepState::NeedsYou, StepState::NotYet]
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
    assert_eq!(item.title, "Your workflow \"Morning note\" needs you");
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

/// A run that is opened is on its workflow's list, and may have a line in a
/// chat too. Telling the screens how it stands reads it once for all of them,
/// and then only what is new in it.
#[test]
fn a_run_on_several_parts_of_a_screen_is_read_once_each_time_they_are_told() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Morning note");
    screen.send(WorkflowCommand::ListRuns {
        workflow: on.id.clone(),
    });
    let run = screen.started(&on, "press-1");
    screen.follow(&[&run]);
    screen.question(&run);
    screen.hears_of(&run, "Waiting for an answer.");
    let quiet = |screen: &mut Screen| {
        // Whatever was still to be told is behind the answer to this.
        screen.send(WorkflowCommand::ListQuestions);
        screen.read = screen.told.len();
        screen.next(|event| matches!(event, WorkflowEvent::Questions { .. }).then_some(()));
    };
    quiet(&mut screen);
    computer.disk.readings(&run);
    let before = screen.told.len();

    // A press that is turned away changes nothing, and has everything that is
    // shown read again.
    screen.press(&on, "");
    screen.refusal();
    screen.next(|event| matches!(event, WorkflowEvent::Runs { .. }).then_some(()));
    quiet(&mut screen);

    let told = screen.told[before..]
        .iter()
        .filter(|event| matches!(event, WorkflowEvent::Run { .. }))
        .count();
    let readings = computer.disk.readings(&run);
    assert!(told > 0);
    assert_eq!(readings.len(), told, "{readings:?}");
    assert!(
        readings.iter().all(|reading| reading.entries == 0),
        "{readings:?}"
    );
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

/// Never tried, never turned on, never run: one press runs it. So does one
/// after a change, and what runs is what the person sees.
#[test]
fn one_press_runs_a_workflow_as_the_person_sees_it() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Greet", vec![say("hello", "Hello")]);
    let run = screen.started(&made, "press-1");
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Hello"]);
    let now = opened(&mut screen, &made.id);
    assert!(now.put_to_use() && !now.on, "it runs, and it has no switch");

    let changed = screen.change(
        &made.id,
        vec![Edit::SetInput {
            step: StepId::from("hello"),
            input: "text".into(),
            give: Input::Value(Value::text("Good morning")),
        }],
    );
    // A press on what is no longer there runs neither.
    screen.press(&made, "press-2");
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::Run);
    assert_eq!(refused.workflow, Some(made.id.clone()));
    assert_eq!(refused.press.as_deref(), Some("press-2"));
    assert_eq!(
        (refused.kind, refused.reason.as_str()),
        (WhyNot::Changed, CHANGED_BEFORE_THE_RUN)
    );
    let run = screen.started(&changed, "press-3");
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Hello", "Good morning"]);

    // A press with no name of its own cannot be told from another.
    screen.run(&changed.id, changed.hash, "  ", false);
    assert_eq!(
        screen.refusal().reason,
        "Sovra could not tell this press of Run from another. Press Run again."
    );
    // A workflow that is not there, and one with something left to fill in.
    screen.run(&WorkflowId::from("art-0-0"), made.hash, "press-4", false);
    assert_eq!(screen.refusal().reason, "That workflow is no longer here.");
    let unfinished = Edit::SetInput {
        step: StepId::from("hello"),
        input: "text".into(),
        give: Input::Blank {
            ask: "What should it say?".into(),
        },
    };
    let other = screen.build("Not finished", vec![say("hello", "Hello")]);
    let unfinished = screen.change(&other.id, vec![unfinished]);
    screen.press(&unfinished, "press-5");
    let refused = screen.refusal();
    assert_eq!(refused.kind, WhyNot::NotReady);
    assert!(!refused.to_fix.is_empty(), "{refused:?}");
    assert_eq!(computer.real_runs().len(), 2);
    screen.close();
}

/// Sam's yes covers what they were shown, and nothing after it: the next press
/// asks only about what is new since.
#[test]
fn a_run_asks_once_about_what_it_does_outside_sovra() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Paid ones", vec![moves("move", "/home/sam/Paid")]);
    screen.press(&made, "press-1");
    let refused = screen.refusal();
    assert_eq!(refused.kind, WhyNot::Confirm);
    let new = refused.new_to_agree.expect("it says what is new");
    assert!(new.first && !new.goes_live);
    assert_eq!(new.sentences.len(), 1);
    assert!(new.words().contains("Paid"), "{}", new.words());
    assert!(!opened(&mut screen, &made.id).put_to_use(), "no yes yet");
    assert_eq!(computer.script.calls(), []);

    // Yes, and the run is there. The next press asks nothing.
    screen.agrees(&made, "press-2");
    let run = screen.starts();
    screen.ended(&run);
    let run = screen.started(&made, "press-3");
    screen.ended(&run);
    assert_eq!(computer.script.calls().len(), 2);

    // A change that reaches nothing new asks nothing either. One that does is
    // asked about by itself.
    let quiet = screen.change(&made.id, vec![add(1, say("tell", "Moved"))]);
    let run = screen.started(&quiet, "press-4");
    screen.ended(&run);
    let further = add(2, moves("copy", "/home/sam/Elsewhere"));
    let wider = screen.change(&made.id, vec![further]);
    screen.press(&wider, "press-5");
    let new = screen.refusal().new_to_agree.expect("something is new");
    assert!(!new.first);
    assert_eq!(new.sentences.len(), 1);
    assert!(new.words().contains("Elsewhere") && !new.words().contains("Paid"));
    screen.close();
}

/// A run is put to use on the desk's own disk before it starts. A disk that
/// takes nothing starts nothing, and the yes is not taken for given.
#[test]
fn nothing_runs_that_could_not_be_put_to_use() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let made = screen.build("On a full disk", vec![say("hello", "Hello")]);
    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    saved.break_writes(true);
    screen.press(&made, "press-1");
    assert_eq!(screen.refusal().kind, WhyNot::NotNow);
    assert_eq!(computer.real_runs(), []);
    saved.break_writes(false);
    let run = screen.started(&made, "press-2");
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Hello"]);
    screen.close();
}

/// **Run** is not the switch: on a workflow that is off it runs once and
/// nothing starts by itself. On one that is on its times stay as they are.
#[test]
fn a_press_of_run_neither_switches_a_schedule_on_nor_moves_it() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Every weekday", vec![say("hello", "Hello")]);
    let timed = screen.change(&made.id, vec![on_weekdays(9)]);
    screen.run(&timed.id, timed.hash, "press-1", true);
    let run = screen.starts();
    screen.ended(&run);
    let now = opened(&mut screen, &made.id);
    assert!(now.put_to_use() && !now.on, "its schedule did not start");

    let on = screen.put_to_use(&timed);
    assert!(on.on);
    let since = on.in_use.as_ref().map(|in_use| in_use.at);
    let wider = add(1, moves("move", "/home/sam/Paid"));
    let changed = screen.change(&on.id, vec![wider]);
    assert!(changed.waits_to_go_live);
    // One question for both: it runs now, and what starts by itself changes.
    screen.run(&changed.id, changed.hash, "press-2", true);
    let new = screen.refusal().new_to_agree.expect("something is new");
    assert!(
        new.goes_live,
        "and the yes is for what starts by itself too"
    );
    assert!(opened(&mut screen, &on.id).waits_to_go_live, "no yes yet");
    screen.agrees(&changed, "press-3");
    let run = screen.starts();
    screen.ended(&run);
    let live = opened(&mut screen, &on.id);
    assert!(live.on && !live.waits_to_go_live && !live.changes_not_in_use);
    assert!(live.in_use.map(|in_use| in_use.at) >= since);
    screen.close();
}

/// A run by hand goes on across a restart, whatever its switch says: only
/// turning a workflow off stops what was begun before it.
#[test]
fn a_run_begun_by_hand_goes_on_after_a_restart_also_when_it_was_turned_off_before() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let by_hand = screen.build("By hand", asking_steps());
    let first = screen.started(&by_hand, "press-1");
    screen.question(&first);
    let timed = screen.build("On weekdays", asking_steps());
    let timed = screen.change(&timed.id, vec![on_weekdays(9)]);
    let on = screen.put_to_use(&timed);
    screen.desk(DeskCommand::TurnOff {
        id: on.id.clone(),
        by: PersonAt::ThisComputer,
    });
    // The two are told apart by the millisecond.
    pause(Duration::from_millis(5));
    screen.run(&on.id, on.hash, "press-2", true);
    let second = screen.starts();
    screen.question(&second);
    screen.close();

    let mut screen = computer.start();
    for run in [&first, &second] {
        let question = screen.question(run);
        screen.send(WorkflowCommand::OpenRun { run: run.clone() });
        screen.answer(&question, Answer::Yes);
        let ended = screen.ended(run);
        assert_eq!(ended, "It finished. Every step that should run has run.");
    }
    assert_eq!(
        computer.script.said(),
        ["Starting", "Starting", "Done", "Done"]
    );
    screen.close();
}

#[test]
fn a_workflow_that_starts_at_a_time_runs_by_hand_only_when_the_person_says_so() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Every weekday", vec![say("hello", "Hello")]);
    let timed = screen.change(&made.id, vec![on_weekdays(9)]);
    let on = screen.put_to_use(&timed);

    screen.press(&on, "press-1");
    assert_eq!(screen.refusal().reason, ASK_RUN_NOW_TOO);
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
    assert_eq!(computer.real_runs(), [run]);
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
    let queueing = screen.put_to_use(&queueing);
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
    let StartAnswer::NotRun { kind, why } = screen.start_answer() else {
        panic!("the daily limit holds");
    };
    assert_eq!(
        (kind, why.as_str()),
        (
            WhyNot::Limit,
            "This workflow has reached its limit on runs for today."
        )
    );

    screen.send(WorkflowCommand::ListRuns {
        workflow: queueing.id.clone(),
    });
    let listed = screen.next(|event| match event {
        // Two runs, and the one that was not started.
        WorkflowEvent::Runs { runs }
            if runs.not_run.len() == 1
                && runs.runs.iter().filter(|row| !row.trial).count() == 2 =>
        {
            Some(runs.clone())
        }
        _ => None,
    });
    assert_eq!(listed.workflow, queueing.id);
    // The list says what was so then; the day it speaks of may be over.
    assert_eq!(
        listed.not_run[0].why,
        "The workflow had reached its limit on runs for that day."
    );
    let going_row = listed.runs.iter().find(|row| row.run == going).unwrap();
    assert!(going_row.needs_you && !going_row.waiting_its_turn);
    let waiting_row = listed.runs.iter().find(|row| row.run == waiting).unwrap();
    assert!(waiting_row.waiting_its_turn && !waiting_row.needs_you);
    assert_eq!(waiting_row.status, "Waiting for its turn.");
    screen.close();
}

/// Someone at the window, and someone at a phone.
fn both_places() -> [(&'static str, PersonAt); 2] {
    let phone = PersonAt::Phone {
        device: "Sam's phone".into(),
    };
    [("window", PersonAt::ThisComputer), ("phone", phone)]
}

#[test]
fn every_press_that_starts_no_run_is_listed_with_its_reason() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let press = |screen: &Screen, view: &WorkflowView, press: String, by: PersonAt| {
        screen.send(WorkflowCommand::RunNow {
            workflow: view.id.clone(),
            seen: view.hash,
            press,
            by,
            scheduled_too: false,
            agreed: false,
            chat: None,
        });
    };
    // Shown once; after that the list follows by itself.
    let list = |screen: &mut Screen, view: &WorkflowView, count: usize| -> Vec<String> {
        screen.until("the starts that did not happen", |screen| {
            let listed = screen.runs.listed.as_ref()?;
            let reasons: Vec<String> = listed.not_run.iter().map(|row| row.why.clone()).collect();
            (listed.workflow == view.id && reasons.len() == count).then_some(reasons)
        })
    };
    let show = |screen: &mut Screen, view: &WorkflowView| {
        screen.send(WorkflowCommand::ListRuns {
            workflow: view.id.clone(),
        });
        list(screen, view, 0);
    };
    let limited = |screen: &mut Screen, title: &str, queue_at_most: u32, runs_per_day: u32| {
        let made = screen.build(title, vec![say("first", "Starting"), ask("ask")]);
        let limits = Limits {
            overlap: Overlap::Queue,
            queue_at_most,
            runs_per_day,
            ..Limits::starter()
        };
        let changed = screen.change(&made.id, vec![Edit::SetLimits { limits }]);
        screen.put_to_use(&changed)
    };

    // A run is still going, and the workflow skips one then.
    let skips = screen.asking_workflow("Skips");
    let going = screen.started(&skips, "skips");
    screen.question(&going);
    show(&mut screen, &skips);
    for (place, by) in both_places() {
        press(&screen, &skips, format!("skips-{place}"), by);
        assert_eq!(screen.start_answer(), StartAnswer::Skipped, "{place}");
    }
    let skipped = "The run before it was still going, so this one was skipped.";
    assert_eq!(list(&mut screen, &skips, 2), [skipped; 2]);

    // The limit of the day, and too many that wait.
    let of_the_day = limited(&mut screen, "Once a day", 5, 1);
    let full = limited(&mut screen, "One waits", 1, 9);
    for (view, why) in [
        (
            &of_the_day,
            "The workflow had reached its limit on runs for that day.",
        ),
        (
            &full,
            "Too many runs of the workflow were already waiting their turn.",
        ),
    ] {
        let going = screen.started(view, &format!("first-{}", view.id));
        screen.question(&going);
        if view.id == full.id {
            screen.press(view, "waits");
            assert!(matches!(screen.start_answer(), StartAnswer::Queued { .. }));
        }
        show(&mut screen, view);
        for (place, by) in both_places() {
            press(&screen, view, format!("{place}-{}", view.id), by);
            let answer = screen.start_answer();
            assert_eq!(answer.why_not(), Some(WhyNot::Limit), "{place}");
        }
        assert_eq!(list(&mut screen, view, 2), [why; 2]);
    }

    // What asks the person for something first is no start yet, and being off
    // is no reason: that is about starting by itself.
    let off = screen.asking_workflow("Turned off");
    let newer = screen.build("Another", vec![say("only", "Hello")]);
    show(&mut screen, &off);
    screen.run(&off.id, newer.hash, "another version", false);
    assert_eq!(screen.refusal().kind, WhyNot::Changed);
    let turned_off = screen.desk(DeskCommand::TurnOff {
        id: off.id.clone(),
        by: PersonAt::ThisComputer,
    });
    assert!(matches!(turned_off, DeskEvent::TurnedOff { .. }));
    let run = screen.started(&off, "off");
    screen.question(&run);
    assert_eq!(list(&mut screen, &off, 0), [""; 0]);

    // Everything was stopped.
    let stopped = screen.asking_workflow("Stopped");
    show(&mut screen, &stopped);
    screen.send(WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    });
    screen.until("the stop", |screen| {
        screen.runs.standing.everything_stopped.clone()
    });
    for (place, by) in both_places() {
        press(&screen, &stopped, format!("stopped-{place}"), by);
        let answer = screen.start_answer();
        assert_eq!(answer.why_not(), Some(WhyNot::Stopped), "{place}");
    }
    assert_eq!(
        list(&mut screen, &stopped, 2),
        ["Every workflow was stopped then."; 2]
    );
    screen.close();
}

// ---------------------------------------------------------------------------
// Following a run for a line in a chat
// ---------------------------------------------------------------------------

#[test]
fn a_followed_run_is_told_of_until_it_has_ended_whatever_is_on_screen() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let followed = screen.asking_workflow("Followed");
    let shown = screen.asking_workflow("Shown");
    let first = screen.started(&followed, "press-1");
    let missing = RunId::from("no-such-run");
    screen.follow(&[&first, &missing]);
    // It asks, and one that is not there is said to be gone.
    let row = screen.hears_of(&first, "Waiting for an answer.");
    assert!(row.in_progress && row.needs_you && !row.trial);
    let gone = screen.told.iter().find_map(|event| match event {
        WorkflowEvent::Followed { gone, .. } if !gone.is_empty() => Some(gone.clone()),
        _ => None,
    });
    assert_eq!(gone, Some(vec![missing]));

    // Another workflow's run is watched and listed now, and is the newest.
    let other = screen.started(&shown, "press-2");
    screen.send(WorkflowCommand::ListRuns {
        workflow: shown.id.clone(),
    });
    screen.question(&other);
    // Sovra closes while it waits, and asks again when it is open: at once,
    // before anything can be run.
    screen.close();
    let mut screen = computer.start_with(WorkflowStoreTaker::ready(computer.store()));
    screen.follow(&[&first]);
    let row = screen.hears_of(&first, "Waiting for an answer.");
    assert!(row.in_progress && row.needs_you);
    let refused = |event: &WorkflowEvent| matches!(event, WorkflowEvent::Refused(_));
    assert!(!screen.told.iter().any(refused), "nobody pressed for it");

    let question = screen.question(&first);
    screen.answer(&question, Answer::Yes);
    let ended = "It finished. Every step that should run has run.";
    let row = screen.hears_of(&first, ended);
    assert!(!row.in_progress && !row.needs_you && row.ended_at.is_some());

    // That was the last of it: what is done next says nothing of it.
    let heard = screen.told.len();
    let question = screen.question(&other);
    screen.answer(&question, Answer::Yes);
    screen.quiet();
    let again = screen.told[heard..].iter().any(|event| {
        matches!(event, WorkflowEvent::Followed { rows, .. } if rows.iter().any(|row| row.run == first))
    });
    assert!(!again, "a run that has ended is not told of again");
    screen.close();
}

/// A run asks right after the open questions were read and right before the
/// run is. Whatever a screen is told then, a run that waits for an answer
/// needs the person who gives it.
#[test]
fn a_run_that_asks_between_two_looks_is_never_waiting_without_needing_anybody() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Asks soon", vec![read_a_file("read"), ask("ask")]);
    let on = screen.put_to_use(&made);
    let gate = computer.script.hold_reads();
    let run = screen.started(&on, "press-1");
    screen.send(WorkflowCommand::ListRuns {
        workflow: on.id.clone(),
    });
    screen.follow(&[&run]);
    screen.hears_of(&run, "Running.");
    // All that was marked so far is told: what comes next is this look.
    computer.disk.hold_the_next_look_at_questions();
    screen.follow(&[&run]);
    wait_for("the look at the questions", || computer.disk.is_holding());
    let heard = screen.told.len();
    computer.script.hold_nothing();
    gate.notify_one();
    let asks = |listing: &RunListing| listing.summary.words() == "Waiting for an answer.";
    wait_for("the question", || {
        computer.disk.listed(&on.id).iter().any(asks)
    });
    computer.disk.let_go();

    screen.question(&run);
    screen.hears_of(&run, "Waiting for an answer.");
    let mut rows: Vec<RunRow> = Vec::new();
    for event in &screen.told[heard..] {
        match event {
            WorkflowEvent::Followed { rows: told, .. } => rows.extend(told.clone()),
            WorkflowEvent::Runs { runs } => rows.extend(runs.runs.clone()),
            WorkflowEvent::Latest { rows: told, .. } => {
                rows.extend(told.iter().map(|row| row.last.clone()));
                for row in told {
                    assert_eq!(row.needs_you, row.last.needs_you, "{row:?}");
                }
            }
            _ => {}
        }
    }
    let waiting: Vec<&RunRow> = rows
        .iter()
        .filter(|row| row.status == "Waiting for an answer.")
        .collect();
    assert_ne!(waiting, [] as [&RunRow; 0]);
    for row in waiting {
        assert!(row.needs_you, "{row:?}");
    }
    screen.close();
}

#[test]
fn a_press_that_could_not_be_saved_is_answered_by_its_name() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("On a full disk");
    computer.disk.break_starts(true);
    screen.press(&on, "press-1");
    let refusal = screen.refusal();
    assert_eq!(refusal.press.as_deref(), Some("press-1"));
    assert_eq!((refusal.kind, refusal.run), (WhyNot::NotNow, None));
    assert_eq!(
        refusal.reason,
        "Sovra could not read or save this run just now. Try again."
    );
    computer.disk.break_starts(false);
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
        (standing.everything_stopped.is_some() && standing.in_progress == 0).then_some(())
    });

    // A press now is not run, and says why.
    screen.press(&on, "press-2");
    assert_eq!(
        screen.start_answer(),
        StartAnswer::NotRun {
            kind: WhyNot::Stopped,
            why: "Every workflow is stopped until you let them run again.".into()
        }
    );
    screen.close();

    // It holds after Sovra is closed and opened again.
    let mut screen = computer.start();
    screen.until("the stop to be there after a restart", |screen| {
        screen.runs.standing.everything_stopped.as_ref().map(|_| ())
    });
    screen.press(&on, "press-3");
    assert!(matches!(screen.start_answer(), StartAnswer::NotRun { .. }));

    screen.let_run_again();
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
        content: ContentHash([9; 32]),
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
fn turning_a_workflow_off_stops_the_runs_there_are_and_none_begun_after_it() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Turned off");
    let run = screen.started(&on, "press-1");
    screen.question(&run);

    assert!(matches!(
        screen.desk(DeskCommand::TurnOff {
            id: on.id.clone(),
            by: PersonAt::ThisComputer
        }),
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

    // A press after that is a run of its own, and nothing stops it.
    let run = screen.started(&on, "press-2");
    let question = screen.question(&run);
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Starting", "Starting", "Done"]);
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
    let second = screen.put_to_use(&changed);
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
    // The first version cannot be asked for any more: it is not what is there.
    screen.press(&first, "press-3");
    assert_eq!(screen.refusal().reason, CHANGED_BEFORE_THE_RUN);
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
    assert_eq!(computer.real_runs(), Vec::new());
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
        .filter(
            |event| matches!(event, WorkflowEvent::Run { run: watched, .. } if watched.run == *run),
        )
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
    let on = screen.put_to_use(&made);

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
    let on = screen.put_to_use(&made);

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
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Early");
    screen.close();

    let (mut screen, giver) = computer.start_before_the_store();
    // The app is up and the desk works: the workflow is there, and was used.
    let DeskEvent::Opened { view: there } = screen.desk(DeskCommand::Open { id: on.id.clone() })
    else {
        panic!("the desk answers before the driver is up");
    };
    assert!(there.put_to_use());

    let every_command = [
        WorkflowCommand::TryNow {
            workflow: on.id.clone(),
            seen: on.hash,
            press: "try-early".into(),
            by: PersonAt::ThisComputer,
        },
        WorkflowCommand::FinishWaitNow {
            run: RunId::from("r"),
            wait: sovra_core::workflows::WaitId::question(&StepId::from("ask"), 1),
        },
        WorkflowCommand::MoreRuns {
            workflow: on.id.clone(),
            after: sovra_core::workflows::RunCursor {
                started_at: sovra_core::Timestamp(1),
                run: RunId::from("r"),
            },
        },
        WorkflowCommand::RunNow {
            workflow: on.id.clone(),
            seen: on.hash,
            press: "press-1".into(),
            by: PersonAt::ThisComputer,
            scheduled_too: false,
            agreed: false,
            chat: None,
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
        WorkflowCommand::ResumeEverything {
            stop: RunId::from("r"),
            by: PersonAt::ThisComputer,
            unreadable_too: false,
        },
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
    assert_eq!(computer.real_runs(), Vec::new(), "nothing was started");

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
        computer.real_runs(),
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
        screen.desk(DeskCommand::TurnOff {
            id: on.id.clone(),
            by: PersonAt::ThisComputer
        }),
        DeskEvent::TurnedOff { .. }
    ));
    giver.give(computer.store());
    let (what, stopped) = screen.next(|event| match event {
        WorkflowEvent::Stopped { what, stopped, .. } => Some((what.clone(), stopped.clone())),
        _ => None,
    });
    assert_eq!(what, StopWhat::TurnedOff(on.id.clone()));
    assert_eq!(stopped, std::slice::from_ref(&run));
    // Its stop was written before the driver was started, which then ends it.
    wait_for("the run to end", || {
        kinds(&computer.disk, &run).last() == Some(&"ended")
    });
    assert_eq!(computer.script.said(), ["Starting"]);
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
            chat: None,
        },
    ];
    for request in requests {
        let event = screen.desk(request.into_command());
        assert!(!matches!(
            event,
            DeskEvent::TurnedOn { .. } | DeskEvent::TurnedOff { .. } | DeskEvent::PutToUse { .. }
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
    assert_eq!(computer.real_runs(), std::slice::from_ref(&run));
    assert_eq!(computer.script.said(), ["Starting"]);
    assert!(!kinds(&computer.disk, &run).contains(&"answered"));
    screen.close();
}

// ---------------------------------------------------------------------------
// Trying a workflow
// ---------------------------------------------------------------------------

/// The watched run, once it is `run` and has ended.
fn ended_watch(screen: &mut Screen, run: &RunId) -> sovra_core::workflow_runs::RunWatch {
    let run = run.clone();
    screen.until("the run to end", move |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run && !watched.in_progress)
            .map(|watched| (**watched).clone())
    })
}

#[test]
fn a_workflow_that_is_off_is_tried_watched_answered_and_changes_nothing() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build(
        "Morning note",
        vec![say("first", "Starting"), ask("ask"), say("last", "Done")],
    );
    assert!(!made.put_to_use(), "nobody ever ran it");

    // One press of Try it is one try, however often it is delivered.
    let run = screen.tried(&made, "try-1");
    screen.send(WorkflowCommand::TryNow {
        workflow: made.id.clone(),
        seen: made.hash,
        press: "try-1".into(),
        by: PersonAt::ThisComputer,
    });
    let again = screen.next(|event| match event {
        WorkflowEvent::TryAnswered { answer, .. } => Some(answer.clone()),
        _ => None,
    });
    assert_eq!(again, TryAnswer::AlreadyStarted { run: run.clone() });
    assert_eq!(
        screen.runs.last_try,
        Some((made.id.clone(), "try-1".into(), again))
    );

    // It asks for real, and the question says it belongs to a try: on the
    // card, and behind the bell.
    let question = screen.question(&run);
    assert!(question.trial);
    assert_eq!(question.title, "Morning note");
    assert_eq!(question.words, "Go ahead?");
    let item = screen.until("the bell to say a try asks", |screen| {
        screen
            .bell
            .iter()
            .find(|item| item.kind == NotificationKind::Workflow)
            .cloned()
    });
    assert_eq!(item.title, "Trying your workflow \"Morning note\"");
    assert_eq!(item.body, "Go ahead?");

    // The run is shown as a try from its first step: what the first step
    // would do, and not that it was done.
    let watched = screen.until("the try to be shown", |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run)
            .map(|watched| (**watched).clone())
    });
    assert!(watched.trial);
    assert!(watched.in_progress);
    assert_eq!(watched.title, "Morning note");
    assert_eq!(watched.trial_result, None, "it has not ended");
    assert_eq!(watched.steps[0].state, StepState::WouldDo);
    let would = watched.steps[0].would.as_ref().expect("what it would do");
    assert!(would.sentence.contains("Starting"), "{}", would.sentence);
    assert_ne!(would.because, "");

    // Answered through the same command as any question.
    screen.answer(&question, Answer::Yes);
    let watched = ended_watch(&mut screen, &run);
    assert!(watched.trial);
    assert!(
        watched.status.contains("Nothing was changed"),
        "{}",
        watched.status
    );
    let result = watched
        .trial_result
        .expect("a try that ended says how it went");
    assert!(result.worked, "{:?}", result.problems);
    assert_eq!(result.definition, made.hash);
    assert!(
        !watched.trial_notes.is_empty(),
        "what the try did not check"
    );
    assert_eq!(watched.steps[2].state, StepState::WouldDo);

    // Nothing was carried out: the runner was never asked for anything.
    assert_eq!(computer.script.calls(), Vec::new());
    assert_eq!(computer.real_runs(), Vec::new());

    // The desk has noted the try. It puts nothing to use.
    let noted = once_tried(&mut screen, &made.id);
    assert!(!noted.put_to_use());
    let used = screen.put_to_use(&noted);
    assert_eq!(used.tried.as_ref().map(|tried| tried.worked), Some(true));

    // The list of its runs holds the try, marked, with how it ended.
    screen.send(WorkflowCommand::ListRuns {
        workflow: made.id.clone(),
    });
    let listed = screen.until("the runs to be listed", |screen| {
        screen
            .runs
            .listed
            .as_ref()
            .filter(|listed| listed.workflow == made.id && !listed.runs.is_empty())
            .map(|listed| (**listed).clone())
    });
    assert_eq!(listed.runs.len(), 1);
    assert_eq!(listed.older, 0);
    let row = &listed.runs[0];
    assert_eq!(row.run, run);
    assert!(row.trial && !row.in_progress && row.ended_at.is_some());
    assert!(row.status.contains("Nothing was changed"), "{}", row.status);
    screen.close();
}

#[test]
fn a_workflow_is_not_tried_when_it_changed_is_not_ready_or_everything_is_stopped() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Greet", vec![say("hello", "Hello")]);

    // A press that cannot be told from another.
    screen.send(WorkflowCommand::TryNow {
        workflow: made.id.clone(),
        seen: made.hash,
        press: "  ".into(),
        by: PersonAt::ThisComputer,
    });
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::Try);
    assert_eq!(
        refused.reason,
        "Sovra could not tell this press of Test run from another. Press Test run again."
    );

    // The person is looking at something the workflow no longer is.
    let changed = screen.change(
        &made.id,
        vec![Edit::Rename {
            title: Some("Greet me".into()),
            description: None,
        }],
    );
    screen.send(WorkflowCommand::TryNow {
        workflow: made.id.clone(),
        seen: made.hash,
        press: "try-old".into(),
        by: PersonAt::ThisComputer,
    });
    let refused = screen.refusal();
    assert_eq!(
        refused.reason,
        "This workflow has changed since you last looked at it. Look at it again, then start the \
         test run."
    );
    assert_eq!(refused.press.as_deref(), Some("try-old"));
    assert_eq!(refused.workflow, Some(made.id.clone()));

    // A workflow that is not ready is not tried, and is told what to fix.
    let DeskEvent::Created { view: empty, .. } = screen.desk(DeskCommand::CreateDraft {
        request_id: 2,
        title: "Nothing yet".into(),
        description: String::new(),
        by: Proposer::Person,
        chat: None,
    }) else {
        panic!("a workflow is made");
    };
    screen.send(WorkflowCommand::TryNow {
        workflow: empty.id.clone(),
        seen: empty.hash,
        press: "try-empty".into(),
        by: PersonAt::ThisComputer,
    });
    let refused = screen.refusal();
    assert_eq!(
        refused.reason,
        "This workflow is not ready for a test run. Fix what is listed here first."
    );
    let errors: Vec<String> = empty
        .report
        .errors()
        .map(|finding| finding.message.clone())
        .collect();
    assert_ne!(errors, Vec::<String>::new());
    assert_eq!(refused.to_fix, errors);

    // A workflow that is not there.
    screen.send(WorkflowCommand::TryNow {
        workflow: WorkflowId::from("art-0-0"),
        seen: made.hash,
        press: "try-gone".into(),
        by: PersonAt::ThisComputer,
    });
    assert_eq!(screen.refusal().asked, RunAsked::Try);

    // While everything is stopped nothing is tried, and it is said plainly.
    screen.send(WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    });
    screen.until("everything to be stopped", |screen| {
        screen.runs.standing.everything_stopped.as_ref().map(|_| ())
    });
    screen.send(WorkflowCommand::TryNow {
        workflow: changed.id.clone(),
        seen: changed.hash,
        press: "try-stopped".into(),
        by: PersonAt::ThisComputer,
    });
    assert_eq!(
        screen.refusal().reason,
        "Every workflow is stopped until you let them run again, so Sovra did not try this one."
    );
    assert_eq!(computer.real_runs(), Vec::new(), "nothing was tried or run");

    // Once workflows may run again, the same press works.
    screen.let_run_again();
    screen.until("workflows to run again", |screen| {
        screen
            .runs
            .standing
            .everything_stopped
            .is_none()
            .then_some(())
    });
    let run = screen.tried(&changed, "try-stopped");
    let watched = ended_watch(&mut screen, &run);
    assert!(watched.trial_result.is_some_and(|result| result.worked));
    screen.close();
}

#[test]
fn a_stop_that_cannot_be_read_is_lifted_by_a_second_press_at_this_computer() {
    let computer = Computer::new();
    let mut screen = computer.start();
    screen.send(WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    });
    let stop = screen.until("everything to be stopped", |screen| {
        screen.runs.standing.everything_stopped.clone()
    });
    computer.disk.change_entry(&stop.stop, 0);

    // The first press asks, and changes nothing.
    screen.read = screen.told.len();
    screen.let_run_again();
    let refusal = screen.refusal();
    assert_eq!(refusal.asked, RunAsked::ResumeEverything);
    assert_eq!(refusal.kind, WhyNot::Confirm);
    assert_eq!(
        refusal.reason,
        "Sovra can no longer read what it kept of this stop, so it cannot tell who stopped every \
         workflow, or from where. Everything stays stopped until you choose otherwise. If you \
         let workflows run again, runs that were stopped stay stopped, and what Sovra kept is \
         put aside and not deleted."
    );
    // A phone is told where to go, whatever it says it was told.
    for unreadable_too in [false, true] {
        let device = "Sam's phone".into();
        screen.lift(PersonAt::Phone { device }, unreadable_too);
        let refusal = screen.refusal();
        assert_eq!(refusal.kind, WhyNot::Stopped);
        assert_eq!(
            refusal.reason,
            "Sovra can no longer read what it kept of this stop, so workflows can be let run \
             again only at the computer Sovra runs on. Until then everything stays stopped."
        );
    }
    // The second press here lifts it.
    screen.lift(PersonAt::ThisComputer, true);
    screen.next(|event| matches!(event, WorkflowEvent::Resumed).then_some(()));
    screen.until("workflows to run again", |screen| {
        let stopped = &screen.runs.standing.everything_stopped;
        stopped.is_none().then_some(())
    });
    screen.close();
}

#[test]
fn a_workflow_that_is_on_is_tried_without_a_real_run_and_a_try_is_stopped_like_one() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("On already");
    assert_eq!(computer.real_runs(), Vec::new());

    // Tried while on: a trial run, and no run of the workflow.
    let run = screen.tried(&on, "try-while-on");
    let question = screen.question(&run);
    assert!(question.trial);
    assert_eq!(computer.real_runs(), Vec::new());
    // A real run starts beside it: the try holds no turn up.
    let real = screen.started(&on, "press-1");
    assert_ne!(real, run);

    // Stopping the try is the same Stop as for any run.
    screen.send(WorkflowCommand::StopRun {
        run: run.clone(),
        by: PersonAt::ThisComputer,
    });
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    let watched = ended_watch(&mut screen, &run);
    assert!(watched.trial);
    assert_eq!(
        watched.trial_result.map(|result| result.end()),
        Some(TryEnd::Stopped),
        "a try that was stopped did not get to the end"
    );
    // The real run is still waiting for its own answer.
    let waiting = screen.question(&real);
    assert!(!waiting.trial);
    screen.close();
}

#[test]
fn a_trys_question_is_moved_on_now_and_a_real_runs_never_is() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Wait for me");

    // A real run's question gets its full time.
    let real = screen.started(&on, "press-1");
    let asked = screen.question(&real);
    screen.send(WorkflowCommand::FinishWaitNow {
        run: real.clone(),
        wait: asked.wait,
    });
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::FinishWait);
    assert_eq!(refused.run, Some(real.clone()));
    assert_eq!(
        refused.reason,
        "This is a real run, and a real run gives every question its full time. Only a test run \
         can be moved on."
    );
    assert_eq!(kinds(&computer.disk, &real).last(), Some(&"asked"));

    // A try's question is treated as unanswered now, and the try goes on as
    // the workflow says it does when nobody answers: here, it ends.
    let run = screen.tried(&on, "try-1");
    let question = screen.until("the try to ask", |screen| {
        screen
            .runs
            .questions
            .iter()
            .find(|question| question.run == run)
            .cloned()
    });
    screen.send(WorkflowCommand::FinishWaitNow {
        run: run.clone(),
        wait: question.wait.clone(),
    });
    let finished = screen.next(|event| match event {
        WorkflowEvent::FinishedNow { run, wait } => Some((run.clone(), wait.clone())),
        _ => None,
    });
    assert_eq!(finished, (run.clone(), question.wait.clone()));
    let watched = ended_watch(&mut screen, &run);
    assert_eq!(watched.status, "Ended early. Nothing was changed.");
    let early = watched
        .trial_result
        .and_then(|result| result.ended_early)
        .expect("nobody answered, and that ends it early");
    assert!(
        early
            .words
            .starts_with("The test run ended early, because nobody answered \""),
        "{}",
        early.words
    );
    // Moved on twice: the second finds nothing open.
    screen.send(WorkflowCommand::FinishWaitNow {
        run: run.clone(),
        wait: question.wait,
    });
    assert_eq!(screen.refusal().asked, RunAsked::FinishWait);
    // The real run was not touched.
    assert_eq!(kinds(&computer.disk, &real).last(), Some(&"asked"));
    screen.close();
}

#[test]
fn a_yes_given_to_a_try_is_no_yes_to_a_real_run_and_the_other_way_round() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Ask twice");
    let real = screen.started(&on, "press-1");
    let real_question = screen.question(&real);
    let trying = screen.tried(&on, "try-1");
    let try_question = screen.until("the try to ask", |screen| {
        screen
            .runs
            .questions
            .iter()
            .find(|question| question.run == trying)
            .cloned()
    });
    // The same words, the same step, and not the same question.
    assert_eq!(real_question.words, try_question.words);
    assert_eq!(real_question.wait, try_question.wait);
    assert_ne!(real_question.content, try_question.content);
    assert!(try_question.trial && !real_question.trial);

    // The try's yes, aimed at the real run.
    screen.send(WorkflowCommand::Answer {
        run: real.clone(),
        wait: real_question.wait.clone(),
        answer: Answer::Yes,
        content: try_question.content,
        by: PersonAt::ThisComputer,
    });
    assert_eq!(screen.refusal().asked, RunAsked::Answer);
    // The real run's yes, aimed at the try.
    screen.send(WorkflowCommand::Answer {
        run: trying.clone(),
        wait: try_question.wait.clone(),
        answer: Answer::Yes,
        content: real_question.content,
        by: PersonAt::ThisComputer,
    });
    assert_eq!(screen.refusal().asked, RunAsked::Answer);

    // Neither was answered, and nothing ran because of it.
    assert_eq!(kinds(&computer.disk, &real).last(), Some(&"asked"));
    assert_eq!(kinds(&computer.disk, &trying).last(), Some(&"asked"));
    assert_eq!(
        computer.script.said(),
        ["Starting"],
        "the real run's first line only"
    );

    // Each takes its own yes. The try's changes nothing; the real run's
    // lets the real step through.
    screen.answer(&try_question, Answer::Yes);
    let watched = ended_watch(&mut screen, &trying);
    assert!(watched.trial_result.is_some_and(|result| result.worked));
    assert_eq!(computer.script.said(), ["Starting"]);
    screen.answer(&real_question, Answer::Yes);
    screen.send(WorkflowCommand::OpenRun { run: real.clone() });
    screen.ended(&real);
    assert_eq!(computer.script.said(), ["Starting", "Done"]);
    screen.close();
}

#[test]
fn the_list_of_runs_is_given_a_page_at_a_time_with_tries_marked() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.build("Greet", vec![say("hello", "Hello")]);
    // More runs than a page holds. Tries count against no limit, so they
    // are the quickest way to have many; one real run goes among them.
    let on = screen.put_to_use(&on);
    let real = screen.started(&on, "press-1");
    screen.send(WorkflowCommand::OpenRun { run: real.clone() });
    screen.ended(&real);
    let more = MAX_RUNS_SHOWN + 6;
    for index in 0..more {
        let run = screen.tried(&on, &format!("try-{index}"));
        ended_watch(&mut screen, &run);
    }
    // The real run, and these.
    let all = more + 1;

    screen.send(WorkflowCommand::ListRuns {
        workflow: on.id.clone(),
    });
    let first = screen.until("the newest page", |screen| {
        screen
            .runs
            .listed
            .as_ref()
            .filter(|listed| listed.workflow == on.id && listed.runs.len() == MAX_RUNS_SHOWN)
            .map(|listed| (**listed).clone())
    });
    assert_eq!(first.older, u64::try_from(all - MAX_RUNS_SHOWN).unwrap());
    assert!(first.runs.iter().all(|row| row.trial && !row.in_progress));
    let starts: Vec<_> = first.runs.iter().map(|row| row.started_at).collect();
    let mut newest_first = starts.clone();
    newest_first.sort_by(|a, b| b.cmp(a));
    assert_eq!(starts, newest_first, "the newest first");

    // The next page carries on from the last row, and is the last.
    let after = first.cursor().expect("there are older runs to ask for");
    screen.send(WorkflowCommand::MoreRuns {
        workflow: on.id.clone(),
        after: after.clone(),
    });
    let rest = screen.next(|event| match event {
        WorkflowEvent::MoreRuns {
            workflow,
            after: asked,
            runs,
            last,
        } if *asked == after => Some((workflow.clone(), runs.clone(), *last)),
        _ => None,
    });
    assert_eq!(rest.0, on.id);
    assert!(rest.2, "nothing older is left");
    assert_eq!(rest.1.len(), all - MAX_RUNS_SHOWN);
    assert_eq!(
        rest.1
            .iter()
            .filter(|row| !row.trial)
            .map(|row| &row.run)
            .collect::<Vec<_>>(),
        [&real],
        "the one real run is among the oldest, and is not marked as a try"
    );
    let listed = screen.until("the whole list", |screen| {
        screen
            .runs
            .listed
            .as_ref()
            .filter(|listed| listed.runs.len() == all)
            .map(|listed| (**listed).clone())
    });
    assert_eq!(listed.older, 0);
    assert_eq!(listed.cursor(), None);
    let mut names: Vec<&RunId> = listed.runs.iter().map(|row| &row.run).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), all, "no run is listed twice or left out");

    // Asking past the end gives an empty last page.
    screen.send(WorkflowCommand::MoreRuns {
        workflow: on.id.clone(),
        after: listed.runs.last().unwrap().cursor().unwrap(),
    });
    let past = screen.next(|event| match event {
        WorkflowEvent::MoreRuns { runs, last, .. } => Some((runs.len(), *last)),
        _ => None,
    });
    assert_eq!(past, (0, true));
    screen.close();
}

#[test]
fn a_try_of_a_workflow_that_is_off_goes_on_after_a_restart_and_is_not_stopped() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let made = screen.build(
        "Kept and tried",
        vec![say("first", "Starting"), ask("ask"), say("last", "Done")],
    );
    // Kept as a version, so the copy the try runs can be found again after
    // Sovra is closed. It is off, and was never on.
    let kept = match screen.desk(DeskCommand::KeepVersion {
        id: made.id.clone(),
    }) {
        DeskEvent::Changed { view, .. } => view,
        other => panic!("a version is kept: {other:?}"),
    };
    assert_eq!(kept.hash, made.hash);
    assert!(!kept.on);
    let run = screen.tried(&kept, "try-1");
    let asked = screen.question(&run);
    assert!(asked.trial);
    screen.close();

    // Sovra starts again. The try is still asking, and it was not stopped
    // for being a run of a workflow that is off.
    let mut screen = computer.start();
    let question = screen.question(&run);
    assert!(question.trial);
    assert_eq!(question.content, asked.content);
    screen.answer(&question, Answer::Yes);
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    let watched = ended_watch(&mut screen, &run);
    assert!(
        watched.trial_result.is_some_and(|result| result.worked),
        "{}",
        watched.status
    );
    assert!(
        !screen
            .told
            .iter()
            .any(|event| matches!(event, WorkflowEvent::Stopped { .. })),
        "nothing was stopped"
    );
    assert_eq!(computer.script.calls(), Vec::new());
    // The desk notes how the try went.
    once_tried(&mut screen, &kept.id);
    screen.close();
}

/// The workflow as the desk has it now.
fn opened(screen: &mut Screen, id: &WorkflowId) -> Box<WorkflowView> {
    screen
        .client
        .send(Command::WorkflowDesk(DeskCommand::Open { id: id.clone() }))
        .expect("the runtime takes desk commands");
    loop {
        if let Event::WorkflowDesk(DeskEvent::Opened { view }) = screen.take_one()
            && view.id == *id
        {
            return view;
        }
    }
}

/// The workflow once the desk has noted a try of it as it is now, also when
/// that was told before anyone looked.
fn once_tried(screen: &mut Screen, id: &WorkflowId) -> Box<WorkflowView> {
    let given_up = Instant::now() + Duration::from_secs(30);
    loop {
        let now = opened(screen, id);
        if now.tried.is_some() {
            return now;
        }
        assert!(Instant::now() < given_up, "the desk never noted the try");
        pause(Duration::from_millis(5));
    }
}

/// The workflow once the desk has noted a try of it.
fn noted(screen: &mut Screen, id: &WorkflowId) -> Box<WorkflowView> {
    loop {
        if let Event::WorkflowDesk(DeskEvent::Tried { view }) = screen.take_one()
            && view.id == *id
        {
            return view;
        }
    }
}

fn asking_steps() -> Vec<Step> {
    vec![say("first", "Starting"), ask("ask"), say("last", "Done")]
}

/// Reads a text file in a folder. The script says what is in it.
fn read_a_file(name: &str) -> Step {
    let folder = if cfg!(windows) {
        "C:\\Users\\Sam\\Inbox"
    } else {
        "/home/sam/Inbox"
    };
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from("files.read_text"),
        connection: None,
        inputs: [
            ("file".to_owned(), Input::Value(Value::text("list.txt"))),
            ("folder".to_owned(), Input::Value(Value::text(folder))),
        ]
        .into(),
    })
}

/// Waits for something on the test's own disk, which tells nobody.
fn wait_for(what: &str, ready: impl Fn() -> bool) {
    let given_up = Instant::now() + Duration::from_secs(30);
    while !ready() {
        assert!(Instant::now() < given_up, "gave up on: {what}");
        pause(Duration::from_millis(5));
    }
}

#[test]
fn a_try_that_ends_after_the_workflow_was_changed_says_nothing_about_what_it_is_now() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Being changed", asking_steps());
    let run = screen.tried(&made, "try-1");
    let question = screen.question(&run);

    // The person changes the workflow while the try waits for their answer.
    let changed = screen.change(
        &made.id,
        vec![Edit::Rename {
            title: Some("Changed meanwhile".into()),
            description: None,
        }],
    );
    assert_ne!(changed.hash, made.hash);

    // The try goes on with the copy it was started on, and works.
    screen.answer(&question, Answer::Yes);
    let watched = ended_watch(&mut screen, &run);
    assert_eq!(watched.definition, Some(made.hash));
    let result = watched.trial_result.expect("how the try went");
    assert!(result.worked && result.definition == made.hash);

    // It was a try of something the workflow no longer is. The next try the
    // desk notes is the one of the workflow as it is now.
    let now = opened(&mut screen, &made.id);
    assert_eq!(now.tried, None);
    let tried = screen.try_it(&now);
    assert_eq!(tried.hash, changed.hash);
    assert_eq!(
        tried.tried.as_ref().map(|tried| (tried.hash, tried.worked)),
        Some((changed.hash, true))
    );
    screen.close();
}

#[test]
fn of_two_tries_at_once_one_that_worked_is_enough_whichever_ends_first() {
    let computer = Computer::new();
    let mut screen = computer.start();

    // The one that works ends first. The other, which the person says no to,
    // takes nothing back.
    let made = screen.build("Works, then a no", asking_steps());
    let works = screen.tried(&made, "try-1");
    let does_not = screen.tried(&made, "try-2");
    assert_ne!(works, does_not, "two presses are two tries");
    let first = screen.question(&works);
    let second = screen.question(&does_not);
    assert_ne!(first.content, second.content, "each has its own question");
    screen.answer(&first, Answer::Yes);
    let tried = noted(&mut screen, &made.id);
    assert!(tried.tried.as_ref().is_some_and(|tried| tried.worked));
    screen.answer(&second, Answer::No);
    let watched = ended_watch(&mut screen, &does_not);
    assert!(watched.trial_result.is_some_and(|result| !result.worked));
    let now = opened(&mut screen, &made.id);
    assert_eq!(now.tried, tried.tried);

    // The other way round: the no is heard first, and said as what it is.
    let made = screen.build("A no, then works", asking_steps());
    let does_not = screen.tried(&made, "try-1");
    let works = screen.tried(&made, "try-2");
    let first = screen.question(&does_not);
    let second = screen.question(&works);
    screen.answer(&first, Answer::No);
    let tried = noted(&mut screen, &made.id);
    let ended = tried
        .tried
        .as_ref()
        .map(sovra_core::workflow_desk::Tried::end);
    assert_eq!(ended, Some(TryEnd::SaidNo));
    screen.answer(&second, Answer::Yes);
    let tried = noted(&mut screen, &made.id);
    assert!(tried.tried.as_ref().is_some_and(|tried| tried.worked));
    assert_eq!(computer.script.calls(), Vec::new());
    screen.close();
}

#[test]
fn a_try_waiting_for_an_answer_has_not_worked_and_silence_counts_as_the_workflow_says() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Silence is no", asking_steps());
    let run = screen.tried(&made, "try-1");
    let question = screen.question(&run);

    // The question is open: the try has not ended, so nothing counts yet.
    let now = opened(&mut screen, &made.id);
    assert_eq!(now.tried, None);

    // Nobody answers. Here silence ends the run, so the try did not show the
    // rest of the workflow, and says so. There is nothing to fix.
    screen.send(WorkflowCommand::FinishWaitNow {
        run: run.clone(),
        wait: question.wait,
    });
    let tried = noted(&mut screen, &made.id);
    assert!(tried.tried.as_ref().is_some_and(|tried| !tried.worked));
    let ended = tried
        .tried
        .as_ref()
        .map(sovra_core::workflow_desk::Tried::end);
    assert_eq!(ended, Some(TryEnd::NobodyAnswered));
    // Nothing waits for a try that worked.
    assert_eq!(tried.turn_on_words(), [""; 0]);

    // A workflow that carries on when nobody answers is shown to its end
    // without an answer, and that is a try that worked.
    let mut carries_on = asking_steps();
    let Some(Step::AskMeFirst(asking)) = carries_on.get_mut(1) else {
        panic!("the second step asks");
    };
    asking.on_expiry = OnExpiry::Skip;
    asking.answer = AskKind::Choice {
        options: vec!["Today".into(), "Tomorrow".into()],
    };
    let made = screen.build("Silence is fine", carries_on);
    let run = screen.tried(&made, "try-2");
    let question = screen.question(&run);
    screen.send(WorkflowCommand::FinishWaitNow {
        run: run.clone(),
        wait: question.wait,
    });
    let tried = noted(&mut screen, &made.id);
    assert!(tried.tried.as_ref().is_some_and(|tried| tried.worked));
    screen.close();
}

#[test]
fn a_try_that_a_restart_cut_short_never_counts_as_one_that_worked() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    // Never kept as a version, so the copy the try runs is in memory alone.
    let made = screen.build("Cut short", asking_steps());
    let run = screen.tried(&made, "try-1");
    screen.question(&run);
    screen.close();

    let mut screen = computer.start();
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    let watched = ended_watch(&mut screen, &run);
    assert!(watched.trial);
    assert_eq!(watched.trial_result, None, "it says nothing of how it went");
    assert!(
        watched
            .status
            .contains("Sovra was closed during this test run"),
        "{}",
        watched.status
    );
    let now = opened(&mut screen, &made.id);
    assert_eq!(now.hash, made.hash, "the workflow itself is as it was");
    assert_eq!(now.tried, None);

    // Tried again, and this one counts.
    let tried = screen.try_it(&now);
    assert!(tried.tried.is_some_and(|tried| tried.worked));
    screen.close();
}

#[test]
fn a_try_that_worked_still_counts_after_a_restart() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let made = screen.build("Tried yesterday", asking_steps());
    let tried = screen.try_it(&made);
    assert!(tried.tried.is_some());
    screen.close();

    let mut screen = computer.start();
    let now = opened(&mut screen, &made.id);
    assert_eq!(now.tried, tried.tried);
    screen.close();
}

#[test]
fn the_end_of_a_try_that_nobody_was_told_of_reaches_the_desk_all_the_same() {
    // A driver that keeps one notice. Many tries that end together push each
    // other's ends out before anyone has read them. There are more of them
    // than the driver keeps copies of, too. The look that is made once in a
    // while is put off, so that only having missed something brings one.
    let mut computer = Computer::new();
    computer.settings.notices_kept = 1;
    computer.settings.longest_nap = Duration::from_secs(600);
    let mut screen = computer.start();
    let made: Vec<Box<WorkflowView>> = (0..24)
        .map(|index| screen.build(&format!("Workflow {index}"), asking_steps()))
        .collect();
    let questions: Vec<QuestionRow> = made
        .iter()
        .map(|view| {
            let run = screen.tried(view, "try-1");
            screen.question(&run)
        })
        .collect();
    for question in &questions {
        screen.answer(question, Answer::Yes);
    }
    for view in &made {
        let tried = once_tried(&mut screen, &view.id).tried;
        assert!(tried.is_some_and(|tried| tried.worked), "{}", view.id);
    }
    assert_eq!(computer.script.calls(), Vec::new());
    screen.close();
}

#[test]
fn a_try_whose_store_failed_on_its_last_entry_is_heard_of() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Ends in silence", asking_steps());
    let run = screen.tried(&made, "try-1");
    let question = screen.question(&run);
    // The end is written, the store says it was not, and then nothing can be
    // read. The driver finds the run ended later on.
    computer.disk.lose_the_next_end();
    screen.answer(&question, Answer::Yes);
    wait_for("the try to end", || {
        kinds(&computer.disk, &run).last() == Some(&"ended")
    });
    pause(Duration::from_millis(300));
    computer.disk.break_loads(false);

    let watched = ended_watch(&mut screen, &run);
    assert!(watched.trial_result.is_some_and(|result| result.worked));
    once_tried(&mut screen, &made.id);
    screen.close();
}

#[test]
fn a_try_that_ends_while_its_store_is_busy_is_shown_and_noted_once_it_is_not() {
    let computer = Computer::new();
    let gate = computer.script.hold_reads();
    let mut screen = computer.start();
    let made = screen.build("Read it", vec![read_a_file("read"), say("last", "Done")]);
    let run = screen.tried(&made, "try-1");
    let reading = run.clone();
    screen.until("the try to be shown reading", move |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| {
                watched.run == reading && watched.steps[0].state == StepState::Running
            })
            .map(|_| ())
    });

    // The try ends while no run can be read back. Its last notice comes and
    // goes, and nothing it says could be looked up.
    computer.disk.break_loads(true);
    gate.notify_one();
    wait_for("the try to end", || {
        kinds(&computer.disk, &run).last() == Some(&"ended")
    });
    pause(Duration::from_millis(500));
    computer.disk.break_loads(false);

    // Nobody asks, and nothing else happens: both are made up for.
    let watched = ended_watch(&mut screen, &run);
    assert!(watched.trial_result.is_some_and(|result| result.worked));
    assert_eq!(watched.steps[0].state, StepState::Done, "a read is done");
    assert_eq!(watched.steps[1].state, StepState::WouldDo);
    once_tried(&mut screen, &made.id);
    screen.close();
}

#[test]
fn a_try_the_desk_cannot_write_down_is_said_to_be_under_runs() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let made = screen.build("On a full disk", asking_steps());
    let run = screen.tried(&made, "try-1");
    let question = screen.question(&run);

    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    saved.break_writes(true);
    screen.answer(&question, Answer::Yes);
    let told = screen.next(|event| match event {
        WorkflowEvent::Failed { message } => Some(message.clone()),
        _ => None,
    });
    assert_eq!(
        told,
        "Sovra could not save how a test run went beside its workflow. You can still see that test \
         run under Past runs."
    );
    let now = opened(&mut screen, &made.id);
    assert_eq!(now.tried, None, "what was not saved is not shown");

    // With room on the disk again, a try is noted.
    saved.break_writes(false);
    let tried = screen.try_it(&now);
    assert!(tried.tried.is_some_and(|tried| tried.worked));
    screen.close();
}

/// Presses **Try it** and gives back why nothing was tried.
fn not_tried(screen: &mut Screen, view: &WorkflowView, press: &str) -> String {
    screen.send(WorkflowCommand::TryNow {
        workflow: view.id.clone(),
        seen: view.hash,
        press: press.into(),
        by: PersonAt::ThisComputer,
    });
    let refused = screen.refusal();
    assert_eq!(refused.asked, RunAsked::Try);
    assert_eq!(refused.press.as_deref(), Some(press));
    refused.reason
}

#[test]
fn only_so_many_tries_of_a_workflow_go_at_once_and_a_press_sent_twice_is_not_one_more() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Stuck button");
    // Many presses at once: only so many tries start, and the rest are told
    // why, in words.
    let presses = MAX_TRIES_AT_ONCE + 5;
    for index in 0..presses {
        screen.send(WorkflowCommand::TryNow {
            workflow: on.id.clone(),
            seen: on.hash,
            press: format!("try-{index}"),
            by: PersonAt::ThisComputer,
        });
    }
    let answers: Vec<Result<(String, RunId), String>> = (0..presses)
        .map(|_| {
            screen.next(|event| match event {
                WorkflowEvent::TryAnswered { press, answer, .. } => {
                    Some(Ok((press.clone(), answer.run().clone())))
                }
                WorkflowEvent::Refused(refusal) => Some(Err(refusal.reason.clone())),
                _ => None,
            })
        })
        .collect();
    let started: Vec<(String, RunId)> = answers
        .iter()
        .filter_map(|answer| answer.clone().ok())
        .collect();
    assert_eq!(started.len(), MAX_TRIES_AT_ONCE);
    for refused in answers.iter().filter_map(|answer| answer.as_ref().err()) {
        assert_eq!(
            refused,
            "3 test runs of this workflow are still going. Finish or stop one of them first."
        );
    }

    // A press that did start one is told which, room or none.
    let (press, run) = started[0].clone();
    screen.send(WorkflowCommand::TryNow {
        workflow: on.id.clone(),
        seen: on.hash,
        press,
        by: PersonAt::ThisComputer,
    });
    let again = screen.next(|event| match event {
        WorkflowEvent::TryAnswered { answer, .. } => Some(answer.clone()),
        _ => None,
    });
    assert_eq!(again, TryAnswer::AlreadyStarted { run: run.clone() });

    // Another workflow is tried, and this one is run for real, as ever.
    let other = screen.build("Another", vec![say("hello", "Hello")]);
    let of_other = screen.tried(&other, "try-0");
    ended_watch(&mut screen, &of_other);
    screen.started(&on, "press-1");

    // One of them stopped, there is room for one more.
    screen.send(WorkflowCommand::StopRun {
        run: run.clone(),
        by: PersonAt::ThisComputer,
    });
    screen.next(|event| match event {
        WorkflowEvent::Stopped { stopped, .. } => stopped.contains(&run).then_some(()),
        _ => None,
    });
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    ended_watch(&mut screen, &run);
    screen.tried(&on, "try-after");
    not_tried(&mut screen, &on, "try-too-many");
    screen.close();
}

#[test]
fn only_so_many_tries_of_a_workflow_start_in_one_day() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let made = screen.build("Tried all day", vec![say("hello", "Hello")]);
    for index in 0..MAX_TRIES_A_DAY {
        let run = screen.tried(&made, &format!("try-{index}"));
        ended_watch(&mut screen, &run);
    }
    assert_eq!(
        not_tried(&mut screen, &made, "one-too-many"),
        "This workflow had 100 test runs today, and that is the most in one day. Start one again \
         tomorrow."
    );
    assert_eq!(computer.disk.runs().len(), MAX_TRIES_A_DAY);
    // It is run as ever: tries use up none of its runs.
    let now = opened(&mut screen, &made.id);
    let on = screen.put_to_use(&now);
    let run = screen.started(&on, "press-1");
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Hello"]);
    screen.close();
}

#[test]
fn a_run_that_ends_while_its_store_is_busy_is_shown_as_ended_once_it_is_not() {
    let computer = Computer::new();
    let gate = computer.script.hold_reads();
    let mut screen = computer.start();
    let made = screen.build("Read it for real", vec![read_a_file("read")]);
    let on = screen.put_to_use(&made);
    let run = screen.started(&on, "press-1");
    screen.until("the run to be shown reading", |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run && watched.steps[0].state == StepState::Running)
            .map(|_| ())
    });
    computer.disk.break_loads(true);
    gate.notify_one();
    wait_for("the run to end", || {
        kinds(&computer.disk, &run).last() == Some(&"ended")
    });
    pause(Duration::from_millis(500));
    computer.disk.break_loads(false);
    // No notice comes any more, and nobody asks.
    screen.ended(&run);
    screen.close();
}

/// The next word about a workflow whose runs stop because it is off: which
/// runs stopped, and which have not yet.
fn stopped_for(screen: &mut Screen, id: &WorkflowId) -> (Vec<RunId>, Vec<(RunId, String)>) {
    screen.next(|event| match event {
        WorkflowEvent::Stopped {
            what,
            stopped,
            not_stopped,
            ..
        } if *what == StopWhat::TurnedOff(id.clone()) => {
            Some((stopped.clone(), not_stopped.clone()))
        }
        _ => None,
    })
}

#[test]
fn turning_off_goes_on_stopping_a_run_until_the_stop_is_saved() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Off on a full disk");
    let run = screen.started(&on, "press-1");
    screen.question(&run);

    computer.disk.break_appends(true);
    assert!(matches!(
        screen.desk(DeskCommand::TurnOff {
            id: on.id.clone(),
            by: PersonAt::ThisComputer
        }),
        DeskEvent::TurnedOff { .. }
    ));
    // The person is told that it has not held yet, and that Sovra goes on.
    let (stopped, not_yet) = stopped_for(&mut screen, &on.id);
    assert_eq!(stopped, Vec::new());
    let [(which, why)] = not_yet.as_slice() else {
        panic!("one run is still going: {not_yet:?}");
    };
    assert_eq!(*which, run);
    assert_eq!(
        why,
        "Sovra could not write this stop down yet. The run starts nothing more while Sovra is \
         open, and Sovra keeps trying to write it down."
    );
    assert_eq!(kinds(&computer.disk, &run).last(), Some(&"asked"));

    // Nobody presses anything again. Once the disk takes it, the run stops,
    // and the screen that watches it is shown that it has.
    computer.disk.break_appends(false);
    assert_eq!(screen.ended(&run), "You stopped it.");
    assert_eq!(kinds(&computer.disk, &run).last(), Some(&"ended"));
    assert_eq!(computer.script.said(), ["Starting"]);
    screen.close();
}

#[test]
fn turning_off_asks_again_when_the_store_cannot_say_which_runs_there_are() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Off with no list");
    computer.disk.break_lists(true);
    screen.desk(DeskCommand::TurnOff {
        id: on.id.clone(),
        by: PersonAt::ThisComputer,
    });
    // Nothing is known to have been stopped, so that is not what is said.
    let told = screen.next(|event| match event {
        WorkflowEvent::Failed { message } => Some(message.clone()),
        _ => None,
    });
    assert_eq!(
        told,
        "A workflow was turned off, and Sovra could not find its runs to stop them yet. It goes \
         on trying."
    );
    // Turned on again meanwhile, its runs are wanted, and none is stopped.
    computer.disk.break_lists(false);
    let now = opened(&mut screen, &on.id);
    let on = screen.put_to_use(&now);
    let run = screen.started(&on, "press-1");
    let question = screen.question(&run);
    pause(Duration::from_millis(200));
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Starting", "Done"]);
    screen.close();
}

/// A computer on which Sovra was closed in the middle of a run's first step,
/// just after the workflow was turned off on a phone, and before the stop
/// could be saved. Gives back the workflow and the run.
fn closed_while_turning_off() -> (Computer, WorkflowId, RunId) {
    let computer = Computer::that_keeps_workflows();
    computer.script.hold_reads();
    let mut screen = computer.start();
    let made = screen.build(
        "Off, then closed",
        vec![read_a_file("read"), say("last", "Done")],
    );
    let timed = screen.change(&made.id, vec![on_weekdays(9)]);
    let on = screen.put_to_use(&timed);
    screen.run(&on.id, on.hash, "press-1", true);
    let run = screen.starts();
    screen.until("the run to be shown reading", |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run && watched.steps[0].state == StepState::Running)
            .map(|_| ())
    });
    computer.disk.break_appends(true);
    screen.desk(DeskCommand::TurnOff {
        id: on.id.clone(),
        by: PersonAt::Phone {
            device: "Sam's phone".into(),
        },
    });
    let (_, not_yet) = stopped_for(&mut screen, &on.id);
    assert_eq!(not_yet.len(), 1, "the stop is not saved");
    screen.close();
    computer.script.hold_nothing();
    assert_eq!(kinds(&computer.disk, &run), ["started", "planned"]);
    (computer, on.id, run)
}

#[test]
fn a_run_of_a_workflow_that_is_off_waits_for_a_store_that_cannot_list_runs_after_a_restart() {
    let (computer, id, run) = closed_while_turning_off();
    let calls = computer.script.calls();
    // Everything can be written again, and nobody can be told which runs
    // there are: Sovra cannot know that one has to be stopped.
    computer.disk.break_appends(false);
    computer.disk.break_lists(true);
    let mut screen = computer.start_with(WorkflowStoreTaker::ready(computer.store()));
    pause(Duration::from_millis(400));
    assert_eq!(
        kinds(&computer.disk, &run),
        ["started", "planned"],
        "nothing takes the run up"
    );
    assert_eq!(computer.script.calls(), calls);

    // Once it can, the run is stopped before it is taken up.
    computer.disk.break_lists(false);
    let (stopped, _) = stopped_for(&mut screen, &id);
    assert_eq!(stopped, std::slice::from_ref(&run));
    wait_for("the driver to end the run", || {
        kinds(&computer.disk, &run).last() == Some(&"ended")
    });
    assert_eq!(computer.script.calls(), calls, "no step was done again");
    screen.close();
}

#[test]
fn a_run_of_a_workflow_that_is_off_does_no_step_after_a_restart() {
    let (computer, id, run) = closed_while_turning_off();
    let calls = computer.script.calls();

    // Sovra starts, and still cannot save. It runs nothing, and says why.
    let mut screen = computer.start_with(WorkflowStoreTaker::ready(computer.store()));
    let told = screen.next(|event| match event {
        WorkflowEvent::Failed { message } => Some(message.clone()),
        _ => None,
    });
    assert_eq!(
        told,
        "Sovra could not stop the runs of a workflow that is off, so it is not running any \
         workflow yet. It goes on trying."
    );
    // Once it can, the run is stopped before anything takes it up.
    computer.disk.break_appends(false);
    let (stopped, not_yet) = stopped_for(&mut screen, &id);
    assert_eq!(stopped, std::slice::from_ref(&run));
    assert_eq!(not_yet, Vec::new());
    wait_for("the driver to end the run", || {
        kinds(&computer.disk, &run).last() == Some(&"ended")
    });
    assert_eq!(
        kinds(&computer.disk, &run),
        [
            "started", "planned", "resumed", "stopped", "resumed", "ended"
        ]
    );
    assert_eq!(computer.script.calls(), calls, "no step was done again");
    assert_eq!(computer.script.said(), Vec::<String>::new());
    // Its history says where the workflow was turned off, also across the
    // restart.
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    assert_eq!(screen.ended(&run), "You stopped it, from \"Sam's phone\".");

    // Everything else works: turned on again, it runs from the start.
    let now = opened(&mut screen, &id);
    assert!(!now.on);
    let on = screen.put_to_use(&now);
    screen.run(&on.id, on.hash, "press-2", true);
    let run = screen.starts();
    screen.ended(&run);
    assert_eq!(computer.script.said(), ["Done"]);
    screen.close();
}

// ---------------------------------------------------------------------------
// What a screen is told of a run, and one row for every workflow
// ---------------------------------------------------------------------------

/// How the workflows' runs were told to this screen so far.
fn latest_told(screen: &Screen) -> usize {
    screen
        .told
        .iter()
        .filter(|event| matches!(event, WorkflowEvent::Latest { .. }))
        .count()
}

#[test]
fn an_opened_run_comes_once_with_the_workflow_it_was_made_from() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Morning note");
    let from = screen.told.len();
    let run = screen.started(&on, "press-1");
    screen.question(&run);
    screen.until("the run to be shown", |screen| {
        screen.runs.made_from().map(|_| ())
    });

    // The workflow is changed while the run goes on.
    let changed = screen.change(
        &on.id,
        vec![Edit::Rename {
            title: Some("Evening note".into()),
            description: None,
        }],
    );
    assert_ne!(changed.hash, on.hash);
    let question = screen.question(&run);
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);

    // The run is still drawn from the version it started with.
    let watched = screen.runs.watched.clone().unwrap();
    assert_eq!(watched.definition, Some(on.hash));
    assert_eq!(watched.title, "Morning note");
    let made_from = screen.runs.made_from().and_then(MadeFrom::definition);
    assert_eq!(made_from.map(Definition::hash), Some(on.hash));
    // It came with the first of all the news of the run, and never again.
    let told: Vec<bool> = screen.told[from..]
        .iter()
        .filter_map(|event| match event {
            WorkflowEvent::Run {
                run: told,
                made_from,
            } if told.run == run => Some(made_from.is_some()),
            _ => None,
        })
        .collect();
    assert!(told.len() > 1, "{told:?}");
    assert!(told[0]);
    assert!(!told[1..].contains(&true), "{told:?}");

    // Opened once more, it comes once more.
    let from = screen.told.len();
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    screen.until("the run to be opened again", move |screen| {
        screen.told[from..]
            .iter()
            .any(|event| {
                matches!(
                    event,
                    WorkflowEvent::Run {
                        made_from: Some(_),
                        ..
                    }
                )
            })
            .then_some(())
    });
    screen.close();
}

#[test]
fn a_row_and_an_opened_run_say_who_started_it_from_where_and_when_it_ended() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Morning note");
    screen.send(WorkflowCommand::RunNow {
        workflow: on.id.clone(),
        seen: on.hash,
        press: "press-1".into(),
        by: PersonAt::Phone {
            device: "Sam's phone".into(),
        },
        scheduled_too: false,
        agreed: false,
        chat: None,
    });
    let StartAnswer::Started { run } = screen.start_answer() else {
        panic!("the run starts");
    };
    // The window does not turn to a run that was started on a phone. Its
    // person opens it.
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    let question = screen.question(&run);
    assert_eq!(question.who_words(), "You can answer.");
    assert_eq!(
        question.if_nobody_words().as_deref(),
        Some("If nobody answers in time, the workflow stops.")
    );
    screen.answer(&question, Answer::No);
    screen.ended(&run);

    let watched = screen.runs.watched.clone().unwrap();
    let words = watched.started_by.as_ref().map(StartedBy::words);
    assert_eq!(
        words.as_deref(),
        Some("You started it, from \"Sam's phone\".")
    );
    assert!(watched.ended_at >= watched.started_at && watched.ended_at.is_some());
    // The step says why nothing came after it.
    let whys: Vec<Option<&str>> = watched
        .steps
        .iter()
        .map(|step| step.why.as_deref())
        .collect();
    assert_eq!(whys, [None, Some("You said no."), None]);

    screen.send(WorkflowCommand::ListRuns {
        workflow: on.id.clone(),
    });
    let row = {
        let run = run.clone();
        screen.until("the run to be listed", move |screen| {
            let listed = screen.runs.listed.as_ref()?;
            listed.runs.iter().find(|row| row.run == run).cloned()
        })
    };
    assert_eq!(row.started_by, watched.started_by);
    assert_eq!(row.ended_at, watched.ended_at);
    screen.close();
}

#[test]
fn a_question_says_who_is_asked_next_when_nobody_answers() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let Step::AskMeFirst(first) = ask("ask") else {
        panic!("a question");
    };
    let passed_on = Step::AskMeFirst(AskStep {
        on_expiry: OnExpiry::AskSomeoneElse {
            who: vec![Who::Person { name: "Kim".into() }],
            expires_after_ms: 60_000,
        },
        ..first
    });
    let made = screen.build("Ask around", vec![passed_on]);
    let on = screen.put_to_use(&made);
    let run = screen.started(&on, "press-1");
    let question = screen.question(&run);
    assert_eq!(question.asked_next, [Who::Person { name: "Kim".into() }]);
    assert_eq!(
        question.if_nobody_words().as_deref(),
        Some(
            "If nobody answers in time, it asks \"Kim\". If there is still no answer, the workflow \
             stops."
        )
    );
    screen.close();
}

#[test]
fn every_workflow_has_one_row_that_follows_its_runs_and_is_the_same_after_a_restart() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let one = screen.asking_workflow("One");
    let two = screen.asking_workflow("Two");
    // Each was tried, and that try is its latest run.
    for view in [&one, &two] {
        screen.try_it(view);
        let id = view.id.clone();
        let row = screen.until("the try to be the latest run", move |screen| {
            screen
                .runs
                .latest
                .get(&id)
                .filter(|row| row.going == 0)
                .cloned()
        });
        assert!(row.last.trial);
        assert!(row.last.ended_at.is_some());
    }

    let run = screen.started(&one, "press-1");
    screen.question(&run);
    let row = {
        let (id, run) = (one.id.clone(), run.clone());
        screen.until("the row to need the person", move |screen| {
            screen
                .runs
                .latest
                .get(&id)
                .filter(|row| row.last.run == run && row.needs_you)
                .cloned()
        })
    };
    assert_eq!(row.going, 1);
    assert!(row.last.in_progress && !row.last.trial);
    assert_eq!(row.last.status, "Waiting for an answer.");
    let question = screen.question(&run);
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    {
        let id = one.id.clone();
        screen.until("the row to say how it ended", move |screen| {
            screen
                .runs
                .latest
                .get(&id)
                .is_some_and(|row| {
                    row.going == 0
                        && !row.needs_you
                        && row.last.status == "It finished. Every step that should run has run."
                })
                .then_some(())
        });
    }
    let before = screen.runs.latest.clone();
    assert_eq!(before.len(), 2);
    screen.close();

    let mut screen = computer.start();
    screen.until("every row to be there again", |screen| {
        (screen.runs.latest.len() == 2).then_some(())
    });
    assert_eq!(screen.runs.latest, before);
    // Told once for all of them.
    assert_eq!(latest_told(&screen), 1);
    screen.close();
}

/// What `run` says of itself, once that starts with `begins`, and beside it
/// what the row of its workflow says of it.
fn run_and_row(
    screen: &mut Screen,
    workflow: &WorkflowId,
    run: &RunId,
    begins: &str,
) -> (String, String) {
    screen.send(WorkflowCommand::OpenRun { run: run.clone() });
    let (wanted, begins) = (run.clone(), begins.to_owned());
    let says = screen.until("the run to say so", move |screen| {
        screen
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == wanted && watched.status.starts_with(&begins))
            .map(|watched| watched.status.clone())
    });
    // The row is told a moment after the run at most. One that says something
    // else for good is given back as it is.
    let settled = Instant::now() + Duration::from_secs(2);
    loop {
        let row = screen.runs.latest.get(workflow).map(|row| &row.last);
        let status = row
            .filter(|row| row.run == *run)
            .map(|row| row.status.clone());
        if status.as_ref() == Some(&says) || Instant::now() > settled {
            return (says, status.expect("it is the newest run"));
        }
        if screen.events.is_empty() {
            pause(Duration::from_millis(10));
        } else {
            screen.take_one();
        }
    }
}

fn at_most_one_try() -> Edit {
    Edit::SetLimits {
        limits: Limits {
            tries_per_step: 1,
            ..Limits::starter()
        },
    }
}

/// One run has one sentence. The row of a workflow says of the newest run
/// what the run says of itself, word for word, in every state a run can be in.
#[test]
fn a_workflows_row_says_what_its_newest_run_says_of_itself() {
    let mut computer = Computer::that_keeps_workflows();
    // Long enough for a stopped run to be seen while its last step goes on.
    computer.settings.settle_wait = Duration::from_secs(60);
    let mut screen = computer.start();
    let mut said = Vec::new();

    let asks = screen.asking_workflow("Asks");
    let asking = screen.started(&asks, "press-asks");
    said.push(run_and_row(
        &mut screen,
        &asks.id,
        &asking,
        "Waiting for an answer.",
    ));

    let made = screen.build(
        "Waits",
        vec![
            Step::Wait(WaitStep {
                id: StepId::from("wait"),
                wait: WaitFor::Duration { ms: 1_800_000 },
            }),
            say("last", "Done"),
        ],
    );
    let waits = screen.put_to_use(&made);
    let waiting = screen.started(&waits, "press-waits");
    said.push(run_and_row(
        &mut screen,
        &waits.id,
        &waiting,
        "Waiting until ",
    ));

    for (title, words, begins) in [
        ("Fails", NOT_DONE, "Needs you: a step did not work."),
        (
            "Goes quiet",
            NOBODY_KNOWS,
            "Needs you: Sovra cannot tell whether a step happened.",
        ),
    ] {
        // Not safe to do twice, so nobody but a person can say it did not happen.
        let made = screen.build(title, vec![keep("keep", words)]);
        let made = screen.change(&made.id, vec![at_most_one_try()]);
        let on = screen.put_to_use(&made);
        let run = screen.started(&on, &format!("press-{title}"));
        said.push(run_and_row(&mut screen, &on.id, &run, begins));
    }

    // One that is in the middle of a step, then stopped there, then another
    // that waits for the step to be over.
    let made = screen.build("Reads", vec![read_a_file("read"), say("last", "Done")]);
    let reads = screen.put_to_use(&made);
    let gate = computer.script.hold_reads();
    let reading = screen.started(&reads, "press-reads");
    said.push(run_and_row(&mut screen, &reads.id, &reading, "Running."));
    screen.send(WorkflowCommand::StopRun {
        run: reading.clone(),
        by: PersonAt::ThisComputer,
    });
    said.push(run_and_row(
        &mut screen,
        &reads.id,
        &reading,
        "Stopping. You stopped it.",
    ));
    screen.press(&reads, "press-reads-again");
    let StartAnswer::Queued { run: next } = screen.start_answer() else {
        panic!("it waits for the stopped run to be over");
    };
    said.push(run_and_row(
        &mut screen,
        &reads.id,
        &next,
        "It starts when the run that was stopped",
    ));
    computer.script.hold_nothing();
    gate.notify_one();
    said.push(run_and_row(&mut screen, &reads.id, &next, "It finished."));

    // One behind another that nobody stopped.
    let made = screen.build("Queues", vec![ask("ask")]);
    let queues = screen.change(
        &made.id,
        vec![Edit::SetLimits {
            limits: Limits {
                overlap: Overlap::Queue,
                ..Limits::starter()
            },
        }],
    );
    let queues = screen.put_to_use(&queues);
    let first = screen.started(&queues, "press-queues");
    screen.question(&first);
    screen.press(&queues, "press-queues-again");
    let StartAnswer::Queued { run: behind } = screen.start_answer() else {
        panic!("the second run waits its turn");
    };
    said.push(run_and_row(
        &mut screen,
        &queues.id,
        &behind,
        "Waiting for its turn.",
    ));

    // Three that are over.
    let question = screen.question(&asking);
    screen.answer(&question, Answer::Yes);
    said.push(run_and_row(&mut screen, &asks.id, &asking, "It finished."));
    screen.send(WorkflowCommand::StopRun {
        run: waiting.clone(),
        by: PersonAt::ThisComputer,
    });
    said.push(run_and_row(
        &mut screen,
        &waits.id,
        &waiting,
        "You stopped it.",
    ));
    let asking = screen.started(&asks, "press-asks-again");
    let question = screen.question(&asking);
    screen.answer(&question, Answer::No);
    said.push(run_and_row(&mut screen, &asks.id, &asking, "You said no"));

    // One whose history is not whole any more when Sovra is opened again.
    let asking = screen.started(&asks, "press-asks-once-more");
    screen.question(&asking);
    screen.close();
    computer.disk.lose_entry(&asking, 1);
    let mut screen = computer.start();
    screen.until("every row to be there", |screen| {
        (!screen.runs.latest.is_empty()).then_some(())
    });
    said.push(run_and_row(
        &mut screen,
        &asks.id,
        &asking,
        "Part of this run's history is missing",
    ));

    let (runs, rows): (Vec<String>, Vec<String>) = said.into_iter().unzip();
    assert_eq!(rows, runs);
    screen.close();
}

/// A run that writes entry after entry is told a few times and not once for
/// each, and a row that says the same thing is not told at all.
#[test]
fn the_rows_do_not_flood_a_screen() {
    let computer = Computer::new();
    let mut screen = computer.start();
    // As many as one run may use of one action.
    let steps = (0..9)
        .map(|index| say(&format!("say-{index}"), "Hello"))
        .collect();
    let made = screen.build("Talks a lot", steps);
    let on = screen.put_to_use(&made);
    let before = latest_told(&screen);
    let run = screen.started(&on, "press-1");
    screen.ended(&run);
    let id = on.id.clone();
    screen.until("the row to say it ended", move |screen| {
        let row = screen.runs.latest.get(&id)?;
        (row.last.run == run && row.last.ended_at.is_some()).then_some(())
    });
    let told = latest_told(&screen) - before;
    let entries = usize::try_from(screen.runs.watched.as_ref().unwrap().entries).unwrap();
    assert_eq!(entries, 20, "a start, two for each step, and an end");
    assert!(told <= entries / 3, "{told} times for {entries} entries");
    screen.close();
}

#[test]
fn workflows_run_again_only_for_whoever_saw_the_stop_that_is_in_force() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let stop = |device: Option<&str>| WorkflowCommand::StopEverything {
        by: device.map_or(PersonAt::ThisComputer, |device| PersonAt::Phone {
            device: device.into(),
        }),
    };
    screen.send(stop(None));
    let first = screen.until("everything to be stopped", |screen| {
        screen.runs.standing.everything_stopped.clone()
    });
    assert_eq!(
        first.words(),
        "Every workflow is stopped. You stopped them."
    );
    screen.send(stop(Some("Sam's phone")));
    let second = {
        let first = first.stop.clone();
        screen.until("the newer stop to be shown", move |screen| {
            let stopped = screen.runs.standing.everything_stopped.clone()?;
            (stopped.stop != first).then_some(stopped)
        })
    };
    assert_eq!(
        second.words(),
        "Every workflow is stopped. You stopped them, from \"Sam's phone\"."
    );

    screen.read = screen.told.len();
    screen.send(WorkflowCommand::ResumeEverything {
        stop: first.stop,
        by: PersonAt::ThisComputer,
        unreadable_too: false,
    });
    let refusal = screen.refusal();
    assert_eq!(refusal.kind, WhyNot::Changed);
    assert_eq!(
        refusal.reason,
        "Everything was stopped again since you last looked, so workflows stay stopped. Look at \
         that stop, then let them run again."
    );
    screen.let_run_again();
    screen.next(|event| matches!(event, WorkflowEvent::Resumed).then_some(()));
    screen.close();
}

#[test]
fn a_refusal_says_what_kind_it_is() {
    let computer = Computer::new();
    let mut screen = computer.start();
    let on = screen.asking_workflow("Morning note");
    let press = |seen: DefinitionHash, press: &str| WorkflowCommand::RunNow {
        workflow: on.id.clone(),
        seen,
        press: press.into(),
        by: PersonAt::ThisComputer,
        scheduled_too: false,
        agreed: false,
        chat: None,
    };
    // Another version than the one in use.
    let other = screen.build("Another", vec![say("only", "Hello")]);
    screen.send(press(other.hash, "press-1"));
    assert_eq!(screen.refusal().kind, WhyNot::Changed);
    // One with something in it the person has not said yes to.
    let wider = screen.build("Moves", vec![moves("move", "/home/sam/Paid")]);
    screen.press(&wider, "press-2");
    assert_eq!(screen.refusal().kind, WhyNot::Confirm);
    // One that is not there.
    screen.send(WorkflowCommand::RunNow {
        workflow: WorkflowId::from("art-9-9"),
        seen: other.hash,
        press: "press-3".into(),
        by: PersonAt::ThisComputer,
        scheduled_too: false,
        agreed: false,
        chat: None,
    });
    assert_eq!(screen.refusal().kind, WhyNot::Gone);
    screen.send(WorkflowCommand::TryNow {
        workflow: WorkflowId::from("art-9-9"),
        seen: other.hash,
        press: "try-1".into(),
        by: PersonAt::ThisComputer,
    });
    let gone = screen.refusal();
    assert_eq!(gone.kind, WhyNot::Gone);
    assert_eq!(gone.reason, "That workflow is no longer here.");

    let run = screen.started(&on, "press-4");
    let question = screen.question(&run);
    // An answer of another kind than was asked for, and one to a question
    // that is not the one that was shown.
    screen.answer(
        &question,
        Answer::Choice {
            option: "Blue".into(),
        },
    );
    assert_eq!(screen.refusal().kind, WhyNot::NotFitting);
    let stale = QuestionRow {
        content: ContentHash::of(b"something else"),
        ..question.clone()
    };
    screen.answer(&stale, Answer::Yes);
    assert_eq!(screen.refusal().kind, WhyNot::Changed);
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    screen.answer(&question, Answer::Yes);
    assert_eq!(screen.refusal().kind, WhyNot::Gone);
    screen.close();
}
