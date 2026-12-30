//! A workflow built, turned on, run by hand and answered, on the real database.
//!
//! This is where the runtime and the database crate meet: the desk and the
//! driver are the real ones, driven through `Client`, and one opened store on
//! disk serves memory, the desk's records and the runs' journals, the way the
//! app wires it. In most tests the runner is a script, which keeps a record of
//! what it was asked to do and does each thing once for each key. The others
//! use the runner the app uses, on real folders: a folder is made, a note is
//! saved and a line is written, Sovra's own folder is closed to a workflow, and
//! a yes covers the file that was there when it was asked.
//!
//! "Sovra stopped dead" is the store and the runner going away at an exact
//! entry of a run's journal: from then on nothing reaches the disk and nothing
//! is done, as when the process is killed. The runtime is then shut down and a
//! new one started on the same folder.

#![allow(clippy::unwrap_used, reason = "integration fixtures fail loudly")]

mod locked;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use sovra_core::artifacts::{Artifact, ArtifactCommand, ArtifactEvent};
use sovra_core::projects::{ProjectCommand, ProjectEvent};
use sovra_core::workflow_chat::workflow_chat_id;
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, PersonAt, Proposer, WorkflowView};
use sovra_core::workflow_files::WorkflowFiles;
use sovra_core::workflow_runs::{
    MAX_RUNS_SHOWN, QuestionKind, QuestionRow, RunRow, RunWatch, RunsState, StartAnswer, WhyNot,
    WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{
    ActionCall, ActionName, ActionOutcome, ActionRunner, Answer, AskKind, AskStep, Choice, DoStep,
    DueTimer, Edit, EndedRun, Forget, Forgotten, Input, JournalEntry, OnExpiry, OpenWait,
    RepeatKey, RunCursor, RunId, RunIndex, RunListing, SequenceRef, Slot, StartClaim, Step, StepId,
    StepState, StoredJournal, Template, TriggerEventId, Value, WaitFor, WaitStep, Who,
    WorkflowError, WorkflowId, WorkflowStore, builtin_actions,
};
use sovra_core::{
    AgentConfig, ChatMessage, ChatThread, Command, Event, MemoryStore, Timestamp, WorkspaceState,
};
use sovra_files::LocalWorkflowFiles;
use sovra_runtime::workflows::DriverSettings;
use sovra_runtime::{
    Client, RuntimeServices, WorkflowActions, WorkflowServices, workflow_store_handoff,
};
use sovra_store_surreal::{StoreConfig, SurrealStore};

/// The database opens on a disk the rest of the suite is using too.
const EVENT_WAIT: Duration = Duration::from_secs(90);

// ---------------------------------------------------------------------------
// Stopping dead
// ---------------------------------------------------------------------------

/// One life of Sovra. Once it has ended, its store writes and reads nothing
/// more and its runner does nothing more.
#[derive(Default)]
struct Life {
    /// Ends straight after this many entries have reached the disk.
    ends_after: Option<u64>,
    written: AtomicU64,
    over: AtomicBool,
    /// When the newest run of every workflow was last asked for.
    asked_for_the_newest: Mutex<Option<Instant>>,
}

impl Life {
    fn long() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn until_entry(entry: u64) -> Arc<Self> {
        Arc::new(Self {
            ends_after: Some(entry),
            ..Self::default()
        })
    }

    fn is_over(&self) -> bool {
        self.over.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<(), WorkflowError> {
        if self.is_over() {
            return Err(WorkflowError::Unavailable(
                "this Sovra has stopped".to_owned(),
            ));
        }
        Ok(())
    }

    /// An entry has reached the disk.
    fn wrote(&self) {
        let written = self.written.fetch_add(1, Ordering::SeqCst) + 1;
        if self.ends_after == Some(written) {
            self.over.store(true, Ordering::SeqCst);
        }
    }
}

/// The real store, for as long as this life lasts.
struct WhileAlive {
    store: SurrealStore,
    life: Arc<Life>,
}

#[async_trait]
impl WorkflowStore for WhileAlive {
    async fn next_owner(&self) -> Result<u64, WorkflowError> {
        self.life.check()?;
        self.store.next_owner().await
    }

    async fn start_run(
        &self,
        workflow: &WorkflowId,
        trigger: &TriggerEventId,
        run: &RunId,
        first: JournalEntry,
        index: RunIndex,
    ) -> Result<StartClaim, WorkflowError> {
        self.life.check()?;
        let claim = self
            .store
            .start_run(workflow, trigger, run, first, index)
            .await?;
        if matches!(claim, StartClaim::Started) {
            self.life.wrote();
        }
        Ok(claim)
    }

    async fn append(
        &self,
        run: &RunId,
        entry: JournalEntry,
        index: RunIndex,
    ) -> Result<(), WorkflowError> {
        self.life.check()?;
        self.store.append(run, entry, index).await?;
        self.life.wrote();
        Ok(())
    }

    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
        self.life.check()?;
        self.store.load(run).await
    }

    async fn latest_runs(
        &self,
        workflows: &[WorkflowId],
    ) -> Result<Vec<(WorkflowId, RunListing)>, WorkflowError> {
        self.life.check()?;
        *self
            .life
            .asked_for_the_newest
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        self.store.latest_runs(workflows).await
    }

    async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, WorkflowError> {
        self.life.check()?;
        self.store.runs_in_progress().await
    }

    async fn runs_started_since(
        &self,
        workflow: &WorkflowId,
        since: Timestamp,
    ) -> Result<u32, WorkflowError> {
        self.life.check()?;
        self.store.runs_started_since(workflow, since).await
    }

    async fn list_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
        before: Option<&RunCursor>,
    ) -> Result<Vec<RunListing>, WorkflowError> {
        self.life.check()?;
        self.store.list_runs(workflow, limit, before).await
    }

    async fn count_runs(&self, workflow: &WorkflowId) -> Result<u64, WorkflowError> {
        self.life.check()?;
        self.store.count_runs(workflow).await
    }

    async fn workflows_with_runs(&self) -> Result<Vec<(WorkflowId, u64)>, WorkflowError> {
        self.life.check()?;
        self.store.workflows_with_runs().await
    }

    async fn ended_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
    ) -> Result<Vec<EndedRun>, WorkflowError> {
        self.life.check()?;
        self.store.ended_runs(workflow, limit).await
    }

    async fn forget_run(&self, run: &RunId, which: Forget) -> Result<Forgotten, WorkflowError> {
        self.life.check()?;
        self.store.forget_run(run, which).await
    }

    async fn open_waits(&self) -> Result<Vec<OpenWait>, WorkflowError> {
        self.life.check()?;
        self.store.open_waits().await
    }

    async fn due_timers(&self, now: Timestamp) -> Result<Vec<DueTimer>, WorkflowError> {
        self.life.check()?;
        self.store.due_timers(now).await
    }
}

/// Everything outside Sovra: it outlives every life.
#[derive(Default)]
struct World {
    /// What was actually done, once for each key, with what it gave back.
    done: Mutex<BTreeMap<RepeatKey, (String, Value)>>,
    /// Every call that reached the world, in order.
    calls: Mutex<Vec<(String, RepeatKey)>>,
}

