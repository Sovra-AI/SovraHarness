//! Workflows as saved things, driven through the runtime's `Client`: made,
//! changed by checked edits, kept in versions, turned on and off, deleted.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sovra_core::artifacts::{
    Artifact, ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
};
use sovra_core::auth::AuthRecords;
use sovra_core::records::RecordRow;
use sovra_core::workflow_desk::{
    Asked, ChangeKind, DESK_RECORD, DeskCommand, DeskEvent, DeskFailure, DeskRecord, DeskRefusal,
    HelperRequest, KeptWhy, MAX_PROPOSALS, PersonAt, ProposalId, Proposer, Settled, WorkflowView,
};
use sovra_core::workflows::{
    ActionName, Definition, DoStep, Edit, Input, Limits, RefusalKind, SequenceRef, Slot, StartTime,
    Step, StepId, Value, When, WideningKind, WorkflowId,
};
use sovra_core::{
    ChatThread, Command, Episode, EpisodeId, Event, FactId, MemoryCandidate, MemoryClaim,
    MemoryError, MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPolicy, MemoryStore,
    NewEpisode, NewFact, RecallQuery, RecalledFact, Timestamp,
};
use sovra_runtime::Client;

const WAIT: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// A store that keeps what it is given in files
// ---------------------------------------------------------------------------

/// Artifacts and records as one file each, written before the call returns.
/// A second runtime opened on a copy of the folder sees exactly what a new
/// start of Sovra would see.
pub(crate) struct DiskStore {
    dir: PathBuf,
    /// Writes fail, as a full or busy disk would make them.
    broken: AtomicBool,
    /// The kind of each record that could not be written, in their order.
    refused: std::sync::Mutex<Vec<String>>,
    /// How many files were written, and how many bytes that was.
    written: std::sync::Mutex<(usize, usize)>,
    /// The chats, for as long as this is there. A deleted one stays.
    chats: std::sync::Mutex<BTreeMap<String, ChatThread>>,
    /// Who has an account and is signed in, for as long as this is there.
    accounts: std::sync::Mutex<Option<AuthRecords>>,
    /// The folder, when nobody else needs it.
    _own: Option<tempfile::TempDir>,
}

impl DiskStore {
    pub(crate) fn at(dir: &Path) -> Arc<Self> {
        Self::keeping(dir, None)
    }

    /// One in a folder that goes when it does.
    pub(crate) fn of_its_own() -> Arc<Self> {
        let folder = tempfile::tempdir().expect("a folder of its own");
        let dir = folder.path().to_owned();
        Self::keeping(&dir, Some(folder))
    }

    fn keeping(dir: &Path, own: Option<tempfile::TempDir>) -> Arc<Self> {
        std::fs::create_dir_all(dir.join("artifacts")).expect("the test's own files are in order");
        std::fs::create_dir_all(dir.join("records")).expect("the test's own files are in order");
        Arc::new(Self {
            dir: dir.to_owned(),
            broken: AtomicBool::new(false),
            refused: std::sync::Mutex::default(),
            written: std::sync::Mutex::default(),
            chats: std::sync::Mutex::default(),
            accounts: std::sync::Mutex::default(),
            _own: own,
        })
    }

    /// This chat as it is saved, a deleted one too.
    pub(crate) fn chat(&self, id: &str) -> Option<ChatThread> {
        let chats = self.chats.lock().expect("no test died holding it");
        chats.get(id).cloned()
    }

    /// How many files were written so far, and how many bytes that was.
    pub(crate) fn written(&self) -> (usize, usize) {
        *self.written.lock().expect("no test died holding it")
    }

    /// Every write fails from now on, or works again.
    pub(crate) fn break_writes(&self, broken: bool) {
        self.broken.store(broken, Ordering::SeqCst);
    }

    /// How many records of this kind could not be written so far.
    pub(crate) fn refused(&self, kind: &str) -> usize {
        let refused = self.refused.lock().expect("no test died holding it");
        refused.iter().filter(|one| *one == kind).count()
    }

    fn artifact_path(dir: &Path, id: &str) -> PathBuf {
        dir.join("artifacts").join(format!("{id}.json"))
    }

    fn record_path(dir: &Path, kind: &str, id: &str) -> PathBuf {
        dir.join("records").join(format!("{kind}--{id}.json"))
    }

    fn check(&self) -> Result<(), MemoryError> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(MemoryError::Backend("the disk is full".into()));
        }
        Ok(())
    }

    fn write(&self, path: &Path, text: &str) -> Result<(), MemoryError> {
        let mut written = self.written.lock().expect("no test died holding it");
        *written = (written.0 + 1, written.1 + text.len());
        drop(written);
        let partial = path.with_extension("partial");
        std::fs::write(&partial, text)
            .and_then(|()| std::fs::rename(&partial, path))
            .map_err(|error| MemoryError::Backend(error.to_string()))
    }
}

#[async_trait::async_trait]
impl MemoryStore for DiskStore {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: false,
            generation: 0,
        })
    }

    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }

    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        Err(MemoryError::Backend("unused in the workflow tests".into()))
    }

    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        Ok(None)
    }

    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        Ok(Vec::new())
    }

    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn memory_job(&self, id: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        Err(MemoryError::Backend(format!("no job for {}", id.0)))
    }

    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        Err(MemoryError::Backend("unused in the workflow tests".into()))
    }

    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        Err(MemoryError::Backend("unused in the workflow tests".into()))
    }

    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }

    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        Err(MemoryError::Backend("unused in the workflow tests".into()))
    }

    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }

    async fn load_auth(&self) -> Result<Option<AuthRecords>, MemoryError> {
        let accounts = self.accounts.lock().expect("no test died holding it");
        Ok(accounts.clone())
    }

    async fn save_auth(&self, records: &AuthRecords) -> Result<(), MemoryError> {
        *self.accounts.lock().expect("no test died holding it") = Some(records.clone());
        Ok(())
    }

    async fn save_chat_thread(&self, thread: &ChatThread) -> Result<(), MemoryError> {
        let mut chats = self.chats.lock().expect("no test died holding it");
        chats.insert(thread.id.clone(), thread.clone());
        Ok(())
    }

    async fn list_chat_threads(&self, _: usize) -> Result<Vec<ChatThread>, MemoryError> {
        let chats = self.chats.lock().expect("no test died holding it");
        let listed = chats.values().filter(|thread| thread.is_active());
        Ok(listed.cloned().collect())
    }

    async fn delete_chat_thread(&self, id: &str, at: Timestamp) -> Result<(), MemoryError> {
        let mut chats = self.chats.lock().expect("no test died holding it");
        if let Some(thread) = chats.get_mut(id) {
            thread.deleted_at = Some(at);
        }
        Ok(())
    }

    async fn list_artifacts(&self) -> Result<Vec<Artifact>, MemoryError> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(self.dir.join("artifacts"))
            .expect("the test's own files are in order")
        {
            let path = entry.expect("the test's own files are in order").path();
            if path.extension().is_some_and(|ending| ending == "json") {
                let text =
                    std::fs::read_to_string(&path).expect("the test's own files are in order");
                found.push(serde_json::from_str(&text).expect("the test's own files are in order"));
            }
        }
        Ok(found)
    }

    async fn save_artifact(&self, artifact: &Artifact) -> Result<(), MemoryError> {
        self.check()?;
        self.write(
            &Self::artifact_path(&self.dir, &artifact.id),
            &serde_json::to_string(artifact).expect("the test's own files are in order"),
        )
    }

    async fn delete_artifact(&self, id: &str, _: Timestamp) -> Result<(), MemoryError> {
        self.check()?;
        let path = Self::artifact_path(&self.dir, id);
        // Soft: the file stays, under a name the list does not read.
        std::fs::rename(&path, path.with_extension("deleted"))
            .map_err(|error| MemoryError::Backend(error.to_string()))
    }

    async fn list_records(&self, _: &str, _: usize, _: usize) -> Result<Vec<String>, MemoryError> {
        Ok(Vec::new())
    }

    async fn record(&self, kind: &str, id: &str) -> Result<Option<String>, MemoryError> {
        let path = Self::record_path(&self.dir, kind, id);
        let Ok(text) = std::fs::read_to_string(path) else {
            return Ok(None);
        };
        let saved: serde_json::Value =
            serde_json::from_str(&text).expect("the test's own files are in order");
        Ok(saved["json"].as_str().map(str::to_owned))
    }

    async fn save_record(&self, row: &RecordRow, expected: u64) -> Result<(), MemoryError> {
        if let Err(error) = self.check() {
            let mut refused = self.refused.lock().expect("no test died holding it");
            refused.push(row.kind.clone());
            return Err(error);
        }
        let path = Self::record_path(&self.dir, &row.kind, &row.id);
        let current = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|saved| saved["revision"].as_u64())
            .unwrap_or(0);
        if current != expected || row.revision != expected + 1 {
            return Err(MemoryError::Backend(
                "This record changed. Reopen it before trying again.".into(),
            ));
        }
        self.write(
            &path,
            &serde_json::json!({ "revision": row.revision, "json": row.record_json }).to_string(),
        )
    }
}

/// The workflow's text as it is in its file now.
fn on_disk(dir: &Path, id: &WorkflowId) -> String {
    let text = std::fs::read_to_string(DiskStore::artifact_path(dir, id.as_str()))
        .expect("the test's own files are in order");
    let artifact: Artifact =
        serde_json::from_str(&text).expect("the test's own files are in order");
    assert_eq!(artifact.kind, ArtifactKind::Workflow);
    artifact.content
}

fn artifact_on_disk(dir: &Path, id: &WorkflowId) -> Artifact {
    let text = std::fs::read_to_string(DiskStore::artifact_path(dir, id.as_str()))
        .expect("the test's own files are in order");
    serde_json::from_str(&text).expect("the test's own files are in order")
}

fn record_on_disk(dir: &Path, id: &WorkflowId) -> DeskRecord {
    let text = std::fs::read_to_string(DiskStore::record_path(dir, DESK_RECORD, id.as_str()))
        .expect("the test's own files are in order");
    let saved: serde_json::Value =
        serde_json::from_str(&text).expect("the test's own files are in order");
    DeskRecord::from_json(
        saved["json"]
            .as_str()
            .expect("the test's own files are in order"),
    )
    .expect("the test's own files are in order")
}

/// Every byte under `dir`, to look for something that must not be there.
fn everything_under(dir: &Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(dir).expect("the test's own files are in order") {
        let path = entry.expect("the test's own files are in order").path();
        if path.is_dir() {
            all.push_str(&everything_under(&path));
        } else {
            all.push_str(&String::from_utf8_lossy(
                &std::fs::read(&path).expect("the test's own files are in order"),
            ));
        }
    }
    all
}

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("the test's own files are in order");
    for entry in std::fs::read_dir(from).expect("the test's own files are in order") {
        let path = entry.expect("the test's own files are in order").path();
        let target = to.join(path.file_name().expect("the test's own files are in order"));
        if path.is_dir() {
            copy_folder(&path, &target);
        } else {
            std::fs::copy(&path, &target).expect("the test's own files are in order");
        }
    }
}

// ---------------------------------------------------------------------------
// Starting, sending, waiting
// ---------------------------------------------------------------------------

pub(crate) type Events = async_channel::Receiver<Event>;

/// A clock to wait by, shared by every test that waits.
fn clock() -> &'static tokio::runtime::Runtime {
    static CLOCK: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    CLOCK.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a clock for the tests")
    })
}

/// Lets time pass, for what tells nobody when it has happened.
pub(crate) fn pause(length: Duration) {
    clock().block_on(async { tokio::time::sleep(length).await });
}

pub(crate) fn recv(events: &Events) -> Event {
    clock()
        .block_on(async { tokio::time::timeout(WAIT, events.recv()).await })
        .expect("timed out waiting for the runtime")
        .expect("the runtime stopped")
}

pub(crate) fn wait_ready(events: &Events) {
    while !matches!(recv(events), Event::Ready { .. }) {}
}

/// A runner that says every action happened. A try carries out nothing but
/// a read, so it is only ever asked for one of those.
struct SaysDone;

#[async_trait::async_trait]
impl sovra_core::workflows::ActionRunner for SaysDone {
    fn actions(&self) -> Vec<ActionName> {
        sovra_core::workflows::builtin_actions()
            .names()
            .cloned()
            .collect()
    }

    async fn carry_out(
        &self,
        _: &sovra_core::workflows::ActionCall,
    ) -> sovra_core::workflows::ActionOutcome {
        sovra_core::workflows::ActionOutcome::Happened {
            result: Value::record([]),
        }
    }

    async fn already_happened(
        &self,
        _: &sovra_core::workflows::ActionCall,
    ) -> sovra_core::workflows::ActionOutcome {
        sovra_core::workflows::ActionOutcome::CannotTell {
            reason: "This place cannot be asked.".to_owned(),
        }
    }
}

/// What a runtime is handed so that a workflow can be tried, which comes
/// before turning one on: somewhere to keep runs, here in memory, and
/// something to carry actions out.
pub(crate) fn something_to_try_with() -> sovra_runtime::WorkflowServices {
    use crate::workflows::support::{Disk, Life, Store};
    let store: Arc<dyn sovra_core::workflows::WorkflowStore> =
        Arc::new(Store::on(&Arc::new(Disk::default()), &Life::long()));
    sovra_runtime::WorkflowServices::new(
        sovra_runtime::WorkflowStoreTaker::ready(store),
        sovra_runtime::WorkflowActions::Runner(Arc::new(SaysDone)),
    )
}

/// A runtime with no storage: everything is kept for the run.
fn started() -> (Client, Events) {
    let client = sovra_runtime::start_with_services(
        "9.9.9",
        sovra_core::AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            workflows: Some(something_to_try_with()),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let events = client.events();
    wait_ready(&events);
    (client, events)
}

fn started_on(store: &Arc<DiskStore>) -> (Client, Events) {
    let store = Arc::clone(store);
    let memory: sovra_runtime::MemoryFactory = Box::new(move || {
        let store = Arc::clone(&store);
        Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
    });
    let client = sovra_runtime::start_with_services(
        "9.9.9",
        sovra_core::AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            memory: Some(memory),
            workflows: Some(something_to_try_with()),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let events = client.events();
    wait_ready(&events);
    (client, events)
}

pub(crate) fn stop(client: &Client, events: &Events) {
    client
        .send(Command::Shutdown)
        .expect("runtime accepts shutdown");
    while !matches!(recv(events), Event::Stopped) {}
}

fn send(client: &Client, command: DeskCommand) {
    client
        .send(Command::WorkflowDesk(command))
        .expect("runtime accepts workflow commands");
}

fn next_desk(events: &Events) -> DeskEvent {
    loop {
        if let Event::WorkflowDesk(event) = recv(events) {
            return event;
        }
    }
}

fn next_artifact(events: &Events) -> ArtifactEvent {
    loop {
        if let Event::Artifacts(event) = recv(events) {
            return event;
        }
    }
}

// ---------------------------------------------------------------------------
// Building edits
// ---------------------------------------------------------------------------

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

pub(crate) fn say(name: &str, text: &str) -> Step {
    act(name, "chat.say", &[("text", text)])
}

/// A step that does something outside Sovra: what a person is asked about.
fn moves(name: &str) -> Step {
    act(
        name,
        "files.move",
        &[
            ("file", "a.pdf"),
            ("from", "/home/sam/Invoices"),
            ("into", "/home/sam/Paid"),
        ],
    )
}

/// Every day at nine, so that the workflow has a switch.
pub(crate) fn every_day() -> Edit {
    Edit::SetWhen {
        when: When::AtATime {
            cadence: StartTime::Daily { hour: 9, minute: 0 },
        },
    }
}

pub(crate) fn add(index: usize, step: Step) -> Edit {
    Edit::AddStep {
        at: Slot::new(SequenceRef::Top, index),
        step,
    }
}

pub(crate) fn rename(title: &str) -> Edit {
    Edit::Rename {
        title: Some(title.to_owned()),
        description: None,
    }
}

fn step_names(view: &WorkflowView) -> Vec<&str> {
    view.definition
        .steps
        .iter()
        .map(|step| step.id().as_str())
        .collect()
}

// ---------------------------------------------------------------------------
// The steps of a test
// ---------------------------------------------------------------------------

pub(crate) fn create(client: &Client, events: &Events, title: &str) -> Box<WorkflowView> {
    send(
        client,
        DeskCommand::CreateDraft {
            request_id: 11,
            title: title.into(),
            description: String::new(),
            by: Proposer::Person,
            chat: None,
        },
    );
    match next_desk(events) {
        DeskEvent::Created {
            request_id: 11,
            by: Proposer::Person,
            view,
        } => view,
        other => panic!("a workflow is made: {other:?}"),
    }
}

fn edit_as(
    client: &Client,
    events: &Events,
    id: &WorkflowId,
    by: Proposer,
    edits: Vec<Edit>,
) -> DeskEvent {
    send(
        client,
        DeskCommand::ApplyEdits {
            id: id.clone(),
            edits,
            by,
            from: PersonAt::ThisComputer,
        },
    );
    next_desk(events)
}

/// The person makes a change that is accepted.
pub(crate) fn change(
    client: &Client,
    events: &Events,
    id: &WorkflowId,
    edits: Vec<Edit>,
) -> Box<WorkflowView> {
    match edit_as(client, events, id, Proposer::Person, edits) {
        DeskEvent::Changed {
            view,
            change: ChangeKind::Edited,
            by: Proposer::Person,
            ..
        } => view,
        other => panic!("the person's change is made: {other:?}"),
    }
}

fn refusal(event: DeskEvent) -> DeskRefusal {
    match event {
        DeskEvent::Refused { refusal, .. } => refusal,
        other => panic!("refused: {other:?}"),
    }
}

fn open(client: &Client, events: &Events, id: &WorkflowId) -> Box<WorkflowView> {
    send(client, DeskCommand::Open { id: id.clone() });
    match next_desk(events) {
        DeskEvent::Opened { view } => view,
        other => panic!("opened: {other:?}"),
    }
}

/// Tries the workflow as a person does with **Try it**, says yes to whatever
/// the try asks, and waits until the desk has noted how the try went. A
/// workflow that is not ready is not tried, and this says nothing: turning
/// it on then says why.
pub(crate) fn try_it(
    client: &Client,
    events: &Events,
    view: &WorkflowView,
) -> Option<Box<WorkflowView>> {
    try_and_answer(client, events, view, &sovra_core::workflows::Answer::Yes)
}

/// [`try_it`], with `answer` given to whatever the try asks.
fn try_and_answer(
    client: &Client,
    events: &Events,
    view: &WorkflowView,
    answer: &sovra_core::workflows::Answer,
) -> Option<Box<WorkflowView>> {
    use sovra_core::workflow_runs::{RunAsked, STARTING_UP, WorkflowCommand, WorkflowEvent};
    static PRESSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let press = format!("try-{}", PRESSES.fetch_add(1, Ordering::SeqCst));
    let pressed = || {
        client
            .send(Command::Workflow(WorkflowCommand::TryNow {
                workflow: view.id.clone(),
                seen: view.hash,
                press: press.clone(),
                by: PersonAt::ThisComputer,
            }))
            .expect("runtime accepts run commands");
    };
    pressed();
    let mut answered: Vec<String> = Vec::new();
    loop {
        match recv(events) {
            Event::WorkflowDesk(DeskEvent::Tried { view: tried }) if tried.id == view.id => {
                return Some(tried);
            }
            Event::Workflow(WorkflowEvent::Refused(refusal)) if refusal.asked == RunAsked::Try => {
                // The part that runs workflows comes up behind the runtime.
                if refusal.reason == STARTING_UP {
                    pressed();
                } else {
                    return None;
                }
            }
            Event::Workflow(WorkflowEvent::Questions { questions, .. }) => {
                for question in questions {
                    if question.trial
                        && question.workflow == view.id
                        && !answered.contains(&question.key())
                    {
                        answered.push(question.key());
                        client
                            .send(Command::Workflow(WorkflowCommand::Answer {
                                run: question.run.clone(),
                                wait: question.wait.clone(),
                                answer: answer.clone(),
                                content: question.content,
                                by: PersonAt::ThisComputer,
                            }))
                            .expect("runtime accepts run commands");
                    }
                }
            }
            _ => {}
        }
    }
}

/// Turns the workflow on as a person does who says yes to what is asked.
pub(crate) fn turn_on(client: &Client, events: &Events, view: &WorkflowView) -> DeskEvent {
    send(
        client,
        DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: PersonAt::ThisComputer,
            agreed: true,
        },
    );
    next_desk(events)
}

/// A workflow that says hello every day. It is ready to turn on.
fn hello(client: &Client, events: &Events) -> Box<WorkflowView> {
    let made = create(client, events, "Say hello");
    change(
        client,
        events,
        &made.id,
        vec![add(0, say("hello", "Hello")), every_day()],
    )
}

/// The same workflow, turned on by the person. From here on a change of the
/// helper's that has it do something outside Sovra waits for them.
fn hello_on(client: &Client, events: &Events) -> Box<WorkflowView> {
    let ready = hello(client, events);
    match turn_on(client, events, &ready) {
        DeskEvent::TurnedOn { view } => view,
        other => panic!("the person turns it on: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Making, changing, undo and redo
// ---------------------------------------------------------------------------

#[test]
fn a_workflow_is_made_changed_undone_and_redone() {
    let (client, events) = started();
    send(&client, DeskCommand::List);
    assert_eq!(next_desk(&events), DeskEvent::Listed { workflows: vec![] });

    let made = create(&client, &events, "  Morning summary ");
    assert_eq!(made.definition.title, "Morning summary");
    assert!(
        made.id.as_str().starts_with("art-"),
        "a workflow is an artifact"
    );
    assert_eq!(made.definition.id, made.id);
    assert!(!made.on && made.in_use.is_none());
    assert!(!made.can_undo && !made.can_redo);
    assert_ne!(
        made.turn_on_words(),
        Vec::<String>::new(),
        "it has no steps yet"
    );

    send(
        &client,
        DeskCommand::ApplyEdits {
            id: made.id.clone(),
            edits: vec![add(0, say("hello", "Hello"))],
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        },
    );
    let DeskEvent::Changed {
        view,
        change: ChangeKind::Edited,
        by: Proposer::Person,
        widened,
    } = next_desk(&events)
    else {
        panic!("the first step is added");
    };
    assert_eq!(step_names(&view), ["hello"]);
    assert!(widened.iter().any(|w| w.kind == WideningKind::NewAction));
    assert!(view.can_undo && !view.can_redo);
    // Nothing is left to fix, and no try is asked for.
    assert_eq!(view.turn_on_words(), [""; 0]);
    assert_eq!(view.sentences.len(), 2);

    send(
        &client,
        DeskCommand::Undo {
            id: made.id.clone(),
        },
    );
    let DeskEvent::Changed {
        view: undone,
        change: ChangeKind::Undone,
        ..
    } = next_desk(&events)
    else {
        panic!("undone");
    };
    assert_eq!(undone.definition, made.definition, "exactly as it was");
    assert!(!undone.can_undo && undone.can_redo);

    send(
        &client,
        DeskCommand::Redo {
            id: made.id.clone(),
        },
    );
    let DeskEvent::Changed {
        view: redone,
        change: ChangeKind::Redone,
        widened,
        ..
    } = next_desk(&events)
    else {
        panic!("redone");
    };
    assert_eq!(redone.definition, view.definition);
    assert_ne!(widened, Vec::new(), "redoing it widens again, and says so");
    assert!(redone.can_undo && !redone.can_redo);

    send(
        &client,
        DeskCommand::Redo {
            id: made.id.clone(),
        },
    );
    assert_eq!(
        refusal(next_desk(&events)).reasons,
        ["There is nothing to redo."]
    );

    send(&client, DeskCommand::List);
    let DeskEvent::Listed { workflows } = next_desk(&events) else {
        panic!("listed");
    };
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].id, made.id);
    // Finished. It runs when Run is pressed, so nothing is left to do.
    assert_eq!(workflows[0].next, None);
    assert!(!workflows[0].on);
    stop(&client, &events);
}

#[test]
fn two_workflows_with_one_title_are_listed_apart() {
    let (client, events) = started();
    let first = create(&client, &events, "Morning summary");
    let second = create(&client, &events, "Morning summary");
    assert_ne!(first.id, second.id);
    send(&client, DeskCommand::List);
    let DeskEvent::Listed { workflows } = next_desk(&events) else {
        panic!("listed");
    };
    let shown: Vec<&str> = workflows.iter().map(|row| row.shown_as.as_str()).collect();
    assert_eq!(shown, ["Morning summary", "Morning summary (2)"]);
    stop(&client, &events);
}

#[test]
fn a_workflow_that_is_not_there_is_said_plainly() {
    let (client, events) = started();
    send(
        &client,
        DeskCommand::Open {
            id: WorkflowId::from("art-0-0"),
        },
    );
    assert_eq!(
        next_desk(&events),
        DeskEvent::Failed {
            id: Some(WorkflowId::from("art-0-0")),
            request_id: None,
            kind: DeskFailure::Gone,
            message: "That workflow is no longer here.".into(),
        }
    );
    stop(&client, &events);
}

// ---------------------------------------------------------------------------
// The helper
// ---------------------------------------------------------------------------

#[test]
fn a_helpers_change_to_what_starts_by_itself_waits_until_it_is_kept_and_is_live_then() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let base = hello_on(&client, &events);
    let id = base.id.clone();

    // A change that lets the workflow do nothing new is made at once.
    let DeskEvent::Changed {
        view: renamed,
        by: Proposer::Helper,
        widened,
        ..
    } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![rename("Greet")],
    )
    else {
        panic!("the helper's harmless change is made");
    };
    assert_eq!(renamed.definition.title, "Greet");
    assert_eq!(widened, Vec::new());
    let before = on_disk(dir.path(), &id);

    // One that lets it do more is not made.
    let DeskEvent::ProposalWaiting { view, proposal } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("tell"))],
    ) else {
        panic!("the helper's widening change waits");
    };
    assert_eq!(view.definition, renamed.definition, "nothing is changed");
    assert_eq!(view.hash, renamed.hash);
    assert_eq!(
        on_disk(dir.path(), &id),
        before,
        "the saved copy is the same bytes"
    );
    assert_eq!(view.proposals.len(), 1);
    let shown = &view.proposals[0];
    assert_eq!(shown.id, proposal);
    assert!(
        shown
            .widens
            .iter()
            .any(|w| w.kind == WideningKind::NewAction)
    );
    assert_eq!(shown.before, view.sentences);
    assert_eq!(shown.after.len(), shown.before.len() + 1);
    assert_eq!(record_on_disk(dir.path(), &id).proposals.len(), 1);

    // While it waits, the workflow is not turned on.
    let refused = refusal(turn_on(&client, &events, &view));
    assert_eq!(refused.asked, Asked::TurnOn);
    assert_eq!(
        refused.reasons,
        [
            "A suggestion from Sovra's helper is waiting for your answer. Press Keep or Undo on it \
             first."
        ]
    );

    send(
        &client,
        DeskCommand::AcceptProposal {
            id: id.clone(),
            proposal,
            seen: view.hash,
            by: PersonAt::ThisComputer,
        },
    );
    let DeskEvent::ProposalSettled {
        view: accepted,
        proposal: settled,
        outcome: Settled::Accepted,
    } = next_desk(&events)
    else {
        panic!("accepted");
    };
    assert_eq!(settled, proposal);
    assert_eq!(step_names(&accepted), ["hello", "tell"]);
    assert_eq!(accepted.proposals, Vec::new());
    // The person said yes to what stands beside **Keep**. The workflow was in
    // use as it was, or about to be, so that is all that is new in it.
    assert!(accepted.on && !accepted.changes_not_in_use && !accepted.waits_to_go_live);
    assert_eq!(
        Definition::from_json(&on_disk(dir.path(), &id)).unwrap(),
        accepted.definition
    );
    assert_eq!(record_on_disk(dir.path(), &id).proposals, Vec::new());

    // The person may take the helper's accepted change back.
    send(&client, DeskCommand::Undo { id: id.clone() });
    let DeskEvent::Changed {
        view: undone,
        change: ChangeKind::Undone,
        ..
    } = next_desk(&events)
    else {
        panic!("undone");
    };
    assert_eq!(step_names(&undone), ["hello"]);

    // Accepting it twice is refused: it no longer waits.
    send(
        &client,
        DeskCommand::AcceptProposal {
            id,
            proposal,
            seen: undone.hash,
            by: PersonAt::ThisComputer,
        },
    );
    assert_eq!(
        refusal(next_desk(&events)).reasons,
        ["That suggestion is no longer waiting."]
    );
    stop(&client, &events);
}