impl World {
    /// How many times `action` was actually done.
    fn done(&self, action: &str) -> usize {
        self.done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|(done, _)| done == action)
            .count()
    }

    /// How many calls of `action` reached the world.
    fn calls(&self, action: &str) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(called, _)| called == action)
            .count()
    }
}

/// A runner that does each thing once for each key and remembers the keys,
/// so it can say whether a call already happened.
struct Runner {
    world: Arc<World>,
    life: Arc<Life>,
}

#[async_trait]
impl ActionRunner for Runner {
    fn actions(&self) -> Vec<ActionName> {
        builtin_actions().names().cloned().collect()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        // A Sovra that has stopped does nothing, and nobody hears from it.
        if self.life.is_over() {
            return ActionOutcome::CannotTell {
                reason: "This Sovra has stopped.".to_owned(),
            };
        }
        self.world
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((call.action.to_string(), call.key));
        let result = match call.action.as_str() {
            "note.save" => Value::record([("note", Value::text("note-1"))]),
            _ => Value::record([]),
        };
        let result = self
            .world
            .done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(call.key)
            .or_insert((call.action.to_string(), result))
            .1
            .clone();
        ActionOutcome::Happened { result }
    }

    async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        if self.life.is_over() {
            return ActionOutcome::CannotTell {
                reason: "This Sovra has stopped.".to_owned(),
            };
        }
        match self
            .world
            .done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&call.key)
        {
            Some((_, result)) => ActionOutcome::Happened {
                result: result.clone(),
            },
            None => ActionOutcome::DidNotHappen {
                reason: "This place never saw that key.".to_owned(),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// A computer and the Sovra running on it
// ---------------------------------------------------------------------------

/// A data folder and the world. Both outlive every start of Sovra.
struct Computer {
    root: PathBuf,
    world: Arc<World>,
}

impl Computer {
    fn new(name: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        // Under the scratch folder the suite is given, which is outside every
        // repository: nothing here may find a checkout around it.
        let root = std::env::temp_dir().join(format!(
            "sovra-workflow-runs-{name}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        // A folder is named to a workflow by its real location.
        let root = std::fs::canonicalize(&root).unwrap();
        Self {
            root,
            world: Arc::new(World::default()),
        }
    }

    /// Where this computer's Sovra keeps everything of its own.
    fn sovras_folder(&self) -> PathBuf {
        self.root.join("sovra")
    }

    /// A folder of the person's, outside Sovra's own.
    fn documents(&self) -> PathBuf {
        let documents = self.root.join("documents");
        std::fs::create_dir_all(&documents).unwrap();
        documents
    }

    /// Starts Sovra with what the app itself hands the runtime: the database
    /// under Sovra's folder, and the built-in actions carried out for real,
    /// with the file actions on this computer's disk and Sovra's folder
    /// closed to them.
    fn start_as_the_app_does(&self) -> Sovra {
        let data = self.sovras_folder();
        std::fs::create_dir_all(&data).unwrap();
        let config = StoreConfig::on_disk(data.join("memory"));
        let (give_runs_store, take_runs_store) = workflow_store_handoff();
        let now = Timestamp(
            i64::try_from(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap(),
        );
        let files: Arc<dyn WorkflowFiles> = Arc::new(LocalWorkflowFiles::new(
            data.join("workflow-records"),
            vec![data.clone()],
            None,
            now,
        ));
        let client = sovra_runtime::start_with_services(
            "workflow-runs-test",
            AgentConfig::default(),
            RuntimeServices {
                memory: Some(Box::new(move || {
                    Box::pin(async move {
                        let store = SurrealStore::open(config)
                            .await
                            .unwrap_or_else(|error| panic!("the database opens: {error}"));
                        give_runs_store.give(Arc::new(store.clone()));
                        Ok(Arc::new(store) as Arc<dyn MemoryStore>)
                    })
                })),
                workflows: Some(WorkflowServices::new(
                    take_runs_store,
                    WorkflowActions::BuiltIn { files },
                )),
                ..RuntimeServices::default()
            },
        )
        .unwrap();
        Sovra::watching(client)
    }

    fn start(&self) -> Sovra {
        self.start_for(&Life::long())
    }

    /// Starts Sovra the way the app does: the database is opened once, inside
    /// the memory factory, and that one opening is handed out both as the
    /// memory store and as the store for runs.
    fn start_for(&self, life: &Arc<Life>) -> Sovra {
        let config = StoreConfig::on_disk(self.root.join("memory"));
        let (give_runs_store, take_runs_store) = workflow_store_handoff();
        let store_life = Arc::clone(life);
        let client = sovra_runtime::start_with_services(
            "workflow-runs-test",
            AgentConfig::default(),
            RuntimeServices {
                memory: Some(Box::new(move || {
                    Box::pin(async move {
                        let store = SurrealStore::open(config)
                            .await
                            .unwrap_or_else(|error| panic!("the database opens: {error}"));
                        give_runs_store.give(Arc::new(WhileAlive {
                            store: store.clone(),
                            life: store_life,
                        }));
                        Ok(Arc::new(store) as Arc<dyn MemoryStore>)
                    })
                })),
                workflows: Some(WorkflowServices {
                    clock: None,
                    store: take_runs_store,
                    actions: WorkflowActions::Runner(Arc::new(Runner {
                        world: Arc::clone(&self.world),
                        life: Arc::clone(life),
                    })),
                    settings: DriverSettings {
                        longest_nap: Duration::from_millis(200),
                        retry_nap: Duration::from_millis(50),
                        settle_wait: Duration::from_millis(500),
                        save_pause: Duration::from_millis(5),
                        ..DriverSettings::default()
                    },
                }),
                ..RuntimeServices::default()
            },
        )
        .unwrap();
        Sovra::watching(client)
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// One running Sovra, and what its screens would show about runs.
struct Sovra {
    client: Client,
    events: async_channel::Receiver<Event>,
    runs: RunsState,
    /// How each press of **Run** was answered, in order.
    starts: Vec<StartAnswer>,
    /// How many stops were carried out.
    stops: usize,
    /// Why each thing that was refused was refused, in order.
    refused: Vec<String>,
    /// Every line written into a chat while this Sovra ran: which chat, and
    /// the words.
    said: Vec<(String, String)>,
    /// What is under Artifacts, as last listed.
    artifacts: Option<Vec<Artifact>>,
    /// When the rows of every workflow came.
    rows_came: Option<Instant>,
}

/// A clock to wait by, shared by every test in this file.
fn clock() -> &'static tokio::runtime::Runtime {
    static CLOCK: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    CLOCK.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    })
}

impl Sovra {
    fn watching(client: Client) -> Self {
        let mut sovra = Self {
            events: client.events(),
            client,
            runs: RunsState::default(),
            starts: Vec::new(),
            stops: 0,
            refused: Vec::new(),
            said: Vec::new(),
            artifacts: None,
            rows_came: None,
        };
        sovra.until("Sovra to be ready", |event, _| {
            matches!(event, Event::Ready { .. }).then_some(())
        });
        sovra
    }

    /// The next event, folded into what the screens show. `None` when none
    /// comes within `wait`.
    fn take(&mut self, wait: Duration) -> Option<Event> {
        let event = clock()
            .block_on(async { tokio::time::timeout(wait, self.events.recv()).await })
            .ok()?
            .expect("the runtime is running");
        match &event {
            Event::WorkflowLine(written) => {
                self.said
                    .push((written.chat.clone(), written.line.text.clone()));
            }
            Event::Artifacts(ArtifactEvent::Loaded(artifacts)) => {
                self.artifacts = Some(artifacts.clone());
            }
            _ => {}
        }
        if let Event::Workflow(event) = &event {
            self.runs.apply(event);
            match event {
                WorkflowEvent::StartAnswered { answer, .. } => self.starts.push(answer.clone()),
                WorkflowEvent::Stopped { .. } => self.stops += 1,
                WorkflowEvent::Latest { all: true, .. } => self.rows_came = Some(Instant::now()),
                WorkflowEvent::Refused(refusal) => self.refused.push(refusal.reason.clone()),
                _ => {}
            }
        }
        Some(event)
    }

    fn until<T>(&mut self, what: &str, mut look: impl FnMut(&Event, &Self) -> Option<T>) -> T {
        loop {
            let event = self
                .take(EVENT_WAIT)
                .unwrap_or_else(|| panic!("gave up waiting for {what}"));
            if let Some(found) = look(&event, self) {
                return found;
            }
        }
    }

    fn desk(&mut self, command: DeskCommand) -> DeskEvent {
        self.client.send(Command::WorkflowDesk(command)).unwrap();
        self.until("the desk to answer", |event, _| match event {
            Event::WorkflowDesk(event) => Some(event.clone()),
            _ => None,
        })
    }

    fn send(&self, command: WorkflowCommand) {
        self.client.send(Command::Workflow(command)).unwrap();
    }

    /// Makes a workflow as a person would, a draft and then its steps as
    /// checked edits, tries it, and puts it to use.
    fn build_of(&mut self, title: &str, steps: Vec<Step>) -> Box<WorkflowView> {
        let view = self.make(title, steps);
        let view = self.try_it(&view);
        assert_eq!(view.turn_on_words(), Vec::<String>::new());
        assert!(view.tried.as_ref().is_some_and(|tried| tried.worked));
        let used = self.desk(DeskCommand::PutToUse {
            id: view.id.clone(),
            seen: view.hash,
            agreed: true,
            chat: None,
            by: PersonAt::ThisComputer,
        });
        let DeskEvent::PutToUse { view } = used else {
            panic!("the workflow is put to use: {used:?}");
        };
        view
    }

    /// Makes a workflow as a person would, a draft and then its steps as
    /// checked edits. Nobody has run it or tried it.
    fn make(&mut self, title: &str, steps: Vec<Step>) -> Box<WorkflowView> {
        self.make_in(None, title, steps)
    }

    /// The same, built in this chat.
    fn make_in(&mut self, chat: Option<&str>, title: &str, steps: Vec<Step>) -> Box<WorkflowView> {
        let DeskEvent::Created { view, .. } = self.desk(DeskCommand::CreateDraft {
            request_id: 1,
            title: title.into(),
            description: String::new(),
            by: Proposer::Person,
            chat: chat.map(str::to_owned),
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
        let changed = self.desk(DeskCommand::ApplyEdits {
            id: view.id.clone(),
            edits,
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        });
        let DeskEvent::Changed { view, .. } = changed else {
            panic!("the steps are added: {changed:?}");
        };
        // It is finished, and nothing has to be done before it is run.
        assert_eq!(view.turn_on_words(), [""; 0]);
        view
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

    /// Presses **Test run**, says yes to whatever it asks, and gives back
    /// the workflow as the desk shows it once the try has ended and been
    /// noted. A Sovra that has just started says so, and the same press is
    /// made again.
    fn try_it(&mut self, view: &WorkflowView) -> Box<WorkflowView> {
        self.lets_test(view);
        let press = format!("try-{}", view.hash);
        let pressed = |sovra: &Self| {
            sovra.send(WorkflowCommand::TryNow {
                workflow: view.id.clone(),
                seen: view.hash,
                press: press.clone(),
                by: PersonAt::ThisComputer,
            });
        };
        pressed(self);
        let mut refusals = self.refused.len();
        let mut answered: Vec<String> = Vec::new();
        loop {
            let event = self
                .take(EVENT_WAIT)
                .unwrap_or_else(|| panic!("gave up waiting for the try to end"));
            if let Event::WorkflowDesk(DeskEvent::Tried { view: tried }) = event
                && tried.id == view.id
            {
                return tried;
            }
            if self.refused.len() > refusals {
                refusals = self.refused.len();
                assert_eq!(
                    self.refused.last().map(String::as_str),
                    Some(sovra_core::workflow_runs::STARTING_UP)
                );
                pressed(self);
            }
            for question in self.runs.questions.clone() {
                if question.trial
                    && question.workflow == view.id
                    && !answered.contains(&question.key())
                {
                    answered.push(question.key());
                    self.go_on(&question);
                }
            }
        }
    }

    /// What is under Artifacts now.
    fn library(&mut self) -> Vec<Artifact> {
        self.artifacts = None;
        self.client
            .send(Command::Artifacts(ArtifactCommand::Load))
            .unwrap();
        self.until("Artifacts to be listed", |_, sovra| sovra.artifacts.clone())
    }

    /// Makes the workflow most tests here run. It says "Starting", asks,
    /// saves a note, and says "Done".
    fn build(&mut self) -> Box<WorkflowView> {
        let steps = vec![
            act("first", "chat.say", &[("text", "Starting")]),
            Step::AskMeFirst(AskStep {
                id: StepId::from("ask"),
                question: Template::plain("Save the note?"),
                answer: AskKind::Approval,
                who: vec![Who::Me],
                expires_after_ms: 10 * 60_000,
                on_expiry: OnExpiry::Refuse,
            }),
            act(
                "save",
                "note.save",
                &[("title", "Morning"), ("text", "Good morning")],
            ),
            act("last", "chat.say", &[("text", "Done")]),
        ];
        self.build_of("Morning note", steps)
    }

    fn press(&self, view: &WorkflowView, press: &str, chat: Option<&str>) {
        self.send(WorkflowCommand::RunNow {
            workflow: view.id.clone(),
            seen: view.hash,
            press: press.into(),
            by: PersonAt::ThisComputer,
            scheduled_too: false,
            agreed: false,
            chat: chat.map(str::to_owned),
        });
    }

    /// Presses **Run** and says how the press was answered. A Sovra that has
    /// just started may still be reading back what the last one left: it
    /// says so, and the same press is made again.
    fn pressed(&mut self, view: &WorkflowView, press: &str) -> StartAnswer {
        self.pressed_in(None, view, press, |_| {})
    }

    /// The same in this chat, with everything that is told meanwhile.
    fn pressed_in(
        &mut self,
        chat: Option<&str>,
        view: &WorkflowView,
        press: &str,
        mut told: impl FnMut(&Event),
    ) -> StartAnswer {
        loop {
            let (starts, refused) = (self.starts.len(), self.refused.len());
            self.press(view, press, chat);
            let answer = self.until("the press to be answered", |event, sovra| {
                told(event);
                sovra
                    .starts
                    .get(starts)
                    .cloned()
                    .map(Ok)
                    .or_else(|| sovra.refused.get(refused).cloned().map(Err))
            });
            match answer {
                Ok(answer) => return answer,
                Err(reason) => {
                    assert_eq!(reason, sovra_core::workflow_runs::STARTING_UP);
                    if let Some(event) = self.take(Duration::from_millis(100)) {
                        told(&event);
                    }
                }
            }
        }
    }

    /// Presses **Test run** and gives back the trial run that started.
    fn trying(&mut self, view: &WorkflowView, press: &str) -> RunId {
        self.lets_test(view);
        self.send(WorkflowCommand::TryNow {
            workflow: view.id.clone(),
            seen: view.hash,
            press: press.into(),
            by: PersonAt::ThisComputer,
        });
        let press = press.to_owned();
        self.until("the try to start", move |event, _| match event {
            Event::Workflow(WorkflowEvent::TryAnswered {
                press: answered,
                answer,
                ..
            }) if *answered == press => Some(answer.run().clone()),
            _ => None,
        })
    }

    /// Answers `question` with a yes that was given to `other`, and says why
    /// it was refused.
    fn yes_meant_for(&mut self, question: &QuestionRow, other: &QuestionRow) -> String {
        let refused = self.refused.len();
        self.send(WorkflowCommand::Answer {
            run: question.run.clone(),
            wait: question.wait.clone(),
            answer: Answer::Yes,
            content: other.content,
            by: PersonAt::ThisComputer,
        });
        self.until("the answer to be refused", |_, sovra| {
            sovra.refused.get(refused).cloned()
        })
    }

    /// Every run of a workflow, asked for page by page, once none is going.
    fn every_run(&mut self, view: &WorkflowView, all: usize) -> Vec<RunRow> {
        self.runs.close_runs();
        self.send(WorkflowCommand::ListRuns {
            workflow: view.id.clone(),
        });
        loop {
            let id = view.id.clone();
            let listed = self.until("the runs to be listed", move |_, sovra| {
                sovra
                    .runs
                    .listed
                    .as_ref()
                    .filter(|listed| {
                        listed.workflow == id && listed.runs.iter().all(|row| !row.in_progress)
                    })
                    .map(|listed| (**listed).clone())
            });
            let shown = u64::try_from(listed.runs.len()).unwrap();
            assert_eq!(shown + listed.older, u64::try_from(all).unwrap());
            let Some(after) = listed.cursor() else {
                return listed.runs;
            };
            self.send(WorkflowCommand::MoreRuns {
                workflow: view.id.clone(),
                after,
            });
            let had = listed.runs.len();
            self.until("the next page", move |_, sovra| {
                sovra
                    .runs
                    .listed
                    .as_ref()
                    .is_some_and(|listed| listed.runs.len() > had)
                    .then_some(())
            });
            // Read again whole, in case the page came with the last event.
            self.send(WorkflowCommand::ListRuns {
                workflow: view.id.clone(),
            });
        }
    }

    fn question(&self, run: &RunId) -> Option<QuestionRow> {
        self.runs
            .questions
            .iter()
            .find(|question| question.run == *run)
            .cloned()
    }

    /// Answers `question` the way that lets the run go on: yes to a
    /// yes-or-no, "try again" to a step that went wrong.
    fn go_on(&self, question: &QuestionRow) {
        let answer = match &question.kind {
            QuestionKind::Decision { .. } => Answer::Decision {
                choice: Choice::TryAgain,
            },
            QuestionKind::YesOrNo | QuestionKind::Choice { .. } | QuestionKind::Form { .. } => {
                Answer::Yes
            }
        };
        self.send(WorkflowCommand::Answer {
            run: question.run.clone(),
            wait: question.wait.clone(),
            answer,
            content: question.content,
            by: PersonAt::ThisComputer,
        });
    }

    /// Watches `run` to its end, answering whatever it asks on the way.
    fn see_through(&mut self, run: &RunId) -> RunWatch {
        self.send(WorkflowCommand::OpenRun { run: run.clone() });
        let mut answered: Vec<String> = Vec::new();
        loop {
            if let Some(watched) = &self.runs.watched
                && watched.run == *run
                && !watched.in_progress
            {
                return (**watched).clone();
            }
            if let Some(question) = self.question(run)
                && !answered.contains(&question.key())
            {
                answered.push(question.key());
                self.go_on(&question);
            }
            self.take(EVENT_WAIT)
                .unwrap_or_else(|| panic!("gave up waiting for the run to end"));
        }
    }

    /// Shuts Sovra down and waits until the runtime has let go of everything,
    /// the database folder included.
    fn close(self) {
        self.client.shutdown_blocking().unwrap();
        let Self { client, events, .. } = self;
        drop(client);
        clock().block_on(async {
            tokio::time::timeout(EVENT_WAIT, async { while events.recv().await.is_ok() {} })
                .await
                .expect("the runtime lets go of its events once it has stopped");
        });
    }
}

fn act(name: &str, action: &str, inputs: &[(&str, &str)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(input, text)| ((*input).to_owned(), Input::Value(Value::text(*text))))
            .collect(),
    })
}

fn all_done(watched: &RunWatch) {
    let states: Vec<StepState> = watched.steps.iter().map(|step| step.state).collect();
    assert_eq!(states, [StepState::Done; 4], "{}", watched.status);
}

// ---------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------

#[test]
fn a_workflow_is_built_turned_on_run_answered_and_finishes_on_the_real_database() {
    let computer = Computer::new("whole");
    let mut sovra = computer.start();
    let on = sovra.build();

    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    // The same press delivered again starts nothing new.
    assert_eq!(
        sovra.pressed(&on, "press-1"),
        StartAnswer::AlreadyStarted { run: run.clone() }
    );

    let question = sovra.until("the run to ask", |_, sovra| sovra.question(&run));
    assert_eq!(question.title, "Morning note");
    assert_eq!(question.words, "Save the note?");
    let covers = question.covers.expect("a yes covers the save");
    assert!(covers.words.contains("save a note"), "{}", covers.words);
    assert_eq!(
        computer.world.done("note.save"),
        0,
        "nothing is saved before the yes"
    );

    let watched = sovra.see_through(&run);
    all_done(&watched);
    assert_eq!(watched.title, "Morning note");
    assert_eq!(watched.definition, Some(on.hash));
    assert_eq!(watched.entries, 10);
    assert_eq!(computer.world.done("chat.say"), 2);
    assert_eq!(computer.world.done("note.save"), 1);
    assert_eq!(computer.world.calls("note.save"), 1);
    sovra.close();

    // Opened again on the same folder: the workflow is still on, the run is
    // still there as it ended, and the press that started it starts nothing.
    let mut sovra = computer.start();
    assert_eq!(
        sovra.pressed(&on, "press-1"),
        StartAnswer::AlreadyStarted { run: run.clone() }
    );
    let watched = sovra.see_through(&run);
    all_done(&watched);
    assert_eq!(
        watched.entries, 10,
        "nothing was added to a run that had ended"
    );
    assert_eq!(computer.world.calls("note.save"), 1);
    // A new press is a new run.
    let StartAnswer::Started { run: second } = sovra.pressed(&on, "press-2") else {
        panic!("a new press starts a new run");
    };
    assert_ne!(second, run);
    all_done(&sovra.see_through(&second));
    assert_eq!(computer.world.done("note.save"), 2);
    sovra.close();
}

#[test]
fn a_run_finishes_after_sovra_stops_dead_at_any_entry_and_nothing_is_saved_twice() {
    // The run's history: started, two for the first line, asked, answered,
    // two for the save, two for the last line, ended.
    for entry in 1..=10 {
        let computer = Computer::new(&format!("dead-at-{entry}"));
        // The workflow is built, tried and turned on by a Sovra that lasts.
        // The try wrote a run of its own, and the entries counted here are
        // those of the real run alone.
        let mut sovra = computer.start();
        let on = sovra.build();
        sovra.close();
        let done_by_the_try = computer.world.calls("chat.say") + computer.world.calls("note.save");
        assert_eq!(done_by_the_try, 0, "a try carries out nothing that changes");

        let life = Life::until_entry(entry);
        let mut sovra = computer.start_for(&life);
        sovra.press(&on, "press-1", None);
        // This Sovra lives until the entry is on the disk. Whatever it asks
        // before then is answered.
        let mut answered = false;
        let mut refusals = 0;
        let give_up = Instant::now() + EVENT_WAIT;
        while !life.is_over() {
            assert!(
                Instant::now() < give_up,
                "entry {entry}: the run never wrote that many entries"
            );
            sovra.take(Duration::from_millis(50));
            // A press that came before Sovra could run workflows was told to
            // try again, and is made again. It is the same press.
            if sovra.refused.len() > refusals {
                refusals = sovra.refused.len();
                sovra.press(&on, "press-1", None);
            }
            let run = sovra.starts.first().and_then(StartAnswer::run).cloned();
            if let Some(question) = run.and_then(|run| sovra.question(&run))
                && !answered
            {
                answered = true;
                sovra.go_on(&question);
            }
        }
        sovra.close();
        let saved_before = computer.world.done("note.save");

        // A new Sovra on the same folder. The press that started the run is
        // delivered again, and is told which run it started.
        let mut sovra = computer.start();
        let run = match sovra.pressed(&on, "press-1") {
            StartAnswer::AlreadyStarted { run } => run,
            other => panic!("entry {entry}: the same press started something new: {other:?}"),
        };
        let watched = sovra.see_through(&run);
        all_done(&watched);
        assert!(
            (10..=16).contains(&watched.entries),
            "entry {entry}: the run ended with {} entries",
            watched.entries
        );
        // What is not safe to repeat was done once, whenever Sovra stopped.
        assert_eq!(
            computer.world.done("note.save"),
            1,
            "entry {entry}: the note was saved {saved_before} time(s) before the stop"
        );
        assert_eq!(
            computer.world.calls("note.save"),
            1,
            "entry {entry}: the save reached the world more than once"
        );
        // Both lines were said, each under its own key however often it was
        // called.
        assert_eq!(computer.world.done("chat.say"), 2, "entry {entry}");
        sovra.close();
    }
}

#[test]
fn stopping_everything_holds_after_sovra_is_closed_and_opened_again() {
    let computer = Computer::new("stop-everything");
    let mut sovra = computer.start();
    let on = sovra.build();
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    sovra.until("the run to ask", |_, sovra| sovra.question(&run));

    sovra.send(WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    });
    sovra.until("everything to be stopped", |_, sovra| {
        (sovra.stops == 1
            && sovra.runs.standing.everything_stopped.is_some()
            && sovra.runs.standing.in_progress == 0)
            .then_some(())
    });
    sovra.close();

    let mut sovra = computer.start();
    sovra.until("the stop to be there after a restart", |_, sovra| {
        sovra.runs.standing.everything_stopped.as_ref().map(|_| ())
    });
    assert_eq!(
        sovra.pressed(&on, "press-2"),
        StartAnswer::NotRun {
            kind: WhyNot::Stopped,
            why: "Every workflow is stopped until you let them run again.".into()
        }
    );
    // The run that was stopped stays stopped, with nothing done after the
    // question.
    sovra.send(WorkflowCommand::OpenRun { run: run.clone() });
    let watched = sovra.until("the stopped run to be shown", |_, sovra| {
        sovra
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run)
            .map(|watched| (**watched).clone())
    });
    assert!(!watched.in_progress);
    assert_eq!(computer.world.done("note.save"), 0);

    // The name of the stop is the one kept on the disk.
    let stop = sovra.runs.standing.everything_stopped.clone().unwrap();
    assert_eq!(stop.words(), "Every workflow is stopped. You stopped them.");
    sovra.send(WorkflowCommand::ResumeEverything {
        stop: stop.stop,
        by: PersonAt::ThisComputer,
        unreadable_too: false,
    });
    sovra.until("workflows to be let run again", |_, sovra| {
        sovra
            .runs
            .standing
            .everything_stopped
            .is_none()
            .then_some(())
    });
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-3") else {
        panic!("workflows run again");
    };
    all_done(&sovra.see_through(&run));
    sovra.close();
}

/// Everything in `folder`, and in the folders inside it, by its location
/// under `folder`.
fn everything_in(folder: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut to_look = vec![folder.to_path_buf()];
    while let Some(looking) = to_look.pop() {
        for entry in std::fs::read_dir(&looking).unwrap() {
            let path = entry.unwrap().path();
            found.push(
                path.strip_prefix(folder)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            if path.is_dir() {
                to_look.push(path);
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_apps_own_runner_makes_a_folder_saves_a_note_and_writes_a_line_for_real() {
    let computer = Computer::new("real");
    let documents = computer.documents();
    let mut sovra = computer.start_as_the_app_does();
    let on = sovra.build_of(
        "Tidy the invoices",
        vec![
            act(
                "folder",
                "files.make_folder",
                &[("name", "Paid"), ("folder", documents.to_str().unwrap())],
            ),
            act(
                "note",
                "note.save",
                &[("title", "Invoices"), ("text", "The Paid folder is ready.")],
            ),
            act("line", "chat.say", &[("text", "All tidy.")]),
        ],
    );

    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    let watched = sovra.see_through(&run);
    let states: Vec<StepState> = watched.steps.iter().map(|step| step.state).collect();
    assert_eq!(states, [StepState::Done; 3], "{}", watched.status);

    // The folder is on the disk, where the person pointed.
    assert!(documents.join("Paid").is_dir());
    assert_eq!(everything_in(&documents), ["Paid"]);
    // The note is under Artifacts, once.
    let notes: Vec<Artifact> = sovra
        .library()
        .into_iter()
        .filter(|artifact| artifact.title == "Invoices")
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].content, "The Paid folder is ready.");
    // The line is in this workflow's own chat, and nowhere else.
    let chat = workflow_chat_id(&on.id);
    assert_eq!(sovra.said, [(chat.clone(), "All tidy.".to_owned())]);
    sovra.close();

    // Opened again: the chat was saved with its line, under the workflow's
    // name, and the note is still there once.
    let mut sovra = computer.start_as_the_app_does();
    sovra.client.send(Command::LoadChatHistory).unwrap();
    let thread = sovra.until("the saved chats", |event, _| match event {
        Event::ChatHistoryLoaded { threads } => {
            threads.iter().find(|thread| thread.id == chat).cloned()
        }
        _ => None,
    });
    assert_eq!(thread.title, "Tidy the invoices");
    let lines: Vec<&str> = thread
        .messages
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(lines, ["All tidy."]);
    let notes = sovra
        .library()
        .into_iter()
        .filter(|artifact| artifact.title == "Invoices")
        .count();
    assert_eq!(notes, 1);
    sovra.close();
}

/// What is said in the chat of the test below, from top to bottom. An answer
/// stands under its question, whatever was typed while it was open.
const WHAT_WAS_SAID: [&str; 5] = [
    "Hello",
    "Are you okay?",
    "You said yes.",
    "When do we move?",
    "Good!",
];

/// Every line that says something: a reply that has not begun is empty.
fn said_in(messages: &[ChatMessage]) -> Vec<&str> {
    let lines = messages.iter().map(|line| line.text.as_str());
    lines.filter(|text| !text.is_empty()).collect()
}

/// What the open chat of this window shows, line by line.
fn on_screen(window: &WorkspaceState) -> Vec<&str> {
    let lines = window.messages.iter();
    lines.map(|line| line.text.as_str()).collect()
}

/// Lets the window hear everything until it shows `text` in its open chat.
fn shows(sovra: &mut Sovra, window: &mut WorkspaceState, text: &str) {
    while !on_screen(window).contains(&text) {
        let event = sovra
            .take(EVENT_WAIT)
            .unwrap_or_else(|| panic!("gave up waiting for \"{text}\""));
        // Nothing a workflow says sends the person's next message.
        assert_eq!(window.apply_event(&event), None);
    }
}

/// Somebody is in a chat of their own project, still typing their first words,
/// has a workflow built there that says Hello and presses **Run**. It talks
/// where they are, and neither its lines nor theirs are lost or change places
/// while both are saved.
#[test]
fn a_run_talks_in_the_chat_of_a_project_the_person_is_typing_in() {
    let computer = Computer::new("office-move");
    let mut sovra = computer.start_as_the_app_does();
    let mut window = WorkspaceState::new_at(1, Timestamp(1));
    window.has_active_llm = true;
    let chat = window.session_id.clone();
    sovra
        .client
        .send(Command::Projects(ProjectCommand::Create {
            id: "office".into(),
            name: "Office move".into(),
            chat: Some(chat.clone()),
        }))
        .unwrap();
    sovra.until("the project to be made", |event, _| match event {
        Event::Projects(ProjectEvent::Changed(project)) => {
            assert_eq!(project.chats, std::slice::from_ref(&chat));
            Some(())
        }
        _ => None,
    });
    let okay = Step::AskMeFirst(AskStep {
        id: StepId::from("ask"),
        question: Template::plain("Are you okay?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 10 * 60_000,
        on_expiry: OnExpiry::Refuse,
    });
    let made = sovra.make_in(
        Some(&chat),
        "Say hello",
        vec![
            act("hello", "chat.say", &[("text", "Hello")]),
            okay,
            act("good", "chat.say", &[("text", "Good!")]),
        ],
    );

    // Nothing was sent in this chat yet, so nobody has saved it.
    let started = sovra.pressed_in(Some(&chat), &made, "press-1", |event| {
        assert_eq!(window.apply_event(event), None);
    });
    shows(&mut sovra, &mut window, "Are you okay?");
    assert_eq!(on_screen(&window), ["Hello", "Are you okay?"]);
    assert!(!window.is_generating, "nobody is writing a reply");

    // They send what they typed, and the AI begins to answer. The window saves
    // the chat as it has it, again and again, while the run goes on in it.
    assert!(window.submit_prompt("When do we move?").is_some());
    let copy = |window: &WorkspaceState| {
        let mut threads = window.threads.iter();
        let thread = threads.find(|thread| thread.id == chat);
        Box::new(thread.expect("the open chat is among them").clone())
    };
    let save = |sovra: &Sovra, thread: &ChatThread| {
        let thread = Box::new(thread.clone());
        let saves = Command::SaveChatThread { thread };
        sovra.client.send(saves).unwrap();
    };
    let old = copy(&window);
    save(&sovra, &old);
    let run = started.run().cloned().expect("it started");
    let question = sovra.until("the question", |_, sovra| sovra.question(&run));
    assert_eq!(question.chat.as_deref(), Some(chat.as_str()));
    sovra.go_on(&question);
    for _ in 0..20 {
        save(&sovra, &old);
        clock().block_on(async { tokio::time::sleep(Duration::from_millis(2)).await });
    }
    shows(&mut sovra, &mut window, "Good!");
    shows(&mut sovra, &mut window, "You said yes.");
    save(&sovra, &old);
    assert!(window.is_generating, "the reply goes on");
    let watched = sovra.see_through(&run);
    let states: Vec<StepState> = watched.steps.iter().map(|step| step.state).collect();
    assert_eq!(states, [StepState::Done; 3], "{}", watched.status);
    let shown = said_in(&window.messages);
    assert_eq!(shown, WHAT_WAS_SAID);
    sovra.close();

    // Opened again, everything is there once and in order, and nowhere else.
    let mut sovra = computer.start_as_the_app_does();
    sovra.client.send(Command::LoadChatHistory).unwrap();
    let threads = sovra.until("the saved chats", |event, _| match event {
        Event::ChatHistoryLoaded { threads } => Some(threads.clone()),
        _ => None,
    });
    assert_eq!(threads.len(), 1, "it has no chat of its own");
    assert_eq!(threads[0].id, chat);
    assert_eq!(said_in(&threads[0].messages), WHAT_WAS_SAID);

    // Run from somewhere that is no chat, it talks where it was built.
    sovra.pressed(&made, "press-2");
    let question = sovra.until("the question to stand in a chat", |_, sovra| {
        let mut asked = sovra.runs.questions.iter();
        asked.find(|asked| asked.chat.is_some()).cloned()
    });
    assert_eq!(question.chat.as_deref(), Some(chat.as_str()));
    sovra.go_on(&question);
    sovra.close();
}

#[test]
fn a_workflow_pointed_at_sovras_own_folder_is_refused_and_changes_nothing() {
    let computer = Computer::new("own-folder");
    let documents = computer.documents();
    let own = computer.sovras_folder();
    let mut sovra = computer.start_as_the_app_does();
    let on = sovra.build_of(
        "Look inside Sovra",
        vec![
            act(
                "folder",
                "files.make_folder",
                &[("name", "Mine now"), ("folder", own.to_str().unwrap())],
            ),
            act("line", "chat.say", &[("text", "Made it.")]),
        ],
    );
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };

    // The step is refused, and the run asks what to do about it.
    let question = sovra.until("the run to say the step did not work", |_, sovra| {
        sovra.question(&run)
    });
    assert!(
        question
            .words
            .contains("Sovra keeps its own files there, so a workflow cannot use that folder."),
        "{}",
        question.words
    );
    let QuestionKind::Decision { choices } = &question.kind else {
        panic!(
            "a step that did not work asks what to do: {:?}",
            question.kind
        );
    };
    assert!(
        choices
            .iter()
            .any(|choice| choice.choice == Choice::LeaveIt),
        "{choices:?}"
    );
    sovra.send(WorkflowCommand::Answer {
        run: run.clone(),
        wait: question.wait.clone(),
        answer: Answer::Decision {
            choice: Choice::LeaveIt,
        },
        content: question.content,
        by: PersonAt::ThisComputer,
    });
    sovra.send(WorkflowCommand::OpenRun { run: run.clone() });
    let watched = sovra.until("the run to end", |_, sovra| {
        sovra
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run && !watched.in_progress)
            .map(|watched| (**watched).clone())
    });
    assert_eq!(watched.steps[1].state, StepState::NotReached);

    // Nothing was made in Sovra's folder, the workflow only asked, and the
    // person's own folder was not touched.
    assert!(!own.join("Mine now").exists());
    assert!(
        !everything_in(&own)
            .iter()
            .any(|inside| inside.contains("Mine now")),
        "something of that name is inside Sovra's folder"
    );
    assert_eq!(sovra.said[0].1, question.words);
    assert!(sovra.said.iter().all(|(_, line)| line != "Made it."));
    assert_eq!(everything_in(&documents), Vec::<String>::new());
    sovra.close();
}

/// Asks where a picked folder really is, as a screen does after its picker.
fn resolved(
    sovra: &mut Sovra,
    request_id: u64,
    location: &std::path::Path,
) -> Result<String, String> {
    let answer = sovra.desk(DeskCommand::ResolveFolder {
        request_id,
        location: location.to_str().unwrap().to_owned(),
    });
    match answer {
        DeskEvent::FolderResolved {
            request_id: answered,
            folder,
        } => {
            assert_eq!(answered, request_id);
            folder
        }
        other => panic!("the folder is answered for: {other:?}"),
    }
}

#[test]
fn a_picked_folder_is_found_on_the_real_disk_and_sovras_own_is_refused() {
    let computer = Computer::new("picked-folder");
    let documents = computer.documents();
    let invoices = documents.join("Invoices");
    std::fs::create_dir_all(&invoices).unwrap();
    let own = computer.sovras_folder();
    let mut sovra = computer.start_as_the_app_does();

    // An ordinary folder is where it was picked.
    assert_eq!(
        resolved(&mut sovra, 1, &invoices),
        Ok(invoices.to_str().unwrap().to_owned())
    );

    // One reached through a shortcut comes back as the place itself, which
    // is what a step is then given.
    #[cfg(unix)]
    {
        let shortcut = documents.join("Shortcut to invoices");
        std::os::unix::fs::symlink(&invoices, &shortcut).unwrap();
        assert_eq!(
            resolved(&mut sovra, 2, &shortcut),
            Ok(invoices.to_str().unwrap().to_owned())
        );
    }

    // Sovra's own folder, and a folder inside it, are refused in plain words.
    for (request_id, inside) in [(3, own.clone()), (4, own.join("memory"))] {
        assert_eq!(
            resolved(&mut sovra, request_id, &inside),
            Err(
                "Sovra keeps its own files there, so a workflow cannot use that folder.".to_owned()
            ),
            "{}",
            inside.display()
        );
    }

    // A folder that is not there, and something that is not a folder.
    let gone = documents.join("Not here");
    assert_eq!(
        resolved(&mut sovra, 5, &gone),
        Err(format!("There is no folder at \"{}\".", gone.display()))
    );
    let file = documents.join("a.txt");
    std::fs::write(&file, "words").unwrap();
    assert_eq!(
        resolved(&mut sovra, 6, &file),
        Err(format!("\"{}\" is not a folder.", file.display()))
    );

    // Nothing was made or changed by looking.
    let mut left = everything_in(&documents);
    left.retain(|name| name != "Shortcut to invoices");
    assert_eq!(left, ["Invoices", "a.txt"]);
    sovra.close();
}

#[test]
fn trying_a_workflow_that_changes_files_changes_nothing_on_the_real_disk() {
    let computer = Computer::new("try-real");
    let documents = computer.documents();
    let folder = documents.to_str().unwrap().to_owned();
    let mut sovra = computer.start_as_the_app_does();
    // The same workflow the real runner carries out in the test above, here
    // only made: it is off, and was never turned on.
    let made = sovra.make(
        "Tidy the invoices",
        vec![
            act(
                "folder",
                "files.make_folder",
                &[("name", "Paid"), ("folder", &folder)],
            ),
            act(
                "note",
                "note.save",
                &[("title", "Invoices"), ("text", "The Paid folder is ready.")],
            ),
            act("line", "chat.say", &[("text", "All tidy.")]),
        ],
    );
    assert!(!made.on);

    // Try it, with the runner the app uses and the real disk behind it.
    let tried = sovra.try_it(&made);
    let (_, _, answer) = sovra.runs.last_try.clone().expect("the press was answered");
    let run = answer.run().clone();
    let watched = sovra.until("the try to be shown as ended", |_, sovra| {
        sovra
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run && !watched.in_progress)
            .map(|watched| (**watched).clone())
    });

    // It is a try from top to bottom: every step is what it would do.
    assert!(watched.trial);
    assert_eq!(watched.title, "Tidy the invoices");
    assert!(
        watched.status.contains("Nothing was changed"),
        "{}",
        watched.status
    );
    let states: Vec<StepState> = watched.steps.iter().map(|step| step.state).collect();
    assert_eq!(states, [StepState::WouldDo; 3]);
    // What the first step would do names the folder it would make, and
    // where, in full.
    let would = watched.steps[0].would.as_ref().expect("what it would do");
    assert!(would.sentence.contains("Paid"), "{}", would.sentence);
    let given: Vec<(&str, &str)> = would
        .given
        .iter()
        .map(|input| (input.name.as_str(), input.shown.as_str()))
        .collect();
    assert!(
        given.iter().any(|(_, shown)| shown.contains("Paid"))
            && given.iter().any(|(_, shown)| shown.contains(&folder)),
        "{given:?}"
    );
    let result = watched.trial_result.clone().expect("how the try went");
    assert!(result.worked, "{:?}", result.problems);
    assert_eq!(result.definition, made.hash);
    assert!(
        watched
            .trial_notes
            .iter()
            .any(|note| note.text.contains("Nothing was changed")
                || note.text.contains("nothing was changed")
                || note.text.contains("not checked")),
        "the try says what it did not check: {:?}",
        watched.trial_notes
    );

    // Nothing was made, saved or said.
    assert!(!documents.join("Paid").exists());
    assert_eq!(everything_in(&documents), Vec::<String>::new());
    let notes = sovra
        .library()
        .into_iter()
        .filter(|artifact| artifact.title == "Invoices")
        .count();
    assert_eq!(notes, 0, "no note was saved");
    assert_eq!(sovra.said, Vec::<(String, String)>::new());

    // The desk has noted the try: the workflow may be turned on now.
    assert_eq!(tried.turn_on_words(), Vec::<String>::new());
    assert!(tried.tried.as_ref().is_some_and(|tried| tried.worked));
    sovra.close();
}

#[test]
fn a_yes_covers_the_file_that_was_there_and_no_other_on_the_real_disk() {
    let computer = Computer::new("same-file");
    let documents = computer.documents();
    let (inbox, paid) = (documents.join("Inbox"), documents.join("Paid"));
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::create_dir_all(&paid).unwrap();
    std::fs::write(inbox.join("a.pdf"), "invoice 93").unwrap();
    let mut sovra = computer.start_as_the_app_does();
    let on = sovra.build_of(
        "File the invoice",
        vec![
            Step::AskMeFirst(AskStep {
                id: StepId::from("ask"),
                question: Template::plain("File it?"),
                answer: AskKind::Approval,
                who: vec![Who::Me],
                expires_after_ms: 10 * 60_000,
                on_expiry: OnExpiry::Refuse,
            }),
            act(
                "file-it",
                "files.move",
                &[
                    ("file", "a.pdf"),
                    ("from", inbox.to_str().unwrap()),
                    ("into", paid.to_str().unwrap()),
                ],
            ),
        ],
    );
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    let question = sovra.until("the run to ask", |_, sovra| sovra.question(&run));
    assert_eq!(question.kind, QuestionKind::YesOrNo);

    // Another file takes the name before the person answers.
    std::fs::write(inbox.join("a.pdf"), "invoice 94").unwrap();
    sovra.go_on(&question);
    let trouble = sovra.until("the run to say the step did not work", |_, sovra| {
        sovra
            .question(&run)
            .filter(|asked| asked.key() != question.key())
    });
    assert!(
        trouble
            .words
            .contains("This file has changed since the question was asked."),
        "{}",
        trouble.words
    );
    assert_eq!(everything_in(&paid), Vec::<String>::new());
    assert_eq!(
        std::fs::read_to_string(inbox.join("a.pdf")).unwrap(),
        "invoice 94"
    );

    // The person has looked at it and has it tried again.
    sovra.go_on(&trouble);
    sovra.send(WorkflowCommand::OpenRun { run: run.clone() });
    let watched = sovra.until("the run to end", |_, sovra| {
        sovra
            .runs
            .watched
            .as_ref()
            .filter(|watched| watched.run == run && !watched.in_progress)
            .map(|watched| (**watched).clone())
    });
    assert_eq!(watched.steps[1].state, StepState::Done);
    assert_eq!(
        std::fs::read_to_string(paid.join("a.pdf")).unwrap(),
        "invoice 94"
    );
    assert_eq!(everything_in(&inbox), Vec::<String>::new());
    sovra.close();
}

#[test]
fn a_yes_given_to_a_try_lets_nothing_through_in_a_real_run_on_the_real_database() {
    let computer = Computer::new("two-yeses");
    let mut sovra = computer.start();
    let on = sovra.build();
    let StartAnswer::Started { run: real } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    let real_question = sovra.until("the run to ask", |_, sovra| sovra.question(&real));
    let run = sovra.trying(&on, "try-beside");
    let question = sovra.until("the try to ask", |_, sovra| sovra.question(&run));
    assert!(question.trial && !real_question.trial);
    // The same workflow asks the same thing, and it is not the same question.
    assert_eq!(question.words, real_question.words);
    assert_eq!(question.covers, real_question.covers);

    sovra.yes_meant_for(&real_question, &question);
    sovra.yes_meant_for(&question, &real_question);
    assert_eq!(computer.world.calls("note.save"), 0, "neither yes counted");

    // The try's own yes shows the save and does not make it.
    let watched = sovra.see_through(&run);
    assert!(watched.trial);
    assert!(watched.trial_result.is_some_and(|result| result.worked));
    assert_eq!(computer.world.calls("note.save"), 0);
    // The real run is still asking, and its own yes makes the save.
    all_done(&sovra.see_through(&real));
    assert_eq!(computer.world.calls("note.save"), 1);
    sovra.close();
}

#[test]
fn tries_and_runs_are_listed_page_by_page_on_the_real_database_and_after_a_restart() {
    let computer = Computer::new("pages");
    let mut sovra = computer.start();
    // Tried once and turned on, run once, and tried until there is more than
    // a page of them.
    let on = sovra.build_of(
        "Say hello",
        vec![act("hello", "chat.say", &[("text", "Hello")])],
    );
    let StartAnswer::Started { run: real } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    sovra.see_through(&real);
    let tries: Vec<RunId> = (0..MAX_RUNS_SHOWN + 2)
        .map(|index| {
            let run = sovra.trying(&on, &format!("try-{index}"));
            sovra.see_through(&run);
            run
        })
        .collect();
    let all = tries.len() + 2;
    let rows = sovra.every_run(&on, all);
    assert_eq!(rows.len(), all);
    let marked: Vec<&RunId> = rows
        .iter()
        .filter(|row| !row.trial)
        .map(|row| &row.run)
        .collect();
    assert_eq!(marked, [&real], "every run but the real one is a try");
    for run in &tries {
        assert_eq!(rows.iter().filter(|row| row.run == *run).count(), 1);
    }
    assert!(
        rows.iter().all(|row| row.ended_at.is_some())
            && rows
                .windows(2)
                .all(|pair| pair[0].started_at >= pair[1].started_at),
        "each ended, and the newest is first"
    );
    sovra.close();

    // The database gives the same list to the next Sovra.
    let mut sovra = computer.start();
    sovra.until("the driver to be up", |event, _| {
        matches!(event, Event::Workflow(WorkflowEvent::Standing(_))).then_some(())
    });
    assert_eq!(sovra.every_run(&on, all), rows);
    assert_eq!(
        computer.world.done("chat.say"),
        1,
        "only the real run spoke"
    );
    sovra.close();
}

/// How long the rows of as many workflows as there can be take, from asking
/// the store to the rows on a screen, when some of the newest runs wait for a
/// time. Run it by name: it says what it measured and holds nobody to a number.
#[test]
#[ignore = "a measurement, to be run by name"]
fn the_rows_of_many_workflows_are_measured() {
    const WORKFLOWS: usize = 500;
    const WAITING: usize = 200;
    const TIMES: usize = 7;
    let computer = Computer::new("rows-measured");
    let mut sovra = computer.start();
    for index in 0..WORKFLOWS {
        let title = format!("Workflow {index}");
        let steps = vec![
            Step::Wait(WaitStep {
                id: StepId::from("wait"),
                wait: WaitFor::Duration { ms: 3_000_000 },
            }),
            act("last", "chat.say", &[("text", "Done")]),
        ];
        if index < WAITING {
            let on = sovra.build_of(&title, steps);
            let answer = sovra.pressed(&on, &format!("press-{index}"));
            assert!(matches!(answer, StartAnswer::Started { .. }), "{answer:?}");
        } else {
            let made = sovra.make(&title, steps);
            sovra.try_it(&made);
        }
    }
    sovra.close();

    let mut took = Vec::new();
    let mut whole = 0;
    for _ in 0..TIMES {
        let life = Life::long();
        let mut sovra = computer.start_for(&life);
        while sovra.rows_came.is_none() {
            sovra.take(EVENT_WAIT).expect("the rows come");
        }
        let asked = life
            .asked_for_the_newest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .expect("the newest runs were asked for");
        took.push(sovra.rows_came.unwrap().duration_since(asked));
        assert_eq!(sovra.runs.latest.len(), WORKFLOWS);
        let rows = sovra.runs.latest.values();
        whole = rows
            .filter(|row| row.last.status.starts_with("Waiting until "))
            .count();
        sovra.close();
    }
    took.sort();
    println!(
        "{WORKFLOWS} workflows, {WAITING} waiting for a time, {whole} of them saying which: the \
         rows took {:?} in the middle of {TIMES} times, {:?} at least and {:?} at most",
        took[TIMES / 2],
        took[0],
        took[TIMES - 1]
    );
}