#[test]
fn what_a_person_made_is_kept_before_the_helper_changes_it_and_outlives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    // The person's own draft, which was never on.
    let made = hello(&client, &events);
    let made = change(
        &client,
        &events,
        &made.id,
        vec![add(1, say("more", "And more"))],
    );
    let id = made.id.clone();
    assert_eq!(made.versions, Vec::new());

    // The helper empties it, one step at a time. Nothing is in use, so it is
    // not asked to wait.
    let mut last = made.clone();
    for step in ["hello", "more"] {
        let DeskEvent::Changed { view, .. } = edit_as(
            &client,
            &events,
            &id,
            Proposer::Helper,
            vec![Edit::RemoveStep {
                step: StepId::from(step),
            }],
        ) else {
            panic!("the helper takes a step out");
        };
        last = view;
    }
    assert_eq!(step_names(&last), Vec::<&str>::new());

    // What the person made was kept, once for both changes.
    let [kept] = last.versions.as_slice() else {
        panic!("one version: {:?}", last.versions);
    };
    assert_eq!(kept.why, Some(KeptWhy::BeforeHelper));
    assert_eq!(kept.hash, Some(made.hash));
    assert!(
        kept.proposed_by.is_some_and(|by| by.person && !by.helper),
        "it is the person's work: {kept:?}"
    );

    // Undo is gone with a restart. The version is not.
    stop(&client, &events);
    let (client, events) = started_on(&store);
    let found = open(&client, &events, &id);
    assert!(!found.can_undo);
    send(
        &client,
        DeskCommand::RestoreVersion {
            id: id.clone(),
            version: found.versions[0].version,
        },
    );
    let DeskEvent::Changed { view: back, .. } = next_desk(&events) else {
        panic!("brought back");
    };
    assert_eq!(back.definition.steps, made.definition.steps);

    // The person changes it again, so the helper's next change keeps it
    // again. What the restore put away is a version of its own.
    let versions = back.versions.len();
    change(&client, &events, &id, vec![rename("Mine again")]);
    let DeskEvent::Changed { view: after, .. } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(2, moves("tell"))],
    ) else {
        panic!("the helper adds a step");
    };
    assert_eq!(after.versions.len(), versions + 1);
    assert_eq!(after.versions[0].why, Some(KeptWhy::BeforeHelper));
    stop(&client, &events);
}

#[test]
fn the_helper_changes_nothing_it_could_not_keep_first() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let made = hello(&client, &events);
    store.break_writes(true);
    let answer = edit_as(
        &client,
        &events,
        &made.id,
        Proposer::Helper,
        vec![Edit::RemoveStep {
            step: StepId::from("hello"),
        }],
    );
    assert!(matches!(answer, DeskEvent::Failed { .. }), "{answer:?}");
    store.break_writes(false);
    let now = open(&client, &events, &made.id);
    assert_eq!(now.definition, made.definition);
    stop(&client, &events);
}

#[test]
fn a_suggestion_is_accepted_only_for_the_workflow_it_was_read_beside() {
    let (client, events) = started();
    let base = hello_on(&client, &events);
    let id = base.id.clone();
    let DeskEvent::ProposalWaiting {
        view: read,
        proposal,
    } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("tell"))],
    )
    else {
        panic!("waits");
    };
    // The workflow changes under the person's eyes. The suggestion still
    // fits it, so it goes on waiting.
    let changed = change(
        &client,
        &events,
        &id,
        vec![add(0, say("before", "Before it"))],
    );
    assert_ne!(changed.hash, read.hash);
    assert_eq!(changed.proposals.len(), 1);

    // Saying yes to what they read is not a yes to what it would do now.
    let accept = |seen| DeskCommand::AcceptProposal {
        id: id.clone(),
        proposal,
        seen,
        by: PersonAt::ThisComputer,
    };
    send(&client, accept(read.hash));
    let refused = refusal(next_desk(&events));
    assert_eq!(refused.asked, Asked::AcceptProposal);
    assert_eq!(
        refused.reasons,
        ["This workflow changed while you were reading. Look again."]
    );
    let now = open(&client, &events, &id);
    assert_eq!(now.definition, changed.definition, "nothing was changed");
    assert_eq!(now.proposals.len(), 1, "and it still waits");

    // Read beside the workflow as it is now, it is accepted. It puts its step
    // somewhere else than it did when it was first read, which is why.
    send(&client, accept(now.hash));
    let DeskEvent::ProposalSettled {
        view: accepted,
        outcome: Settled::Accepted,
        ..
    } = next_desk(&events)
    else {
        panic!("accepted");
    };
    assert_eq!(step_names(&accepted), ["before", "tell", "hello"]);
    stop(&client, &events);
}

#[test]
fn a_declined_suggestion_is_gone_and_nothing_changed() {
    let (client, events) = started();
    let base = hello_on(&client, &events);
    let id = base.id.clone();
    let DeskEvent::ProposalWaiting { proposal, .. } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("tell"))],
    ) else {
        panic!("waits");
    };
    send(
        &client,
        DeskCommand::DeclineProposal {
            id: id.clone(),
            proposal,
        },
    );
    let DeskEvent::ProposalSettled {
        view,
        outcome: Settled::Declined,
        ..
    } = next_desk(&events)
    else {
        panic!("declined");
    };
    assert_eq!(view.definition, base.definition);
    assert_eq!(view.proposals, Vec::new());
    assert_eq!(view.turn_on_words(), Vec::<String>::new());
    send(&client, DeskCommand::DeclineProposal { id, proposal });
    assert_eq!(refusal(next_desk(&events)).asked, Asked::DeclineProposal);
    stop(&client, &events);
}

#[test]
fn only_a_few_suggestions_wait_and_one_the_workflow_outgrows_is_taken_away() {
    let (client, events) = started();
    let base = hello_on(&client, &events);
    let id = base.id.clone();
    let mut waiting = Vec::new();
    for index in 0..MAX_PROPOSALS {
        let name = format!("tell-{index}");
        let DeskEvent::ProposalWaiting { proposal, view } = edit_as(
            &client,
            &events,
            &id,
            Proposer::Helper,
            vec![add(1, moves(&name))],
        ) else {
            panic!("waits");
        };
        assert_eq!(view.proposals.len(), index + 1);
        waiting.push(proposal);
    }
    let refused = refusal(edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("one-more"))],
    ));
    assert_eq!(refused.by, Proposer::Helper);
    assert!(refused.words().contains("already waiting"), "{refused:?}");
    assert_eq!(
        refused.fix.as_deref(),
        Some("Press Keep or Undo on one of the waiting suggestions first.")
    );

    // The person adds a step with the name the first suggestion wanted. That
    // suggestion no longer fits, so it is taken away and said to be.
    send(
        &client,
        DeskCommand::ApplyEdits {
            id,
            edits: vec![add(1, say("tell-0", "Mine"))],
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        },
    );
    let DeskEvent::Changed { view, .. } = next_desk(&events) else {
        panic!("the person's change is made");
    };
    assert_eq!(view.proposals.len(), MAX_PROPOSALS - 1);
    let DeskEvent::ProposalSettled {
        proposal,
        outcome: Settled::NoLongerFits { reason },
        view,
    } = next_desk(&events)
    else {
        panic!("the suggestion that no longer fits is settled");
    };
    assert_eq!(proposal, waiting[0]);
    assert!(
        reason.contains("already has a step with that name"),
        "{reason}"
    );
    assert_eq!(view.proposals.len(), MAX_PROPOSALS - 1);
    stop(&client, &events);
}

/// Everything a helper may ask about `id`. Each round adds a step with an
/// action the workflow did not use before and raises a limit further, so both
/// let the workflow do more whichever round it is.
fn helper_asks(id: &WorkflowId, round: &str) -> Vec<HelperRequest> {
    let mut limits = Limits::starter();
    limits.runs_per_day += if round == "first" { 10 } else { 20 };
    let new_step = if round == "first" {
        moves("tell-first")
    } else {
        act(
            "save-second",
            "note.save",
            &[("title", "Kept"), ("text", "Hello")],
        )
    };
    vec![
        HelperRequest::List,
        HelperRequest::Open { id: id.clone() },
        HelperRequest::ApplyEdits {
            id: id.clone(),
            edits: vec![rename(&format!("The helper's {round} name for it"))],
        },
        HelperRequest::ApplyEdits {
            id: id.clone(),
            edits: vec![Edit::SetNote {
                step: StepId::from("hello"),
                note: "The helper's note".into(),
            }],
        },
        HelperRequest::ApplyEdits {
            id: id.clone(),
            edits: vec![add(1, new_step)],
        },
        HelperRequest::ApplyEdits {
            id: id.clone(),
            edits: vec![Edit::SetLimits { limits }],
        },
        HelperRequest::CreateDraft {
            request_id: 5,
            title: "The helper's own".into(),
            description: String::new(),
            chat: None,
        },
    ]
}

/// By construction: [`HelperRequest`] has no kind for turning on. By test:
/// nothing a helper can send turns a workflow on, or changes what is in use.
#[test]
fn nothing_the_helper_can_send_turns_a_workflow_on_or_changes_what_is_in_use() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let ready = hello(&client, &events);
    let id = ready.id.clone();

    // On a workflow that was never turned on, the helper's changes are made,
    // the ones that let it do more included. It stays off all the same.
    for request in helper_asks(&id, "first") {
        send(&client, request.into_command());
        let event = next_desk(&events);
        assert!(
            !matches!(
                event,
                DeskEvent::TurnedOn { .. } | DeskEvent::ProposalWaiting { .. }
            ),
            "{event:?}"
        );
        if let DeskEvent::Created { view, by, .. } = &event {
            assert_eq!(*by, Proposer::Helper);
            assert!(!view.on, "what the helper makes is off");
            assert!(view.helper_built);
            assert!(!record_on_disk(dir.path(), &view.id).on);
        }
    }
    let seen = open(&client, &events, &id);
    assert!(!seen.on && seen.in_use.is_none());
    assert!(!record_on_disk(dir.path(), &id).on);
    assert_eq!(step_names(&seen), ["hello", "tell-first"]);
    assert_eq!(seen.proposals, Vec::new(), "nothing waited");
    assert!(
        seen.helper_built,
        "the screen can say the helper built parts of this"
    );

    // The person reads what it can do and turns it on.
    let DeskEvent::TurnedOn { view: on } = turn_on(&client, &events, &seen) else {
        panic!("the person turns it on");
    };
    assert!(!on.helper_built);
    // What the person made was kept before the helper changed it.
    let said: Vec<&str> = on
        .versions
        .iter()
        .map(|version| version.proposed_by.unwrap().words())
        .collect();
    assert_eq!(said, ["Sovra's helper", "you"]);
    let in_use = on.in_use.clone().unwrap();

    // From now on what is in use never moves for anything the helper sends,
    // and what would let the workflow do more waits for the person.
    let mut waiting = 0;
    for request in helper_asks(&id, "second") {
        send(&client, request.into_command());
        let event = next_desk(&events);
        assert!(!matches!(
            event,
            DeskEvent::TurnedOn { .. } | DeskEvent::TurnedOff { .. }
        ));
        waiting += usize::from(matches!(event, DeskEvent::ProposalWaiting { .. }));
    }
    assert_eq!(
        waiting, 3,
        "the name, the new step and the raised limit: it moves a file, so its words are read first"
    );
    let seen = open(&client, &events, &id);
    assert!(seen.on);
    assert_eq!(seen.in_use.as_ref(), Some(&in_use));
    assert_eq!(seen.proposals.len(), 3);
    assert_eq!(step_names(&seen), ["hello", "tell-first"]);
    assert_eq!(record_on_disk(dir.path(), &id).in_use, Some(in_use.clone()));
    // What is in use is still the text that was turned on.
    let kept =
        &artifact_on_disk(dir.path(), &id).versions[usize::try_from(in_use.version).unwrap()];
    assert_eq!(
        Definition::from_json(&kept.content).unwrap().hash(),
        in_use.hash
    );
    stop(&client, &events);
}

#[test]
fn the_helpers_changes_wait_only_while_a_workflow_is_on() {
    let (client, events) = started();
    send(
        &client,
        HelperRequest::CreateDraft {
            request_id: 8,
            title: "Morning note".into(),
            description: "Says good morning.".into(),
            chat: None,
        }
        .into_command(),
    );
    let DeskEvent::Created { view: made, .. } = next_desk(&events) else {
        panic!("the helper makes a draft");
    };
    let id = made.id.clone();
    assert!(made.helper_built && !made.on);

    // Every step of a new workflow lets it do something it could not do
    // before. None of them waits.
    let mut last = made;
    for (index, step) in [say("hello", "Good morning"), moves("tell")]
        .into_iter()
        .enumerate()
    {
        let DeskEvent::Changed {
            view,
            by: Proposer::Helper,
            widened,
            ..
        } = edit_as(
            &client,
            &events,
            &id,
            Proposer::Helper,
            vec![add(index, step)],
        )
        else {
            panic!("the helper's step is added at once");
        };
        assert_ne!(widened, Vec::new(), "and what it widens is still said");
        assert_eq!(view.proposals, Vec::new());
        last = view;
    }
    assert_eq!(step_names(&last), ["hello", "tell"]);
    assert!(last.helper_built);
    assert_eq!(last.turn_on_words(), [""; 0]);
    let last = change(&client, &events, &id, vec![every_day()]);

    // What the checked edits refuse is refused for the helper here too.
    let refused = refusal(edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(2, say("hello", "Again"))],
    ));
    assert_eq!(refused.kind, Some(RefusalKind::NameTaken));

    // On, it runs with nobody there, so the helper's changes wait.
    let DeskEvent::TurnedOn { view: on } = turn_on(&client, &events, &last) else {
        panic!("turned on");
    };
    assert!(!on.helper_built);
    let saves = |name: &str| {
        let step = act(
            name,
            "note.save",
            &[("title", "Morning"), ("text", "Hello")],
        );
        vec![add(2, step)]
    };
    let DeskEvent::ProposalWaiting { view, .. } =
        edit_as(&client, &events, &id, Proposer::Helper, saves("save"))
    else {
        panic!("it is on and moves a file: the change waits");
    };
    assert_eq!(view.definition, on.definition, "nothing was changed");
    send(
        &client,
        DeskCommand::TurnOff {
            id: id.clone(),
            by: PersonAt::ThisComputer,
        },
    );
    let DeskEvent::TurnedOff { view: off } = next_desk(&events) else {
        panic!("turned off");
    };
    assert!(!off.on && off.in_use.is_some() && !off.helper_built);
    // Off, nothing runs before the person presses Run or turns it on, and both
    // ask them about whatever is new to them then.
    let DeskEvent::Changed { view, .. } =
        edit_as(&client, &events, &id, Proposer::Helper, saves("other"))
    else {
        panic!("off: the change is made at once");
    };
    assert_eq!(view.new_to_agree, None, "a note stays in Sovra");
    // The same move once more counts as a new call under position tracking; another folder does too.
    let same = vec![add(3, moves("again"))];
    let DeskEvent::Changed { view, .. } = edit_as(&client, &events, &id, Proposer::Helper, same)
    else {
        panic!("made at once");
    };
    assert_eq!(
        view.new_to_agree.map(|new| new.sentences),
        Some(vec![
            "Move \"a.pdf\" from \"Invoices\" into \"Paid\", once more than before.".to_owned()
        ])
    );
    let further = act(
        "further",
        "files.move",
        &[
            ("file", "a.pdf"),
            ("from", "/home/sam/Invoices"),
            ("into", "/home/sam/Shared"),
        ],
    );
    let further = vec![add(4, further)];
    let DeskEvent::Changed { view, .. } = edit_as(&client, &events, &id, Proposer::Helper, further)
    else {
        panic!("this one too");
    };
    assert_eq!(view.new_to_agree.map(|new| new.sentences.len()), Some(2));
    stop(&client, &events);
}

// ---------------------------------------------------------------------------
// Nothing is lost
// ---------------------------------------------------------------------------

#[test]
fn every_change_is_on_disk_before_its_event_and_reads_back_with_the_same_hash() {
    let dir = tempfile::tempdir().unwrap();
    let live = dir.path().join("live");
    let store = DiskStore::at(&live);
    let (client, events) = started_on(&store);
    let made = create(&client, &events, "Say hello");
    let id = made.id.clone();
    let saved = Definition::from_json(&on_disk(&live, &id)).unwrap();
    assert_eq!(
        saved, made.definition,
        "a new workflow is saved before it is announced"
    );

    let edits = [
        vec![add(0, say("hello", "Hello"))],
        vec![Edit::SetNote {
            step: StepId::from("hello"),
            note: "Ask Sam".into(),
        }],
        vec![add(1, moves("tell")), rename("Say hello and tell me")],
    ];
    let mut last = made;
    for (round, edits) in edits.into_iter().enumerate() {
        let view = change(&client, &events, &id, edits);
        // The moment the event arrives, Sovra is "killed": the folder is
        // copied as it stands, before the runtime is asked for anything else.
        let frozen = dir.path().join(format!("frozen-{round}"));
        copy_folder(&live, &frozen);
        let text = on_disk(&frozen, &id);
        let back = Definition::from_json(&text).unwrap();
        assert_eq!(back, view.definition, "round {round}");
        assert_eq!(back.hash(), view.hash, "round {round}");

        // A new start on that folder has the change.
        let (again, again_events) = started_on(&DiskStore::at(&frozen));
        let reopened = open(&again, &again_events, &id);
        assert_eq!(reopened.definition, view.definition, "round {round}");
        assert_eq!(reopened.hash, view.hash);
        assert!(!reopened.can_undo, "undo is for one run");
        stop(&again, &again_events);
        last = view;
    }
    assert_eq!(step_names(&last), ["hello", "tell"]);
    assert_eq!(last.definition.editor.notes.len(), 1);
    stop(&client, &events);
}

#[test]
fn what_waits_and_what_is_on_are_there_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let ready = hello(&client, &events);
    let id = ready.id.clone();
    let DeskEvent::TurnedOn { view: on } = turn_on(&client, &events, &ready) else {
        panic!("turned on");
    };
    let DeskEvent::ProposalWaiting { proposal, .. } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("tell"))],
    ) else {
        panic!("waits");
    };
    stop(&client, &events);

    let (client, events) = started_on(&DiskStore::at(dir.path()));
    send(&client, DeskCommand::List);
    let DeskEvent::Listed { workflows } = next_desk(&events) else {
        panic!("listed");
    };
    assert_eq!(workflows.len(), 1);
    // A suggestion that waits is a mark of its own. The workflow itself is on
    // as it is, with nothing left to do.
    assert!(workflows[0].on && workflows[0].proposal_waiting);
    assert_eq!(workflows[0].next, None);
    let seen = open(&client, &events, &id);
    assert!(seen.on);
    assert_eq!(seen.in_use, on.in_use);
    assert_eq!(seen.proposals.len(), 1);
    assert_eq!(seen.proposals[0].id, proposal);
    assert_ne!(seen.proposals[0].widens, Vec::new());
    assert!(!seen.can_undo);
    send(&client, DeskCommand::Undo { id });
    assert_eq!(
        refusal(next_desk(&events)).reasons,
        ["There is nothing to undo."]
    );
    stop(&client, &events);
}

#[test]
fn a_change_that_cannot_be_saved_is_not_made_and_says_so_plainly() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let base = hello(&client, &events);
    let id = base.id.clone();
    let before = on_disk(dir.path(), &id);

    store.break_writes(true);
    let event = edit_as(
        &client,
        &events,
        &id,
        Proposer::Person,
        vec![rename("Never saved")],
    );
    assert_eq!(
        event,
        DeskEvent::Failed {
            id: Some(id.clone()),
            request_id: None,
            kind: DeskFailure::NotDone,
            message: "Sovra could not save this change, so it was not made. Try again.".into(),
        }
    );
    send(
        &client,
        DeskCommand::CreateDraft {
            request_id: 3,
            title: "Never made".into(),
            description: String::new(),
            by: Proposer::Person,
            chat: None,
        },
    );
    assert!(matches!(
        next_desk(&events),
        DeskEvent::Failed {
            request_id: Some(3),
            ..
        }
    ));
    store.break_writes(false);

    assert_eq!(on_disk(dir.path(), &id), before);
    let seen = open(&client, &events, &id);
    assert_eq!(seen.definition, base.definition);
    // It works again once the disk does, and undo still reaches the step
    // from before.
    let renamed = change(&client, &events, &id, vec![rename("Saved now")]);
    assert_eq!(renamed.definition.title, "Saved now");
    send(&client, DeskCommand::List);
    let DeskEvent::Listed { workflows } = next_desk(&events) else {
        panic!("listed");
    };
    assert_eq!(
        workflows.len(),
        1,
        "the workflow that could not be made is not listed"
    );
    stop(&client, &events);
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

#[test]
fn a_refused_change_leaves_the_saved_copy_byte_for_byte_and_gives_the_reason_and_the_fix() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let base = hello(&client, &events);
    let id = base.id.clone();
    let before = std::fs::read(DiskStore::artifact_path(dir.path(), id.as_str())).unwrap();
    let record_before =
        std::fs::read(DiskStore::record_path(dir.path(), DESK_RECORD, id.as_str())).unwrap();

    for by in [Proposer::Person, Proposer::Helper] {
        let event = edit_as(
            &client,
            &events,
            &id,
            by,
            vec![add(1, say("hello", "Again"))],
        );
        let DeskEvent::Refused {
            id: Some(about),
            request_id: None,
            refusal,
        } = event
        else {
            panic!("a name that is taken is refused");
        };
        assert_eq!(about, id);
        assert_eq!(refusal.by, by);
        assert_eq!(refusal.kind, Some(RefusalKind::NameTaken));
        assert_eq!(refusal.edit, Some(0));
        // The helper chose the name. The person never saw one.
        let (reason, fix) = match by {
            Proposer::Helper => (
                "This workflow already has a step with that name. Every step needs its own name.",
                Some("Call the new step something else, such as \"hello-2\"."),
            ),
            Proposer::Person => (
                "This workflow changed at the same moment, so this was not done. Try it again.",
                None,
            ),
        };
        assert_eq!(refusal.reasons, [reason]);
        assert_eq!(refusal.fix.as_deref(), fix);
        // A batch is all or nothing: the good edit beside the bad one is not made.
        let event = edit_as(
            &client,
            &events,
            &id,
            by,
            vec![
                rename("Half done"),
                Edit::RemoveStep {
                    step: StepId::from("nobody"),
                },
            ],
        );
        assert_eq!(refusal_of(&event).edit, Some(1));
    }
    assert_eq!(
        std::fs::read(DiskStore::artifact_path(dir.path(), id.as_str())).unwrap(),
        before
    );
    assert_eq!(
        std::fs::read(DiskStore::record_path(dir.path(), DESK_RECORD, id.as_str())).unwrap(),
        record_before
    );
    let seen = open(&client, &events, &id);
    assert_eq!(seen.definition, base.definition);
    assert!(seen.can_undo, "the refusals left the history alone");
    stop(&client, &events);
}

fn refusal_of(event: &DeskEvent) -> &DeskRefusal {
    match event {
        DeskEvent::Refused { refusal, .. } => refusal,
        other => panic!("refused: {other:?}"),
    }
}

#[test]
fn text_that_looks_like_a_key_is_refused_and_never_reaches_the_disk() {
    const SECRET: &str = "4f9a8b7c6d5e4f3a2b1c";
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let base = hello(&client, &events);
    let id = base.id.clone();
    let key = format!("sk-live-{SECRET}");

    let attempts = [
        vec![add(1, say("leak", &key))],
        vec![rename(&key)],
        vec![Edit::SetNote {
            step: StepId::from("hello"),
            note: key.clone(),
        }],
        vec![Edit::SetLabel {
            step: StepId::from("hello"),
            label: key.clone(),
        }],
    ];
    for by in [Proposer::Person, Proposer::Helper] {
        for edits in &attempts {
            let event = edit_as(&client, &events, &id, by, edits.clone());
            assert_eq!(
                refusal_of(&event).kind,
                Some(RefusalKind::SecretLooking),
                "{edits:?}"
            );
        }
    }
    // Nor as the name or the description of a new workflow.
    for (title, description) in [(key.as_str(), ""), ("Fine", key.as_str())] {
        send(
            &client,
            DeskCommand::CreateDraft {
                request_id: 9,
                title: title.into(),
                description: description.into(),
                by: Proposer::Helper,
                chat: None,
            },
        );
        let DeskEvent::Refused {
            id: None,
            request_id: Some(9),
            refusal,
        } = next_desk(&events)
        else {
            panic!("a workflow is not made with a key in it");
        };
        assert_eq!(refusal.asked, Asked::Create);
        assert_eq!(refusal.kind, Some(RefusalKind::SecretLooking));
    }
    stop(&client, &events);
    assert!(
        !everything_under(dir.path()).contains(SECRET),
        "the key was written somewhere"
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("artifacts"))
            .unwrap()
            .count(),
        1,
        "no workflow was made for the refused ones"
    );
}

// ---------------------------------------------------------------------------
// On, off and versions
// ---------------------------------------------------------------------------

#[test]
fn turning_on_keeps_a_version_that_says_who_changed_it_and_what_it_widened() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let made = create(&client, &events, "Say hello");
    let id = made.id.clone();

    // Not ready: it has no steps.
    let made = change(&client, &events, &made.id, vec![every_day()]);
    let refused = refusal(turn_on(&client, &events, &made));
    assert_eq!(refused.asked, Asked::TurnOn);
    assert_eq!(refused.reasons, made.turn_on_words());
    assert!(!record_on_disk(dir.path(), &id).on);

    let first = vec![add(0, say("hello", "Hello")), every_day()];
    let with_step = change(&client, &events, &id, first);
    let DeskEvent::Changed { view: ready, .. } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![rename("Greet")],
    ) else {
        panic!("renamed by the helper");
    };

    // The person turned it on while looking at an older workflow.
    let refused = refusal(turn_on(&client, &events, &with_step));
    assert_eq!(
        refused.reasons,
        ["This workflow has changed since you last looked at it. Look at it again first."]
    );

    let DeskEvent::TurnedOn { view: on } = turn_on(&client, &events, &ready) else {
        panic!("turned on");
    };
    assert!(on.on && !on.changes_not_in_use);
    let in_use = on.in_use.clone().unwrap();
    assert_eq!((in_use.hash, in_use.version), (ready.hash, 1));
    assert_eq!(in_use.by, PersonAt::ThisComputer);
    // The person's own workflow, kept before the helper renamed it, and the
    // one that was turned on.
    assert_eq!(on.versions.len(), 2);
    let mine = &on.versions[1];
    assert_eq!(mine.hash, Some(with_step.hash));
    assert_eq!(mine.why, Some(KeptWhy::BeforeHelper));
    assert_eq!(mine.proposed_by.unwrap().words(), "you");
    assert_ne!(mine.widened, Vec::<String>::new(), "its first step is new");
    let first = &on.versions[0];
    assert_eq!(first.hash, Some(ready.hash));
    assert_eq!(first.why, Some(KeptWhy::TurnedOn));
    assert_eq!(first.proposed_by.unwrap().words(), "Sovra's helper");
    assert_eq!(first.widened, Vec::<String>::new(), "a name does nothing");
    assert!(first.in_use && !mine.in_use);
    // The version in the artifact is the text that was turned on.
    let artifact = artifact_on_disk(dir.path(), &id);
    assert_eq!(artifact.versions.len(), 2);
    assert_eq!(artifact.versions[1].content, artifact.content);
    assert_eq!(artifact.title, "Greet");
    let record = record_on_disk(dir.path(), &id);
    assert!(record.on);
    assert_eq!(record.in_use, Some(in_use.clone()));

    // Turning on again as it is keeps no more versions.
    let DeskEvent::TurnedOn { view: again } = turn_on(&client, &events, &on) else {
        panic!("still on");
    };
    assert_eq!(again.versions.len(), 2);

    // A later change is not in use until the person turns it on.
    let wider = change(&client, &events, &id, vec![add(1, moves("tell"))]);
    assert!(wider.on && wider.changes_not_in_use);
    assert_eq!(
        wider.in_use.as_ref(),
        Some(&in_use),
        "the old version stays in use"
    );
    assert!(
        wider
            .widened_since_on
            .iter()
            .any(|w| w.kind == WideningKind::NewAction)
    );
    send(&client, DeskCommand::List);
    let DeskEvent::Listed { workflows } = next_desk(&events) else {
        panic!("listed");
    };
    assert!(workflows[0].on && workflows[0].changes_not_in_use);

    let DeskEvent::TurnedOn { view: on } = turn_on(&client, &events, &wider) else {
        panic!("the new version is turned on with the same command");
    };
    assert!(!on.changes_not_in_use);
    assert_eq!(on.widened_since_on, Vec::new());
    let now_in_use = on.in_use.clone().unwrap();
    assert_eq!((now_in_use.hash, now_in_use.version), (wider.hash, 2));
    assert_eq!(on.versions.len(), 3);
    let second = &on.versions[0];
    assert_eq!(second.version, 2);
    assert_eq!(second.proposed_by.unwrap().words(), "you");
    assert!(second.in_use && !on.versions[1].in_use);
    assert_eq!(second.widened.len(), wider.widened_since_on.len());

    // Turning off always works, and remembers what was last in use.
    send(
        &client,
        DeskCommand::TurnOff {
            id: id.clone(),
            by: PersonAt::ThisComputer,
        },
    );
    let DeskEvent::TurnedOff { view: off } = next_desk(&events) else {
        panic!("turned off");
    };
    assert!(!off.on && !off.changes_not_in_use);
    assert_eq!(off.in_use, Some(now_in_use));
    assert!(!record_on_disk(dir.path(), &id).on);
    send(
        &client,
        DeskCommand::TurnOff {
            id,
            by: PersonAt::ThisComputer,
        },
    );
    assert!(matches!(next_desk(&events), DeskEvent::TurnedOff { .. }));
    stop(&client, &events);
}

#[test]
fn a_kept_version_is_brought_back_as_the_working_copy_and_what_is_in_use_stays() {
    let (client, events) = started();
    let first = hello(&client, &events);
    let id = first.id.clone();
    let DeskEvent::TurnedOn { view: on } = turn_on(&client, &events, &first) else {
        panic!("turned on");
    };
    let in_use = on.in_use.clone();

    // Asking to keep what is already kept adds nothing.
    send(&client, DeskCommand::KeepVersion { id: id.clone() });
    let DeskEvent::Changed {
        view,
        change: ChangeKind::VersionKept { version: 0 },
        ..
    } = next_desk(&events)
    else {
        panic!("already kept as version 0");
    };
    assert_eq!(view.versions.len(), 1);

    let second = change(&client, &events, &id, vec![add(1, moves("tell"))]);
    send(&client, DeskCommand::KeepVersion { id: id.clone() });
    let DeskEvent::Changed {
        view,
        change: ChangeKind::VersionKept { version: 1 },
        ..
    } = next_desk(&events)
    else {
        panic!("kept as version 1");
    };
    assert_eq!(view.versions[0].why, Some(KeptWhy::Asked));
    assert_eq!(view.versions[0].proposed_by.unwrap().words(), "you");
    assert_eq!(
        view.definition, second.definition,
        "keeping changes nothing"
    );

    // A third state nobody asked to keep.
    let third = change(&client, &events, &id, vec![rename("Third")]);
    assert!(third.can_undo);

    send(
        &client,
        DeskCommand::RestoreVersion {
            id: id.clone(),
            version: 0,
        },
    );
    let DeskEvent::Changed {
        view: restored,
        change: ChangeKind::Restored { version: 0 },
        by: Proposer::Person,
        ..
    } = next_desk(&events)
    else {
        panic!("restored");
    };
    assert_eq!(restored.definition, first.definition);
    assert_eq!(restored.hash, first.hash);
    assert!(
        !restored.can_undo && !restored.can_redo,
        "the history starts again"
    );
    assert!(restored.on);
    assert_eq!(restored.in_use, in_use, "what is in use did not move");
    assert!(
        !restored.changes_not_in_use,
        "it is the version in use again"
    );
    // What was the working copy was kept first, so nothing is lost.
    assert_eq!(restored.versions.len(), 3);
    assert_eq!(restored.versions[0].why, Some(KeptWhy::BeforeRestore));

    // And it can be brought back, which is how a restore is undone.
    send(
        &client,
        DeskCommand::RestoreVersion {
            id: id.clone(),
            version: 2,
        },
    );
    let DeskEvent::Changed {
        view: back,
        change: ChangeKind::Restored { version: 2 },
        widened,
        ..
    } = next_desk(&events)
    else {
        panic!("restored again");
    };
    assert_eq!(back.definition, third.definition);
    assert_eq!(
        back.versions.len(),
        3,
        "the copy it replaced was already kept"
    );
    assert!(back.changes_not_in_use);
    assert_ne!(widened, Vec::new(), "it can do more than the first could");
    assert_eq!(back.in_use, in_use);

    send(&client, DeskCommand::RestoreVersion { id, version: 40 });
    assert_eq!(
        refusal(next_desk(&events)).reasons,
        ["That version is no longer here."]
    );
    stop(&client, &events);
}

// ---------------------------------------------------------------------------
// Deleting, and the Artifacts page
// ---------------------------------------------------------------------------

#[test]
fn what_is_done_on_a_phone_is_written_down_as_done_there() {
    let dir = tempfile::tempdir().unwrap();
    let (client, events) = started_on(&DiskStore::at(dir.path()));
    let phone = PersonAt::Phone {
        device: "Kitchen phone".into(),
    };
    let made = hello(&client, &events);
    let id = made.id.clone();

    // A change made on the phone is the person's, and names the phone.
    send(
        &client,
        DeskCommand::ApplyEdits {
            id: id.clone(),
            edits: vec![rename("Greet")],
            by: Proposer::Person,
            from: phone.clone(),
        },
    );
    assert!(matches!(next_desk(&events), DeskEvent::Changed { .. }));
    send(&client, DeskCommand::KeepVersion { id: id.clone() });
    let DeskEvent::Changed { view, .. } = next_desk(&events) else {
        panic!("kept");
    };
    assert_eq!(view.versions[0].proposed_by.unwrap().words(), "you");
    assert_eq!(view.versions[0].phones, ["Kitchen phone"]);

    // The helper's change to a workflow that has been on, with the person's yes
    // on the phone.
    assert!(matches!(
        turn_on(&client, &events, &view),
        DeskEvent::TurnedOn { .. }
    ));
    let DeskEvent::ProposalWaiting { proposal, view } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("tell"))],
    ) else {
        panic!("it waits");
    };
    send(
        &client,
        DeskCommand::AcceptProposal {
            id: id.clone(),
            proposal,
            seen: view.hash,
            by: phone.clone(),
        },
    );
    let DeskEvent::ProposalSettled {
        outcome: Settled::Accepted,
        view,
        ..
    } = next_desk(&events)
    else {
        panic!("the yes is taken");
    };
    // A yes to what waited is a yes to it starting by itself, so it is kept.
    assert!(view.on && !view.changes_not_in_use);
    assert_eq!(
        view.versions[0].proposed_by.unwrap().words(),
        "Sovra's helper"
    );
    assert_eq!(view.versions[0].phones, ["Kitchen phone"]);
    assert_eq!(view.in_use.unwrap().by, phone);
    let record = record_on_disk(dir.path(), &id);
    assert_eq!(record.deleted, None);

    // Deleted there: the record stays behind and says so.
    send(
        &client,
        DeskCommand::TurnOff {
            id: id.clone(),
            by: phone.clone(),
        },
    );
    assert!(matches!(next_desk(&events), DeskEvent::TurnedOff { .. }));
    send(
        &client,
        DeskCommand::Delete {
            id: id.clone(),
            by: phone.clone(),
        },
    );
    assert!(matches!(next_desk(&events), DeskEvent::Deleted { .. }));
    let deleted = record_on_disk(dir.path(), &id).deleted.unwrap();
    assert_eq!(deleted.by, Some(phone));
    assert!(deleted.at.0 > 0);
    stop(&client, &events);
}

#[test]
fn a_workflow_that_is_on_is_turned_off_before_it_is_deleted_from_either_page() {
    let (client, events) = started();
    let ready = hello(&client, &events);
    let id = ready.id.clone();
    assert!(matches!(
        turn_on(&client, &events, &ready),
        DeskEvent::TurnedOn { .. }
    ));

    send(
        &client,
        DeskCommand::Delete {
            id: id.clone(),
            by: PersonAt::ThisComputer,
        },
    );
    let refused = refusal(next_desk(&events));
    assert_eq!(refused.asked, Asked::Delete);
    assert_eq!(
        refused.words(),
        "This workflow is on, and a workflow that is on is not deleted. Turn it off first."
    );

    // The same rule when Delete is pressed on the Artifacts page.
    client
        .send(Command::Artifacts(ArtifactCommand::Delete {
            id: id.as_str().to_owned(),
        }))
        .unwrap();
    let mut told_desk = false;
    let mut told_artifacts = false;
    while !(told_desk && told_artifacts) {
        match recv(&events) {
            Event::WorkflowDesk(DeskEvent::Refused { refusal, .. }) => {
                assert_eq!(refusal.asked, Asked::Delete);
                told_desk = true;
            }
            Event::Artifacts(ArtifactEvent::Error(message)) => {
                assert!(message.contains("Turn it off first."), "{message}");
                told_artifacts = true;
            }
            Event::Artifacts(ArtifactEvent::Deleted { .. })
            | Event::WorkflowDesk(DeskEvent::Deleted { .. }) => {
                panic!("a workflow that is on was deleted")
            }
            _ => {}
        }
    }
    assert!(open(&client, &events, &id).on, "it is still there, and on");

    send(
        &client,
        DeskCommand::TurnOff {
            id: id.clone(),
            by: PersonAt::ThisComputer,
        },
    );
    assert!(matches!(next_desk(&events), DeskEvent::TurnedOff { .. }));
    client
        .send(Command::Artifacts(ArtifactCommand::Delete {
            id: id.as_str().to_owned(),
        }))
        .unwrap();
    assert_eq!(next_desk(&events), DeskEvent::Deleted { id });
    send(&client, DeskCommand::List);
    assert_eq!(next_desk(&events), DeskEvent::Listed { workflows: vec![] });
    client
        .send(Command::Artifacts(ArtifactCommand::Load))
        .unwrap();
    loop {
        if let ArtifactEvent::Loaded(artifacts) = next_artifact(&events) {
            assert_eq!(artifacts, Vec::new(), "it left Artifacts too");
            break;
        }
    }
    stop(&client, &events);
}

#[test]
fn a_workflow_is_in_artifacts_and_can_only_be_changed_through_the_desk() {
    let (client, events) = started();
    let made = hello(&client, &events);
    let id = made.id.clone();
    client
        .send(Command::Artifacts(ArtifactCommand::Load))
        .unwrap();
    let saved = loop {
        if let ArtifactEvent::Loaded(mut artifacts) = next_artifact(&events) {
            assert_eq!(artifacts.len(), 1);
            break artifacts.remove(0);
        }
    };
    assert_eq!(saved.id, id.as_str());
    assert_eq!(saved.kind, ArtifactKind::Workflow);
    assert_eq!(saved.title, "Say hello");
    assert_eq!(saved.language, "json");
    assert!(saved.kind.previews_as_source());
    assert_eq!(
        Definition::from_json(&saved.content).unwrap(),
        made.definition
    );
    assert_eq!(
        saved.versions,
        Vec::new(),
        "an edit does not make a version"
    );

    // Typing over it on the Artifacts page is refused.
    client
        .send(Command::Artifacts(ArtifactCommand::Edit {
            id: saved.id.clone(),
            title: "Mine now".into(),
            content: "{}".into(),
        }))
        .unwrap();
    assert_eq!(
        next_artifact(&events),
        ArtifactEvent::Error(
            "A workflow is changed on the Workflows page, where every change is checked first."
                .into()
        )
    );
    // And a finished workflow file is not taken from a chat or a tool.
    client
        .send(Command::Artifacts(ArtifactCommand::Save(ArtifactDraft {
            title: "Whole workflow".into(),
            kind: ArtifactKind::Workflow,
            language: "json".into(),
            content: saved.content,
            source: ArtifactSource::default(),
        })))
        .unwrap();
    let ArtifactEvent::Error(message) = next_artifact(&events) else {
        panic!("a whole workflow file is refused");
    };
    assert!(message.contains("one checked step at a time"), "{message}");

    let seen = open(&client, &events, &id);
    assert_eq!(seen.definition, made.definition);
    send(&client, DeskCommand::List);
    let DeskEvent::Listed { workflows } = next_desk(&events) else {
        panic!("listed");
    };
    assert_eq!(workflows.len(), 1);

    // Another kind of artifact is still deleted the way it always was.
    client
        .send(Command::Artifacts(ArtifactCommand::Save(ArtifactDraft {
            title: "A note".into(),
            kind: ArtifactKind::Note,
            language: String::new(),
            content: "Remember the milk".into(),
            source: ArtifactSource::default(),
        })))
        .unwrap();
    let ArtifactEvent::Saved(note) = next_artifact(&events) else {
        panic!("saved");
    };
    client
        .send(Command::Artifacts(ArtifactCommand::Delete {
            id: note.id.clone(),
        }))
        .unwrap();
    assert_eq!(
        next_artifact(&events),
        ArtifactEvent::Deleted { id: note.id }
    );
    stop(&client, &events);
}

// ---------------------------------------------------------------------------
// One at a time
// ---------------------------------------------------------------------------

#[test]
fn changes_sent_at_the_same_moment_are_made_one_after_the_other() {
    const EACH: usize = 12;
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let made = create(&client, &events, "Busy");
    let id = made.id.clone();

    let senders: Vec<_> = ["left", "right"]
        .into_iter()
        .map(|side| {
            let client = client.clone();
            let id = id.clone();
            std::thread::spawn(move || {
                for index in 0..EACH {
                    send(
                        &client,
                        DeskCommand::ApplyEdits {
                            id: id.clone(),
                            edits: vec![add(0, say(&format!("{side}-{index}"), "Hello"))],
                            by: Proposer::Person,
                            from: PersonAt::ThisComputer,
                        },
                    );
                }
            })
        })
        .collect();
    for sender in senders {
        sender.join().unwrap();
    }

    // Each change saw the one before it: the steps grow by exactly one each
    // time, and every earlier step is still there.
    let mut before: Vec<String> = Vec::new();
    for round in 1..=EACH * 2 {
        let DeskEvent::Changed { view, .. } = next_desk(&events) else {
            panic!("every change is made");
        };
        let now: Vec<String> = step_names(&view).into_iter().map(str::to_owned).collect();
        assert_eq!(now.len(), round);
        assert_eq!(
            now[1..],
            before[..],
            "round {round} built on the round before"
        );
        before = now;
    }
    for side in ["left", "right"] {
        // Each sender's own changes were made in the order it sent them.
        let own: Vec<&String> = before
            .iter()
            .rev()
            .filter(|name| name.starts_with(side))
            .collect();
        let sent: Vec<String> = (0..EACH).map(|index| format!("{side}-{index}")).collect();
        assert_eq!(own, sent.iter().collect::<Vec<_>>());
    }
    let saved = Definition::from_json(&on_disk(dir.path(), &id)).unwrap();
    assert_eq!(saved.steps.len(), EACH * 2);
    // All of them can be taken back, one at a time.
    for left in (0..EACH * 2).rev() {
        send(&client, DeskCommand::Undo { id: id.clone() });
        let DeskEvent::Changed { view, .. } = next_desk(&events) else {
            panic!("undone");
        };
        assert_eq!(view.definition.steps.len(), left);
    }
    stop(&client, &events);
}

#[test]
fn a_proposal_id_is_not_reused_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (client, events) = started_on(&DiskStore::at(dir.path()));
    let base = hello_on(&client, &events);
    let id = base.id.clone();
    let DeskEvent::ProposalWaiting {
        proposal: first, ..
    } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("tell"))],
    )
    else {
        panic!("waits");
    };
    send(
        &client,
        DeskCommand::DeclineProposal {
            id: id.clone(),
            proposal: first,
        },
    );
    assert!(matches!(
        next_desk(&events),
        DeskEvent::ProposalSettled { .. }
    ));
    stop(&client, &events);

    let (client, events) = started_on(&DiskStore::at(dir.path()));
    let DeskEvent::ProposalWaiting {
        proposal: second, ..
    } = edit_as(
        &client,
        &events,
        &id,
        Proposer::Helper,
        vec![add(1, moves("tell"))],
    )
    else {
        panic!("waits");
    };
    assert_ne!(
        first, second,
        "an old yes can never land on a new suggestion"
    );
    assert_eq!(first, ProposalId(0));
    stop(&client, &events);
}

// ---------------------------------------------------------------------------
// Finding where a picked folder really is
// ---------------------------------------------------------------------------

const OWN_FOLDER: &str = "Sovra keeps its own files there, so a workflow cannot use that folder.";

/// A file port that knows four folders. It carries out nothing.
struct FourFolders {
    /// Looking at "/slow" waits here until the test lets it go.
    slow: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl sovra_core::workflow_files::WorkflowFiles for FourFolders {
    fn carry_out(
        &self,
        _: &sovra_core::workflows::ActionCall,
        _: &sovra_core::workflow_files::CallWatch,
    ) -> sovra_core::workflows::ActionOutcome {
        sovra_core::workflows::ActionOutcome::DidNotHappen {
            reason: "This port only looks at folders.".to_owned(),
        }
    }

    fn look(
        &self,
        _: &sovra_core::workflows::Covered,
        _: &sovra_core::workflow_files::CallWatch,
    ) -> Option<sovra_core::workflows::FilesSeen> {
        None
    }

    fn already_happened(
        &self,
        _: &sovra_core::workflows::ActionCall,
    ) -> sovra_core::workflows::ActionOutcome {
        sovra_core::workflows::ActionOutcome::DidNotHappen {
            reason: "This port only looks at folders.".to_owned(),
        }
    }

    fn clear_away(&self, _: &sovra_core::workflows::ActionCall) {}

    fn real_folder(&self, location: &str) -> Result<String, String> {
        match location {
            "/home/sam/Invoices" => Ok(location.to_owned()),
            // A shortcut: the place itself is somewhere else.
            "/home/sam/Shortcut" => Ok("/mnt/disk/Invoices".to_owned()),
            "/sovra" => Err(OWN_FOLDER.to_owned()),
            "/slow" => {
                // Ends when the test lets go of the other end.
                let _ = self
                    .slow
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .recv();
                Ok(location.to_owned())
            }
            _ => Err(format!("There is no folder at \"{location}\".")),
        }
    }
}

/// The actions Sovra has, over a file port that knows four folders and carries out nothing.
pub(crate) fn with_the_built_in_actions() -> sovra_runtime::WorkflowServices {
    with_four_folders().0
}

fn with_four_folders() -> (sovra_runtime::WorkflowServices, std::sync::mpsc::Sender<()>) {
    use crate::workflows::support::{Disk, Life, Store};
    let (let_go, slow) = std::sync::mpsc::channel();
    let files: Arc<dyn sovra_core::workflow_files::WorkflowFiles> = Arc::new(FourFolders {
        slow: std::sync::Mutex::new(slow),
    });
    let store: Arc<dyn sovra_core::workflows::WorkflowStore> =
        Arc::new(Store::on(&Arc::new(Disk::default()), &Life::long()));
    let services = sovra_runtime::WorkflowServices::new(
        sovra_runtime::WorkflowStoreTaker::ready(store),
        sovra_runtime::WorkflowActions::BuiltIn { files },
    );
    (services, let_go)
}

/// A runtime that was handed a file port, as the app hands one over, and the
/// end that lets a slow look-up go.
fn started_with_folders() -> (Client, Events, std::sync::mpsc::Sender<()>) {
    let (workflows, let_go) = with_four_folders();
    let client = sovra_runtime::start_with_services(
        "9.9.9",
        sovra_core::AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            workflows: Some(workflows),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let events = client.events();
    wait_ready(&events);
    (client, events, let_go)
}

/// Asks where a picked folder really is, and gives back the answer.
fn resolve(
    client: &Client,
    events: &Events,
    request_id: u64,
    location: &str,
) -> Result<String, String> {
    send(
        client,
        DeskCommand::ResolveFolder {
            request_id,
            location: location.to_owned(),
        },
    );
    match next_desk(events) {
        DeskEvent::FolderResolved {
            request_id: answered,
            folder,
        } => {
            assert_eq!(
                answered, request_id,
                "the answer carries the request's number"
            );
            folder
        }
        other => panic!("the folder is answered for: {other:?}"),
    }
}

#[test]
fn a_picked_folder_is_answered_with_where_it_really_is_or_why_it_cannot_be_used() {
    let (client, events, _let_go) = started_with_folders();

    // An ordinary folder is where it was picked.
    assert_eq!(
        resolve(&client, &events, 1, "/home/sam/Invoices"),
        Ok("/home/sam/Invoices".to_owned())
    );
    // One reached through a shortcut comes back as the place itself.
    assert_eq!(
        resolve(&client, &events, 2, "/home/sam/Shortcut"),
        Ok("/mnt/disk/Invoices".to_owned())
    );
    // Sovra's own folder and one that is not there are refused in the file
    // port's own words.
    assert_eq!(
        resolve(&client, &events, 3, "/sovra"),
        Err(OWN_FOLDER.to_owned())
    );
    assert_eq!(
        resolve(&client, &events, 4, "/home/sam/Gone"),
        Err("There is no folder at \"/home/sam/Gone\".".to_owned())
    );
    // A location far too long to be one is not looked at.
    assert_eq!(
        resolve(&client, &events, 5, &format!("/{}", "n".repeat(5_000))),
        Err("That folder's location is too long for Sovra to keep.".to_owned())
    );

    // Looking a folder up made, changed and listed no workflow.
    send(&client, DeskCommand::List);
    let DeskEvent::Listed { workflows } = next_desk(&events) else {
        panic!("listed");
    };
    assert_eq!(workflows, Vec::new());
    stop(&client, &events);
}

#[test]
fn a_folder_that_is_not_found_in_time_is_said_so_and_holds_nothing_up() {
    let (client, events, let_go) = started_with_folders();
    send(
        &client,
        DeskCommand::ResolveFolder {
            request_id: 1,
            location: "/slow".into(),
        },
    );
    // The desk answers everything else while that disk is silent.
    assert_eq!(
        resolve(&client, &events, 2, "/home/sam/Invoices"),
        Ok("/home/sam/Invoices".to_owned())
    );
    let made = create(&client, &events, "Made meanwhile");
    assert_eq!(made.definition.title, "Made meanwhile");

    // The slow one is given up on, in plain words, under its own number.
    let DeskEvent::FolderResolved { request_id, folder } = next_desk(&events) else {
        panic!("the slow folder is answered for");
    };
    assert_eq!(request_id, 1);
    assert_eq!(
        folder,
        Err(
            "Sovra could not find that folder in time. It may be on a disk that is slow or \
             not connected. Try again."
                .to_owned()
        )
    );
    drop(let_go);
    stop(&client, &events);
}

#[test]
fn a_copy_of_sovra_with_nothing_to_look_at_folders_with_says_so() {
    let (client, events) = started();
    assert_eq!(
        resolve(&client, &events, 9, "/home/sam/Invoices"),
        Err("This copy of Sovra cannot look at folders.".to_owned())
    );
    stop(&client, &events);
}

// ---------------------------------------------------------------------------
// Putting a workflow to use
// ---------------------------------------------------------------------------

fn put_to_use(view: &WorkflowView, agreed: bool, chat: Option<&str>) -> DeskCommand {
    DeskCommand::PutToUse {
        id: view.id.clone(),
        seen: view.hash,
        agreed,
        chat: chat.map(str::to_owned),
        by: PersonAt::ThisComputer,
    }
}

/// Turns on exactly this view, with no yes to anything.
fn turn_on_unasked(client: &Client, events: &Events, view: &WorkflowView) -> DeskEvent {
    send(
        client,
        DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: PersonAt::ThisComputer,
            agreed: false,
        },
    );
    next_desk(events)
}

#[test]
fn a_try_is_noted_and_nothing_waits_for_one() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStore::at(dir.path());
    let (client, events) = started_on(&store);
    let ready = hello(&client, &events);
    let id = ready.id.clone();
    assert_eq!(ready.turn_on_words(), [""; 0]);

    let tried = try_it(&client, &events, &ready).expect("the try is noted");
    let noted = tried.tried.clone().expect("the try is in the view");
    assert!(noted.worked && noted.hash == ready.hash && noted.problem.is_none());
    assert_eq!(record_on_disk(dir.path(), &id).tried, Some(noted));
    // Changed since: the try says nothing about what it is now, also when the
    // change is taken back.
    let changed = change(&client, &events, &id, vec![rename("Greet")]);
    assert_eq!(changed.tried, None);
    send(&client, DeskCommand::Undo { id });
    let DeskEvent::Changed { view: back, .. } = next_desk(&events) else {
        panic!("undone");
    };
    assert_eq!((back.hash, back.tried.clone()), (ready.hash, None));
    assert!(matches!(
        turn_on_unasked(&client, &events, &back),
        DeskEvent::TurnedOn { .. }
    ));
    stop(&client, &events);
}

/// The switch asks once about what is new, in the same words as **Run**, and a
/// workflow that is run by hand has no switch.
#[test]
fn a_workflow_is_turned_on_once_the_person_said_yes_to_what_it_does() {
    let dir = tempfile::tempdir().unwrap();
    let (client, events) = started_on(&DiskStore::at(dir.path()));
    let made = create(&client, &events, "Move them");
    let by_hand = change(&client, &events, &made.id, vec![add(0, moves("move"))]);
    let refused = refusal(turn_on(&client, &events, &by_hand));
    assert_eq!(
        refused.reasons,
        [sovra_core::workflow_desk::RUNS_WHEN_PRESSED]
    );

    let timed = change(&client, &events, &made.id, vec![every_day()]);
    let refused = refusal(turn_on_unasked(&client, &events, &timed));
    assert_eq!(
        (refused.asked, refused.by),
        (Asked::TurnOn, Proposer::Person)
    );
    let new = refused.new_to_agree.expect("it says what is new");
    assert_eq!(Some(&new), timed.new_to_agree.as_ref());
    assert!(new.first);
    let record = record_on_disk(dir.path(), &made.id);
    assert!(!record.on && record.in_use.is_none(), "nothing was done");

    let DeskEvent::TurnedOn { view: on } = turn_on(&client, &events, &timed) else {
        panic!("the person said yes");
    };
    assert!(on.on && on.new_to_agree.is_none());
    stop(&client, &events);
}

/// **Make it live**: a change with something new in it waits for one press, and
/// what runs until then is what was agreed to.
#[test]
fn a_change_with_something_new_in_it_waits_to_be_made_live() {
    let dir = tempfile::tempdir().unwrap();
    let (client, events) = started_on(&DiskStore::at(dir.path()));
    let on = hello_on(&client, &events);
    let since = record_on_disk(dir.path(), &on.id).starts_since();
    let wider = change(&client, &events, &on.id, vec![add(1, moves("move"))]);
    assert!(wider.waits_to_go_live);

    send(&client, put_to_use(&wider, false, None));
    let refused = refusal(next_desk(&events));
    assert_eq!(refused.asked, Asked::PutToUse);
    let new = refused.new_to_agree.expect("it says what is new");
    assert!(!new.first && new.goes_live);
    let record = record_on_disk(dir.path(), &on.id);
    assert_eq!(record.in_use, on.in_use, "nothing was done");

    send(&client, put_to_use(&wider, true, None));
    let DeskEvent::PutToUse { view: live } = next_desk(&events) else {
        panic!("the person said yes");
    };
    assert!(live.on && !live.waits_to_go_live && !live.changes_not_in_use);
    assert_eq!(live.in_use.as_ref().map(|now| now.hash), Some(wider.hash));
    let record = record_on_disk(dir.path(), &on.id);
    assert_eq!(record.starts_since(), since, "its times did not move");
    // The version is kept once, with that yes.
    assert_eq!(live.versions.len(), 2);
    stop(&client, &events);
}

/// It is put to use as the person sees it or not at all, and where they did it
/// is where it talks from then on.
#[test]
fn a_workflow_is_put_to_use_as_it_was_seen_and_remembers_the_chat() {
    let dir = tempfile::tempdir().unwrap();
    let (client, events) = started_on(&DiskStore::at(dir.path()));
    let made = create(&client, &events, "Say hello");
    send(&client, put_to_use(&made, true, Some("chat-7")));
    let refused = refusal(next_desk(&events));
    assert_eq!(refused.reasons, made.turn_on_words(), "it has no steps");

    let ready = change(&client, &events, &made.id, vec![add(0, say("hello", "Hi"))]);
    let newer = change(&client, &events, &made.id, vec![rename("Greet")]);
    send(&client, put_to_use(&ready, true, Some("chat-7")));
    let refused = refusal(next_desk(&events));
    assert_eq!(refused.reasons.len(), 1);
    assert!(refused.reasons[0].contains("has changed since you last looked"));
    let record = record_on_disk(dir.path(), &made.id);
    assert_eq!((record.in_use, record.home_chat), (None, None));

    send(&client, put_to_use(&newer, false, Some("chat-7")));
    let DeskEvent::PutToUse { view } = next_desk(&events) else {
        panic!("nothing in it is new to the person");
    };
    assert!(!view.on && view.put_to_use() && view.turned_off.is_none());
    assert_eq!(view.home_chat.as_deref(), Some("chat-7"));
    // Once more, from nowhere in particular: nothing moves. Its shortcut may be
    // written down only after the first answer, so that is not compared.
    let kept = || {
        let record = record_on_disk(dir.path(), &made.id);
        (record.in_use, record.home_chat, record.notes)
    };
    let before = kept();
    send(&client, put_to_use(&newer, false, None));
    assert!(matches!(next_desk(&events), DeskEvent::PutToUse { .. }));
    assert_eq!(kept(), before);
    stop(&client, &events);
}

#[test]
fn a_copy_of_sovra_with_nothing_that_runs_workflows_still_keeps_them() {
    let client = sovra_runtime::start("9.9.9").expect("runtime starts");
    let events = client.events();
    wait_ready(&events);
    let ready = hello(&client, &events);
    assert_eq!(ready.turn_on_words(), [""; 0]);
    assert_eq!(try_it(&client, &events, &ready), None);
    assert!(matches!(
        turn_on(&client, &events, &ready),
        DeskEvent::TurnedOn { .. }
    ));
    stop(&client, &events);
}
