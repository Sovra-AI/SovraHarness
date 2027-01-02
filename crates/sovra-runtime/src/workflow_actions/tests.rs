//! The runner against the real inbox, the real owner of saved chats and the
//! real artifact library, each over a store kept in memory as this crate's
//! other tests keep theirs. The file actions are tested against real folders
//! in `sovra-files`, which this crate may not depend on: here a stand-in
//! behind the same port shows that each file action reaches the port, that
//! its answer comes back unchanged, and what a deadline makes of a worker
//! that is still going.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use sovra_core::artifacts::{ArtifactCommand, ArtifactEvent};
use sovra_core::group::ContentHash;
use sovra_core::notifications::{
    Inbox, NotificationCommand, NotificationEvent, NotificationKind, Priority, workflow_notice_key,
};
use sovra_core::workflow_chat::{
    is_workflow_chat, is_workflow_line, said_line_id, workflow_chat_thread,
};
use sovra_core::workflows::{
    AiAsk, EffectClass, FileSeen, Occurrence, PersonSaid, StepId, builtin_actions, runner_gaps,
};
use sovra_core::{
    ChatMessage, ChatThread, ConversationKind, Episode, EpisodeId, Event, FactId, MemoryCandidate,
    MemoryClaim, MemoryError, MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPolicy,
    MemoryStore, MessageRole, NewEpisode, NewFact, RecallQuery, RecalledFact,
};

use super::*;
use crate::chat_history::ChatHistoryRuntime;
use crate::notifications::NotificationsRuntime;

// ---- a store in memory ----------------------------------------------------

/// What a test asks the store to do wrong.
#[derive(Default)]
struct Trouble {
    chat_reads_fail: AtomicBool,
    chat_writes_fail: AtomicBool,
    artifact_reads_fail: AtomicBool,
    artifact_writes_fail: AtomicBool,
    /// The write is made, and the answer that it was is lost.
    answers_are_lost: AtomicBool,
    /// A write never comes back.
    writes_never_return: AtomicBool,
}

/// Saved chats and saved work, kept in memory.
#[derive(Default)]
struct Shelf {
    chats: Mutex<BTreeMap<String, ChatThread>>,
    artifacts: Mutex<BTreeMap<String, Artifact>>,
    /// Soft-deleted artifacts: taken off the list, never destroyed.
    removed: Mutex<BTreeMap<String, Artifact>>,
    trouble: Trouble,
}

fn unused<T>() -> Result<T, MemoryError> {
    Err(MemoryError::Backend("unused in this test".into()))
}

fn failed<T>() -> Result<T, MemoryError> {
    Err(MemoryError::Backend("the disk is busy".into()))
}

impl Shelf {
    async fn write(&self, fails: &AtomicBool, write: impl FnOnce()) -> Result<(), MemoryError> {
        if self.trouble.writes_never_return.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if fails.load(Ordering::SeqCst) {
            return failed();
        }
        write();
        if self.trouble.answers_are_lost.load(Ordering::SeqCst) {
            return failed();
        }
        Ok(())
    }

    fn thread(&self, workflow: &str) -> Option<ChatThread> {
        let id = workflow_chat_id(&WorkflowId::from(workflow));
        self.chats.lock().unwrap().get(&id).cloned()
    }

    fn notes(&self) -> Vec<Artifact> {
        self.artifacts.lock().unwrap().values().cloned().collect()
    }
}

#[async_trait]
impl MemoryStore for Shelf {
    async fn save_chat_thread(&self, thread: &ChatThread) -> Result<(), MemoryError> {
        self.write(&self.trouble.chat_writes_fail, || {
            self.chats
                .lock()
                .unwrap()
                .insert(thread.id.clone(), thread.clone());
        })
        .await
    }
    async fn list_chat_threads(&self, _: usize) -> Result<Vec<ChatThread>, MemoryError> {
        if self.trouble.chat_reads_fail.load(Ordering::SeqCst) {
            return failed();
        }
        // A deleted chat stays in the store and is never listed.
        let chats = self.chats.lock().unwrap();
        Ok(chats
            .values()
            .filter(|thread| thread.is_active())
            .cloned()
            .collect())
    }
    async fn delete_chat_thread(&self, id: &str, at: Timestamp) -> Result<(), MemoryError> {
        self.write(&self.trouble.chat_writes_fail, || {
            if let Some(thread) = self.chats.lock().unwrap().get_mut(id) {
                thread.deleted_at = Some(at);
            }
        })
        .await
    }
    async fn list_artifacts(&self) -> Result<Vec<Artifact>, MemoryError> {
        if self.trouble.artifact_reads_fail.load(Ordering::SeqCst) {
            return failed();
        }
        Ok(self.notes())
    }
    async fn save_artifact(&self, artifact: &Artifact) -> Result<(), MemoryError> {
        self.write(&self.trouble.artifact_writes_fail, || {
            self.artifacts
                .lock()
                .unwrap()
                .insert(artifact.id.clone(), artifact.clone());
        })
        .await
    }
    async fn delete_artifact(&self, id: &str, _: Timestamp) -> Result<(), MemoryError> {
        self.write(&self.trouble.artifact_writes_fail, || {
            if let Some(gone) = self.artifacts.lock().unwrap().remove(id) {
                self.removed.lock().unwrap().insert(id.to_owned(), gone);
            }
        })
        .await
    }
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        unused()
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        unused()
    }
    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        unused()
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        unused()
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        unused()
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        unused()
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        unused()
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        unused()
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        unused()
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        unused()
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        unused()
    }
    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        unused()
    }
}

// ---- a stand-in for the files port ----------------------------------------

/// What the worker saw of the shared watch once it was let go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SeenByWorker {
    told_to_stop: bool,
    may_begin: bool,
}

/// Stands where the adapter over local disks stands. It touches no disk.
#[derive(Default)]
struct StandInFiles {
    carried_out: Mutex<Vec<ActionCall>>,
    asked: Mutex<Vec<ActionCall>>,
    /// The actions it was to clear up after.
    cleared: Mutex<Vec<String>>,
    /// The steps whose files it was asked to look at.
    looked_at: Mutex<Vec<Covered>>,
    answer: Mutex<Option<ActionOutcome>>,
    /// The worker waits here, as on a disk that does not answer.
    waits_for: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    /// The worker begins to change something before it waits.
    begins_first: AtomicBool,
    falls_over: AtomicBool,
    seen: Mutex<Option<SeenByWorker>>,
}

impl StandInFiles {
    fn answers(&self, outcome: ActionOutcome) {
        *self.answer.lock().unwrap() = Some(outcome);
    }

    /// Makes the next call wait until the sender this gives back is used.
    fn blocks(&self) -> std::sync::mpsc::Sender<()> {
        let (let_go, waits) = std::sync::mpsc::channel();
        *self.waits_for.lock().unwrap() = Some(waits);
        let_go
    }

    /// Waits, when a test said so, and then notes what the watch says.
    fn wait_if_told(&self, watch: &CallWatch) {
        let waits = self.waits_for.lock().unwrap().take();
        if let Some(waits) = waits {
            let _ = waits.recv();
            *self.seen.lock().unwrap() = Some(SeenByWorker {
                told_to_stop: watch.stopped(),
                may_begin: watch.begin_changes(),
            });
        }
    }

    fn answer(&self) -> ActionOutcome {
        self.answer
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(ActionOutcome::Happened { result: nothing() })
    }
}

impl WorkflowFiles for StandInFiles {
    fn carry_out(&self, call: &ActionCall, watch: &CallWatch) -> ActionOutcome {
        self.carried_out.lock().unwrap().push(call.clone());
        assert!(
            !self.falls_over.load(Ordering::SeqCst),
            "the worker fell over"
        );
        if self.begins_first.load(Ordering::SeqCst) {
            assert!(watch.begin_changes());
        }
        self.wait_if_told(watch);
        self.answer()
    }

    fn look(&self, covers: &Covered, watch: &CallWatch) -> Option<FilesSeen> {
        self.looked_at.lock().unwrap().push(covers.clone());
        assert!(
            !self.falls_over.load(Ordering::SeqCst),
            "the worker fell over"
        );
        self.wait_if_told(watch);
        Some(found("the invoice"))
    }

    fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        self.asked.lock().unwrap().push(call.clone());
        self.answer()
    }

    fn clear_away(&self, call: &ActionCall) {
        assert!(
            !self.falls_over.load(Ordering::SeqCst),
            "the worker fell over"
        );
        self.cleared.lock().unwrap().push(call.action.to_string());
    }

    fn real_folder(&self, location: &str) -> Result<String, String> {
        Ok(location.to_owned())
    }
}

// ---- the bench ------------------------------------------------------------

/// Everything a runner needs, real, and the runner over it.
struct Bench {
    _scratch: tempfile::TempDir,
    shelf: Arc<Shelf>,
    /// Everything the window would have been sent.
    window: Receiver<Event>,
    /// Held so the inbox keeps running: it stops when nothing can reach it.
    _tap: Sender<Event>,
    inbox: NotificationsRuntime,
    chats: ChatHistoryRuntime,
    notes: ArtifactRuntime,
    files: Arc<StandInFiles>,
    ai: Arc<StandInAi>,
    runner: BuiltinActionRunner,
}

/// Says what a test told it to say, and keeps what it was asked.
struct StandInAi {
    says: Mutex<Result<ask_ai::Said, String>>,
    asked: Mutex<Vec<(String, String, AiAnswers)>>,
    /// What it was last told that the person said.
    theirs: Mutex<Vec<PersonSaid>>,
    never_answers: AtomicBool,
}

impl StandInAi {
    fn says(&self, answer: &str) {
        self.says_after_reading(answer, false);
    }

    fn says_after_reading(&self, answer: &str, cut: bool) {
        *self.says.lock().unwrap() = Ok(ask_ai::Said {
            answer: answer.to_owned(),
            cut,
        });
    }
}

#[async_trait]
impl QuestionsToAi for StandInAi {
    async fn ask(&self, ask: AiAsk<'_>) -> Result<ask_ai::Said, String> {
        self.asked.lock().unwrap().push((
            ask.question.to_owned(),
            ask.text.to_owned(),
            ask.answers,
        ));
        *self.theirs.lock().unwrap() = ask.said.to_vec();
        if self.never_answers.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.says.lock().unwrap().clone()
    }
}

impl Bench {
    fn new() -> Self {
        Self::over(Arc::new(Shelf::default()), true)
    }

    fn over(shelf: Arc<Shelf>, with_store: bool) -> Self {
        let scratch = tempfile::tempdir().expect("a scratch folder");
        let handle = tokio::runtime::Handle::current();
        let (to_window, window) = async_channel::unbounded();
        let (inbox, tap) = NotificationsRuntime::start(
            Some(scratch.path().join("notifications")),
            to_window.clone(),
            &handle,
            crate::projects::ProjectGate::default(),
        );
        let store = with_store.then(|| shelf.clone() as Arc<dyn MemoryStore>);
        let chats = ChatHistoryRuntime::start(store.clone(), to_window.clone(), &handle);
        let notes = ArtifactRuntime::new(store, to_window, scratch.path().join("views"), None);
        let files = Arc::new(StandInFiles::default());
        let ai = Arc::new(StandInAi {
            // Words, and a yes: right for either kind of question.
            says: Mutex::new(Ok(ask_ai::Said {
                answer: "Yes.".to_owned(),
                cut: false,
            })),
            asked: Mutex::default(),
            theirs: Mutex::default(),
            never_answers: AtomicBool::new(false),
        });
        let runner = BuiltinActionRunner::new(
            inbox.poster(),
            WorkflowTalk::in_own_chats(chats.lines()),
            notes.clone(),
            files.clone(),
        )
        .with_ai(ai.clone())
        .with_titles(|workflow| {
            (workflow.as_str() == "tidy-invoices").then(|| "Tidy invoices".to_owned())
        });
        Self {
            _scratch: scratch,
            shelf,
            window,
            _tap: tap,
            inbox,
            chats,
            notes,
            files,
            ai,
            runner,
        }
    }

    fn inbox(&self) -> Inbox {
        self.inbox.reader().borrow().clone()
    }

    /// Everything sent to the window since the last look.
    fn sent_to_window(&self) -> Vec<Event> {
        let mut sent = Vec::new();
        while let Ok(event) = self.window.try_recv() {
            sent.push(event);
        }
        sent
    }
}

fn key(number: u8) -> RepeatKey {
    RepeatKey(ContentHash([number; 32]))
}

fn words(value: &str) -> Value {
    Value::text(value)
}

/// One call of `action` by the run `run` of the workflow "tidy-invoices",
/// with plenty of time.
fn call_by(run: &str, action: BuiltinAction, number: u8, given: &[(&str, Value)]) -> ActionCall {
    let inputs: BTreeMap<String, Value> = given
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect();
    ActionCall {
        run: RunId::from(run),
        workflow: WorkflowId::from("tidy-invoices"),
        action: action.action_name(),
        connection: None,
        class: action.spec().facts().class_of_call(&inputs),
        inputs,
        key: key(number),
        deadline: Timestamp(crate::now().0 + 30_000),
        leaves_computer: false,
        trial: false,
        asked_about: None,
        chat: None,
        said: Vec::new(),
    }
}

/// The same call, as a trial run would make it.
fn tried(mut call: ActionCall) -> ActionCall {
    call.trial = true;
    call
}

fn call(action: BuiltinAction, number: u8, given: &[(&str, Value)]) -> ActionCall {
    call_by("run-1", action, number, given)
}

/// The same call with only `milliseconds` left.
fn within(mut call: ActionCall, milliseconds: i64) -> ActionCall {
    call.deadline = Timestamp(crate::now().0 + milliseconds);
    call
}

fn notify(number: u8, title: &str, text: &str) -> ActionCall {
    call(
        BuiltinAction::NotifyShow,
        number,
        &[("title", words(title)), ("text", words(text))],
    )
}

fn say(number: u8, text: &str) -> ActionCall {
    call(BuiltinAction::ChatSay, number, &[("text", words(text))])
}

fn save_note(number: u8, title: &str, text: &str) -> ActionCall {
    call(
        BuiltinAction::NoteSave,
        number,
        &[("title", words(title)), ("text", words(text))],
    )
}

fn remove_note(run: &str, number: u8, note: &str) -> ActionCall {
    call_by(
        run,
        BuiltinAction::NoteRemove,
        number,
        &[("note", words(note))],
    )
}

/// A sample call of each file action. The folders are never opened here.
fn file_calls() -> Vec<ActionCall> {
    let folder = if cfg!(windows) {
        "C:\\Users\\Sam\\Inbox"
    } else {
        "/home/sam/Inbox"
    };
    vec![
        call(BuiltinAction::FilesList, 20, &[("folder", words(folder))]),
        call(
            BuiltinAction::FilesReadText,
            21,
            &[("file", words("a.txt")), ("folder", words(folder))],
        ),
        call(
            BuiltinAction::FilesCopy,
            22,
            &[
                ("file", words("a.pdf")),
                ("from", words(folder)),
                ("into", words(folder)),
                ("name", words("b.pdf")),
            ],
        ),
        call(
            BuiltinAction::FilesRemoveCopy,
            23,
            &[
                ("file", words("b.pdf")),
                ("folder", words(folder)),
                ("fingerprint", words("b3-0-00")),
            ],
        ),
        call(
            BuiltinAction::FilesMove,
            24,
            &[
                ("file", words("a.pdf")),
                ("from", words(folder)),
                ("into", words(folder)),
            ],
        ),
        call(
            BuiltinAction::FilesMoveBack,
            25,
            &[
                ("file", words("a.pdf")),
                ("out_of", words(folder)),
                ("back_into", words(folder)),
                ("fingerprint", words("b3-0-00")),
            ],
        ),
        call(
            BuiltinAction::FilesMakeFolder,
            26,
            &[("name", words("2026")), ("folder", words(folder))],
        ),
    ]
}

/// A sample question to the AI of each kind.
fn ai_calls() -> [ActionCall; 2] {
    [(BuiltinAction::AiAnswer, 30), (BuiltinAction::AiYesNo, 31)].map(|(action, number)| {
        let mut asks = call(
            action,
            number,
            &[
                ("question", words("Is anything due this week?")),
                ("text", words("Rent, on Monday")),
            ],
        );
        asks.leaves_computer = true;
        asks
    })
}

/// The sample move, with only `milliseconds` left.
fn a_move_within(milliseconds: i64) -> ActionCall {
    within(file_calls().remove(4), milliseconds)
}

fn happened(outcome: ActionOutcome) -> Value {
    match outcome {
        ActionOutcome::Happened { result } => result,
        other => panic!("expected it to happen, got {other:?}"),
    }
}

fn did_not_happen_because(outcome: ActionOutcome) -> String {
    match outcome {
        ActionOutcome::DidNotHappen { reason } => reason,
        other => panic!("expected it not to happen, got {other:?}"),
    }
}

fn cannot_tell_because(outcome: ActionOutcome) -> String {
    match outcome {
        ActionOutcome::CannotTell { reason } => reason,
        other => panic!("expected nobody to be able to tell, got {other:?}"),
    }
}

fn note_of(result: &Value) -> String {
    match result.at(&["note".to_owned()]) {
        Some(Value::Text(note)) => note.clone(),
        other => panic!("expected the note's name, got {other:?}"),
    }
}

fn a_note_of_the_persons_own(title: &str) -> ArtifactDraft {
    ArtifactDraft {
        title: title.to_owned(),
        kind: ArtifactKind::Note,
        language: String::new(),
        content: "mine".to_owned(),
        source: ArtifactSource::default(),
    }
}

// ---- the catalogue ---------------------------------------------------------

#[tokio::test]
async fn the_runner_carries_out_exactly_what_the_catalogue_describes() {
    let bench = Bench::new();
    let offered: Vec<String> = bench
        .runner
        .actions()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        offered,
        [
            "notify.show",
            "chat.say",
            "note.save",
            "note.remove",
            "files.list",
            "files.read_text",
            "files.copy",
            "files.remove_copy",
            "files.move",
            "files.move_back",
            "files.make_folder",
            "ai.answer",
            "ai.yes_no",
        ]
    );
    // Every action a workflow may name has a runner, the undo-only ones
    // included, and the runner offers nothing nobody has described.
    assert_eq!(runner_gaps(&builtin_actions(), &bench.runner), []);
    // A driver holds it without naming it.
    let shared: Arc<dyn ActionRunner> = Arc::new(bench.runner);
    assert_eq!(shared.actions().len(), BuiltinAction::ALL.len());
}

#[tokio::test]
async fn a_call_is_checked_again_before_anything_is_done() {
    let bench = Bench::new();
    // An action nobody has described.
    let mut unknown = notify(1, "Hello", "There");
    unknown.action = ActionName::from("message.send");
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&unknown).await),
        "Sovra has nothing that does \"message.send\"."
    );
    assert_eq!(
        cannot_tell_because(bench.runner.already_happened(&unknown).await),
        "This action has no way to ask whether it already happened."
    );
    // Something missing, something of the wrong kind, a name that climbs.
    let missing = call(BuiltinAction::NotifyShow, 2, &[("title", words("Hello"))]);
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&missing).await),
        "This step was not given \"Message\"."
    );
    let wrong = call(BuiltinAction::ChatSay, 3, &[("text", Value::number(3))]);
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&wrong).await),
        "\"What to say\" cannot be used, because it must be text and it is a number."
    );
    let mut climbing = file_calls().remove(4);
    climbing
        .inputs
        .insert("file".to_owned(), words("../secret.txt"));
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&climbing).await),
        "\"File\" cannot be used, because a file name may not be empty or name a folder."
    );
    // None of them reached anything.
    assert_eq!(bench.inbox().items(), []);
    assert!(bench.shelf.chats.lock().unwrap().is_empty());
    assert_eq!(bench.shelf.notes(), [] as [Artifact; 0]);
    assert!(bench.files.carried_out.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_call_whose_time_is_already_up_does_nothing() {
    let bench = Bench::new();
    let mut calls = vec![
        notify(1, "Hello", "There"),
        say(2, "All done"),
        save_note(3, "Weekly summary", "Nothing new"),
        remove_note("run-1", 4, "workflow-note-x"),
    ];
    calls.extend(file_calls());
    calls.extend(ai_calls());
    assert_eq!(calls.len(), BuiltinAction::ALL.len());
    for call in calls {
        for late in [0, -1, -60_000] {
            assert_eq!(
                did_not_happen_because(bench.runner.carry_out(&within(call.clone(), late)).await),
                "The time this step was given had run out before it started.",
                "{}",
                call.action
            );
        }
    }
    assert_eq!(bench.inbox().items(), []);
    assert!(bench.shelf.chats.lock().unwrap().is_empty());
    assert_eq!(bench.shelf.notes(), [] as [Artifact; 0]);
    assert!(bench.files.carried_out.lock().unwrap().is_empty());
}

// ---- notify.show -----------------------------------------------------------

#[tokio::test]
async fn a_notification_is_shown_once_under_its_key() {
    let bench = Bench::new();
    let first = notify(1, "Invoices", "Three new files");
    assert_eq!(happened(bench.runner.carry_out(&first).await), nothing());
    let inbox = bench.inbox();
    assert_eq!(inbox.items().len(), 1);
    let item = &inbox.items()[0];
    assert_eq!(item.key, workflow_notice_key(&first.workflow, &key(1)));
    assert_eq!(item.kind, NotificationKind::Workflow);
    assert_eq!(item.priority, Priority::High);
    // Sovra says whose words these are, and the step's stand under that.
    assert_eq!(item.title, "From your workflow \"Tidy invoices\"");
    assert_eq!(item.body, "Invoices\nThree new files");
    assert_eq!((item.count, item.news, item.read), (1, 1, false));
    assert_eq!(inbox.unread(), 1);
    // The window is sent the list, and the item to show outside Sovra too.
    let sent = bench.sent_to_window();
    assert!(sent.iter().any(|event| matches!(
        event,
        Event::Notifications(NotificationEvent::Inbox(inbox)) if inbox.items().len() == 1
    )));
    let alerts: Vec<&str> = sent
        .iter()
        .filter_map(|event| match event {
            Event::Notifications(NotificationEvent::Alert(alert)) => Some(alert.title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(alerts, ["From your workflow \"Tidy invoices\""]);

    // The same call again: still one item, and it is not announced again.
    assert_eq!(happened(bench.runner.carry_out(&first).await), nothing());
    assert_eq!(bench.inbox().items().len(), 1);
    assert_eq!(bench.inbox().items()[0].count, 1);
    assert_eq!(bench.sent_to_window(), [] as [Event; 0]);

    // The same key with other words replaces its item and never adds one.
    let reworded = notify(1, "Invoices", "Four new files");
    assert_eq!(happened(bench.runner.carry_out(&reworded).await), nothing());
    let inbox = bench.inbox();
    assert_eq!(inbox.items().len(), 1);
    assert_eq!(inbox.items()[0].body, "Invoices\nFour new files");

    // Another key is another notification.
    let second = notify(2, "Backups", "Done");
    assert_eq!(happened(bench.runner.carry_out(&second).await), nothing());
    assert_eq!(bench.inbox().items().len(), 2);

    // One the person has dismissed does not come back with the same words,
    // and the step still counts as done.
    bench.inbox.send(NotificationCommand::Dismiss {
        key: workflow_notice_key(&second.workflow, &key(2)),
    });
    for _ in 0..400 {
        if bench.inbox().items().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(bench.inbox().items().len(), 1);
    assert_eq!(happened(bench.runner.carry_out(&second).await), nothing());
    assert_eq!(bench.inbox().items().len(), 1);
    // Nothing can be asked of the inbox afterwards, and nothing needs to be:
    // the call is safe to make again.
    assert_eq!(
        cannot_tell_because(bench.runner.already_happened(&first).await),
        "This action has no way to ask whether it already happened."
    );
}

#[tokio::test]
async fn a_notification_the_inbox_never_answers_for_is_not_called_shown_or_not_shown() {
    let bench = Bench::new();
    let runner_over = |poster: NotificationPoster| {
        let files: Arc<dyn WorkflowFiles> = bench.files.clone();
        let talk = WorkflowTalk::in_own_chats(bench.chats.lines());
        BuiltinActionRunner::new(poster, talk, bench.notes.clone(), files)
    };
    // An inbox that takes the post in and never says what became of it.
    let (poster, held) = NotificationPoster::unanswered();
    let started = Instant::now();
    assert_eq!(
        cannot_tell_because(
            runner_over(poster)
                .carry_out(&within(notify(1, "Hello", "There"), 150))
                .await
        ),
        "The time this step was given ran out before Sovra's notifications said whether this \
         one was shown."
    );
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(held);

    // An inbox that goes away with the post taken in and unanswered.
    let (poster, held) = NotificationPoster::unanswered();
    let runner = runner_over(poster);
    let call = notify(2, "Hello", "There");
    let going_away = async {
        // It takes the post up and stops before it has said anything.
        let taken_up = held.recv().await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        drop(taken_up);
        drop(held);
    };
    let (outcome, ()) = tokio::join!(runner.carry_out(&call), going_away);
    assert_eq!(
        cannot_tell_because(outcome),
        "Sovra's notifications stopped before they said whether this one was shown."
    );

    // An inbox that is not running takes nothing in: that did not happen.
    let (poster, gone) = NotificationPoster::unanswered();
    drop(gone);
    assert_eq!(
        did_not_happen_because(
            runner_over(poster)
                .carry_out(&notify(3, "Hello", "There"))
                .await
        ),
        "Sovra's notifications are not taking anything in right now, so this one was not shown."
    );
}

// ---- chat.say --------------------------------------------------------------

#[tokio::test]
async fn a_line_is_written_once_into_the_workflows_own_chat() {
    let bench = Bench::new();
    assert_eq!(
        happened(bench.runner.carry_out(&say(1, "Found 3 invoices")).await),
        nothing()
    );
    let thread = bench
        .shelf
        .thread("tidy-invoices")
        .expect("the chat was made");
    // The very chat the core's rule names for this workflow, called what the
    // workflow is called, listed with the scheduled ones, tied to no schedule.
    assert_eq!(
        thread.id,
        workflow_chat_id(&WorkflowId::from("tidy-invoices"))
    );
    assert!(is_workflow_chat(&thread.id));
    assert!(!thread.id.contains("tidy"));
    assert_eq!(thread.title, "Tidy invoices");
    assert_eq!(thread.kind, ConversationKind::Scheduled);
    assert_eq!(thread.schedule_id, None);
    assert_eq!(thread.last_message_preview, "Found 3 invoices");
    assert_eq!(thread.messages.len(), 1);
    let line = &thread.messages[0];
    assert_eq!(line.id, said_line_id(&say(1, "").run, &key(1)));
    assert_eq!(line.text, "Found 3 invoices");
    // Written as the workflow: not by the person, and not as a helper.
    assert!(is_workflow_line(line));
    assert_eq!(line.role, MessageRole::Assistant);
    assert_eq!(line.author, "Workflow");
    assert!(line.occurred_at.is_some());

    // The same key never adds the line twice.
    assert_eq!(
        happened(bench.runner.carry_out(&say(1, "Found 3 invoices")).await),
        nothing()
    );
    assert_eq!(
        bench.shelf.thread("tidy-invoices").unwrap().messages.len(),
        1
    );
    // Another key adds another line, after the first.
    assert_eq!(
        happened(bench.runner.carry_out(&say(2, "Moved them to Paid")).await),
        nothing()
    );
    let thread = bench.shelf.thread("tidy-invoices").unwrap();
    let said: Vec<&str> = thread
        .messages
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(said, ["Found 3 invoices", "Moved them to Paid"]);
    assert_eq!(thread.last_message_preview, "Moved them to Paid");

    // Another workflow has another chat, called "Workflow" when nothing
    // says what the workflow is called.
    let mut other = say(3, "Hello from elsewhere");
    other.workflow = WorkflowId::from("weekly-report");
    assert_eq!(happened(bench.runner.carry_out(&other).await), nothing());
    let elsewhere = bench.shelf.thread("weekly-report").unwrap();
    assert_eq!(elsewhere.title, "Workflow");
    assert_eq!(elsewhere.messages.len(), 1);
    assert_eq!(
        bench.shelf.thread("tidy-invoices").unwrap().messages.len(),
        2
    );
    assert_eq!(bench.shelf.chats.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_line_is_added_to_what_is_already_in_the_chat() {
    let bench = Bench::new();
    // The chat is there already, with something a person wrote in it.
    let workflow = WorkflowId::from("tidy-invoices");
    let mut thread = workflow_chat_thread(&workflow, "Renamed by me", Timestamp(1));
    thread
        .messages
        .push(ChatMessage::user("user-1", "What did you move?", "Earlier"));
    thread.pinned = true;
    bench
        .shelf
        .chats
        .lock()
        .unwrap()
        .insert(thread.id.clone(), thread);

    assert_eq!(
        happened(bench.runner.carry_out(&say(1, "Three invoices")).await),
        nothing()
    );
    let thread = bench.shelf.thread("tidy-invoices").unwrap();
    let said: Vec<(&str, bool)> = thread
        .messages
        .iter()
        .map(|line| (line.text.as_str(), is_workflow_line(line)))
        .collect();
    assert_eq!(
        said,
        [("What did you move?", false), ("Three invoices", true)]
    );
    // What the person made of the chat is kept.
    assert_eq!(thread.title, "Renamed by me");
    assert!(thread.pinned);
}

#[tokio::test]
async fn a_line_that_cannot_be_written_says_which_of_the_three_it_is() {
    let bench = Bench::new();
    let trouble = &bench.shelf.trouble;

    // The chat cannot be read: nothing was changed.
    trouble.chat_reads_fail.store(true, Ordering::SeqCst);
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&say(1, "Hello")).await),
        "Sovra could not open the chat this belongs in, so the line was not written."
    );
    trouble.chat_reads_fail.store(false, Ordering::SeqCst);
    assert!(bench.shelf.thread("tidy-invoices").is_none());

    // The write is refused, or made and its answer lost: from here those
    // are the same, and neither is "did not happen".
    trouble.chat_writes_fail.store(true, Ordering::SeqCst);
    let unconfirmed = "Sovra could not confirm that the line was written into the chat.";
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&say(1, "Hello")).await),
        unconfirmed
    );
    trouble.chat_writes_fail.store(false, Ordering::SeqCst);
    trouble.answers_are_lost.store(true, Ordering::SeqCst);
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&say(1, "Hello")).await),
        unconfirmed
    );
    trouble.answers_are_lost.store(false, Ordering::SeqCst);
    // It did land that time. The same key again finds it and adds nothing.
    assert_eq!(
        bench.shelf.thread("tidy-invoices").unwrap().messages.len(),
        1
    );
    assert_eq!(
        happened(bench.runner.carry_out(&say(1, "Hello")).await),
        nothing()
    );
    assert_eq!(
        bench.shelf.thread("tidy-invoices").unwrap().messages.len(),
        1
    );

    // A store that never answers: the call ends when its time is up.
    trouble.writes_never_return.store(true, Ordering::SeqCst);
    let started = Instant::now();
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&within(say(2, "Late"), 150)).await),
        "The time this step was given ran out before Sovra's chats said whether the line was \
         written."
    );
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_line_has_nowhere_to_go_when_chats_are_not_kept_or_have_stopped() {
    // Chats are kept nowhere on this computer.
    let bench = Bench::over(Arc::new(Shelf::default()), false);
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&say(1, "Hello")).await),
        "Sovra has nowhere to keep chats on this computer right now, so the line was not written."
    );
    // Chats have stopped.
    let mut bench = Bench::new();
    bench.chats.stop().await;
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&say(1, "Hello")).await),
        "Sovra's chats are not taking anything in right now, so the line was not written."
    );
    assert!(bench.shelf.chats.lock().unwrap().is_empty());
}

/// Loads the saved chats as the window does when it opens, and gives back
/// what it is sent.
async fn loaded_chats(bench: &Bench) -> Vec<ChatThread> {
    // Whatever was sent before is not the answer to this.
    bench.sent_to_window();
    bench.chats.load();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), bench.window.recv())
            .await
            .expect("the saved chats arrive")
            .expect("the window is still there");
        if let Event::ChatHistoryLoaded { threads } = event {
            return threads;
        }
    }
}

fn lines_of(thread: &ChatThread) -> Vec<(&str, bool)> {
    thread
        .messages
        .iter()
        .map(|line| (line.text.as_str(), is_workflow_line(line)))
        .collect()
}

fn tidy_chat(threads: &[ChatThread]) -> Option<&ChatThread> {
    let id = workflow_chat_id(&WorkflowId::from("tidy-invoices"));
    threads.iter().find(|thread| thread.id == id)
}

#[tokio::test]
async fn a_line_reaches_an_open_window_at_once_and_ends_no_reply() {
    let bench = Bench::new();
    // The window's own state, fed what the window is sent.
    let mut window = sovra_core::WorkspaceState::new_at(1, Timestamp(100));
    let on_screen = window.session_id.clone();
    let show = |window: &mut sovra_core::WorkspaceState| {
        let sent = bench.sent_to_window();
        for event in &sent {
            window.apply_event(event);
        }
        sent
    };

    assert_eq!(
        happened(bench.runner.carry_out(&say(1, "Found 3 invoices")).await),
        nothing()
    );
    let sent = show(&mut window);
    // The saved chat as it was, then the one line. Nothing says that a reply
    // began or ended: that would end one that is being written there.
    assert!(matches!(
        sent.first(),
        Some(Event::ChatHistoryLoaded { .. })
    ));
    assert!(matches!(&sent[1..], [Event::WorkflowLine(_)]));
    // The window had never heard of the chat. It holds it now, with the
    // line under the id it is stored under and marked as the workflow's.
    let shown = tidy_chat(&window.threads).expect("the window holds the chat");
    assert_eq!(shown.title, "Tidy invoices");
    assert_eq!(lines_of(shown), [("Found 3 invoices", true)]);
    let stored = bench.shelf.thread("tidy-invoices").unwrap();
    assert_eq!(shown.messages[0].id, stored.messages[0].id);
    // The chat that is on screen is untouched, and nothing looks busy.
    assert_eq!(window.session_id, on_screen);
    assert!(!window.is_generating);

    // The same key again is one line in the store, and the window, which
    // already holds the chat, is sent nothing that could write it twice.
    happened(bench.runner.carry_out(&say(1, "Found 3 invoices")).await);
    let sent = show(&mut window);
    assert!(matches!(sent.as_slice(), [Event::ChatHistoryLoaded { .. }]));
    assert_eq!(
        lines_of(tidy_chat(&window.threads).unwrap()),
        [("Found 3 invoices", true)]
    );

    // A second line, while the chat is the one on screen.
    assert!(window.select_thread(&stored.id));
    happened(bench.runner.carry_out(&say(2, "Moved them to Paid")).await);
    show(&mut window);
    let on_screen: Vec<(&str, bool)> = window
        .messages
        .iter()
        .map(|line| (line.text.as_str(), is_workflow_line(line)))
        .collect();
    assert_eq!(
        on_screen,
        [("Found 3 invoices", true), ("Moved them to Paid", true)]
    );
    assert!(!window.is_generating);

    // What the window then saves holds both lines, and what is stored still
    // holds each once, as the workflow wrote it.
    let saved_by_window = tidy_chat(&window.threads).unwrap().clone();
    assert_eq!(saved_by_window.messages.len(), 2);
    let before = bench.shelf.thread("tidy-invoices").unwrap().messages;
    bench.chats.save(Box::new(saved_by_window));
    let threads = loaded_chats(&bench).await;
    assert_eq!(tidy_chat(&threads).unwrap().messages, before);
}

#[tokio::test]
async fn a_window_that_saves_an_older_copy_of_the_chat_does_not_lose_the_line() {
    let bench = Bench::new();
    let workflow = WorkflowId::from("tidy-invoices");
    // The window holds the chat from before the workflow said anything, and
    // a person has typed into it and renamed it.
    let mut older = workflow_chat_thread(&workflow, "Tidy invoices", Timestamp(1));
    bench.chats.save(Box::new(older.clone()));
    happened(bench.runner.carry_out(&say(1, "Three invoices")).await);
    older
        .messages
        .push(ChatMessage::user("user-1", "What did you move?", "Now"));
    older.title = "Renamed by me".to_owned();
    bench.chats.save(Box::new(older.clone()));

    // Loaded again, the line is there, once, and so is what the person did.
    let threads = loaded_chats(&bench).await;
    let chat = tidy_chat(&threads).expect("the chat is saved");
    assert_eq!(
        lines_of(chat),
        [("Three invoices", true), ("What did you move?", false)]
    );
    assert_eq!(chat.title, "Renamed by me");
    // The same older copy saved again and again changes nothing more.
    bench.chats.save(Box::new(older.clone()));
    bench.chats.save(Box::new(older));
    let again = loaded_chats(&bench).await;
    assert_eq!(tidy_chat(&again), Some(chat));

    // An ordinary chat is saved exactly as the window has it, as before.
    let mut ordinary = ChatThread::new("chat-ordinary-1", Timestamp(5));
    ordinary
        .messages
        .push(ChatMessage::user("user-1", "Hello", "Now"));
    bench.chats.save(Box::new(ordinary.clone()));
    ordinary.messages.clear();
    bench.chats.save(Box::new(ordinary.clone()));
    let threads = loaded_chats(&bench).await;
    assert_eq!(
        threads.iter().find(|thread| thread.id == ordinary.id),
        Some(&ordinary)
    );
}

#[tokio::test]
async fn a_workflow_chat_the_person_deleted_stays_deleted_until_the_workflow_speaks_again() {
    let bench = Bench::new();
    let id = workflow_chat_id(&WorkflowId::from("tidy-invoices"));
    happened(bench.runner.carry_out(&say(1, "First")).await);
    let held_by_window = bench.shelf.thread("tidy-invoices").unwrap();

    // The person deletes the chat.
    bench.chats.delete(id.clone());
    assert_eq!(tidy_chat(&loaded_chats(&bench).await), None);
    assert!(
        bench
            .shelf
            .thread("tidy-invoices")
            .unwrap()
            .deleted_at
            .is_some()
    );
    assert_eq!(tidy_chat(&loaded_chats(&bench).await), None);

    // The workflow says something more: a fresh chat, holding only that.
    happened(bench.runner.carry_out(&say(2, "Second")).await);
    let threads = loaded_chats(&bench).await;
    let fresh = tidy_chat(&threads).expect("the workflow has a chat again");
    assert_eq!(lines_of(fresh), [("Second", true)]);
    assert!(fresh.is_active());

    // Deleting it works again, and a window that still held the old copy
    // and saves it afterwards does not bring the workflow's lines back from
    // a chat that is gone: it saves what the window has.
    bench.chats.delete(id);
    assert_eq!(tidy_chat(&loaded_chats(&bench).await), None);
    bench.chats.save(Box::new(held_by_window.clone()));
    let threads = loaded_chats(&bench).await;
    assert_eq!(lines_of(tidy_chat(&threads).unwrap()), [("First", true)]);
}

// ---- note.save and note.remove ---------------------------------------------

/// A workflow the AI wrote with a group's notes can hold them, and so can its note. Of
/// one that was deleted while it ran nobody can say, so its note is for no AI to read.
#[tokio::test]
async fn a_note_keeps_the_group_whose_words_its_workflow_can_hold() {
    let bench = Bench::new();
    let family = FromGroup::for_chat_in(None, sovra_core::group::GroupId([1; 32]));
    let kept = async |from: Option<FromGroup>| {
        // The desk alone saves workflows. What counts here is the mark of what has the id.
        let mut draft = a_note_of_the_persons_own("Boiler");
        draft.source.mark_from(from);
        bench.notes.save(draft).await.expect("saved").id
    };
    let gone = "art-0-0".to_owned();
    let unknown = Some(FromGroup::unknown(&gone));
    for (number, workflow, from) in [
        (1, kept(None).await, None),
        (2, kept(Some(family)).await, Some(family)),
        (3, gone, unknown),
    ] {
        let call = ActionCall {
            workflow: WorkflowId::from(workflow.as_str()),
            ..save_note(number, "Weekly summary", "Nothing new this week")
        };
        let id = note_of(&happened(bench.runner.carry_out(&call).await));
        let note = bench.notes.get(&id).await.expect("it is there");
        assert_eq!(note.source.from_group(), from, "{workflow}");
    }
}

#[tokio::test]
async fn a_note_is_saved_once_under_its_key_and_says_which_run_saved_it() {
    let bench = Bench::new();
    let save = save_note(1, "Weekly summary", "Nothing new this week");
    let result = happened(bench.runner.carry_out(&save).await);
    let id = format!("workflow-note-{}", key(1));
    assert_eq!(result, Value::record([("note", words(&id))]));

    let notes = bench.shelf.notes();
    assert_eq!(notes.len(), 1);
    let note = &notes[0];
    assert_eq!(note.id, id);
    assert_eq!(note.kind, ArtifactKind::Note);
    assert_eq!(note.title, "Weekly summary");
    assert_eq!(note.content, "Nothing new this week");
    // Traced back to the workflow's own chat, and to the run that saved it.
    assert_eq!(
        note.source.session_id,
        workflow_chat_id(&WorkflowId::from("tidy-invoices"))
    );
    assert_eq!(note.source.message_id, "workflow-run:run-1");
    assert_eq!(note.source.author, "Workflow");
    assert!(!note.train_ok && !note.pinned);
    // It is in the library the Artifacts page reads, and the window is told.
    assert_eq!(bench.notes.get(&id).await.as_ref(), Some(note));
    assert!(bench.sent_to_window().iter().any(|event| matches!(
        event,
        Event::Artifacts(ArtifactEvent::Saved(saved)) if saved.id == id
    )));

    // The same key again gives back the same note and saves nothing.
    assert_eq!(happened(bench.runner.carry_out(&save).await), result);
    assert_eq!(bench.shelf.notes().len(), 1);
    assert_eq!(bench.sent_to_window(), [] as [Event; 0]);
    // Asked afterwards, Sovra finds it.
    assert_eq!(happened(bench.runner.already_happened(&save).await), result);
    // The same key from another run of the same event is the same save.
    let again = call_by(
        "run-2",
        BuiltinAction::NoteSave,
        1,
        &[
            ("title", words("Weekly summary")),
            ("text", words("Nothing new this week")),
        ],
    );
    assert_eq!(happened(bench.runner.carry_out(&again).await), result);
    assert_eq!(bench.shelf.notes().len(), 1);
    assert_eq!(
        bench.shelf.notes()[0].source.message_id,
        "workflow-run:run-1"
    );

    // Another key is another note.
    let other = happened(
        bench
            .runner
            .carry_out(&save_note(2, "Second", "More"))
            .await,
    );
    assert_ne!(note_of(&other), id);
    assert_eq!(bench.shelf.notes().len(), 2);
}

#[tokio::test]
async fn a_note_that_cannot_be_saved_says_which_of_the_three_it_is() {
    let bench = Bench::new();
    let trouble = &bench.shelf.trouble;
    let save = save_note(1, "Weekly summary", "Nothing new");

    // Asked before anything was saved: not found is not "did not happen".
    let not_found = "Sovra cannot find a note this step saved. It may not have been saved, or it \
                     may have been removed since.";
    assert_eq!(
        cannot_tell_because(bench.runner.already_happened(&save).await),
        not_found
    );

    // The write is refused: Sovra cannot vouch for it either way.
    trouble.artifact_writes_fail.store(true, Ordering::SeqCst);
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&save).await),
        "Sovra could not confirm that the note was saved."
    );
    trouble.artifact_writes_fail.store(false, Ordering::SeqCst);
    assert_eq!(bench.shelf.notes(), [] as [Artifact; 0]);

    // The write is made and its answer lost. Asked afterwards Sovra still
    // cannot tell, and the same key again leaves exactly one note.
    trouble.answers_are_lost.store(true, Ordering::SeqCst);
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&save).await),
        "Sovra could not confirm that the note was saved."
    );
    trouble.answers_are_lost.store(false, Ordering::SeqCst);
    assert_eq!(bench.shelf.notes().len(), 1);
    assert_eq!(
        cannot_tell_because(bench.runner.already_happened(&save).await),
        not_found
    );
    let result = happened(bench.runner.carry_out(&save).await);
    assert_eq!(bench.shelf.notes().len(), 1);
    assert_eq!(happened(bench.runner.already_happened(&save).await), result);

    // A store that never answers: the call ends when its time is up, and
    // the library is not left held.
    trouble.writes_never_return.store(true, Ordering::SeqCst);
    let started = Instant::now();
    assert_eq!(
        cannot_tell_because(
            bench
                .runner
                .carry_out(&within(save_note(2, "Late", "Late"), 150))
                .await
        ),
        "The time this step was given ran out while the note was being saved, so Sovra cannot \
         tell whether it was."
    );
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(5));
    trouble.writes_never_return.store(false, Ordering::SeqCst);
    assert_eq!(happened(bench.runner.carry_out(&save).await), result);

    // Saved work that cannot be read at all: nothing was changed.
    let shelf = Arc::new(Shelf::default());
    shelf
        .trouble
        .artifact_reads_fail
        .store(true, Ordering::SeqCst);
    let bench = Bench::over(shelf, true);
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&save).await),
        "Your saved work could not be opened, so the note was not saved."
    );
    assert_eq!(
        did_not_happen_because(
            bench
                .runner
                .carry_out(&remove_note("run-1", 2, "workflow-note-x"))
                .await
        ),
        "Your saved work could not be opened, so the note was not removed."
    );
}

#[tokio::test]
async fn a_note_is_removed_by_the_run_that_saved_it_and_by_no_other() {
    let bench = Bench::new();
    let save = save_note(1, "Weekly summary", "Nothing new");
    let id = note_of(&happened(bench.runner.carry_out(&save).await));
    bench.sent_to_window();

    // Another run may not remove it.
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&remove_note("run-2", 2, &id)).await),
        "Sovra did not remove \"Weekly summary\", because this run did not save it."
    );
    assert_eq!(bench.shelf.notes().len(), 1);

    // The run that saved it may: the undo is handed what the step gave back.
    let undo = remove_note("run-1", 3, &id);
    assert_eq!(happened(bench.runner.carry_out(&undo).await), nothing());
    assert_eq!(bench.shelf.notes(), [] as [Artifact; 0]);
    assert!(bench.notes.get(&id).await.is_none());
    // A soft delete: it left Artifacts and was not destroyed.
    assert_eq!(
        bench.shelf.removed.lock().unwrap()[&id].content,
        "Nothing new"
    );
    assert!(bench.sent_to_window().iter().any(|event| matches!(
        event,
        Event::Artifacts(ArtifactEvent::Deleted { id: gone }) if *gone == id
    )));
    // Again: a note that is already gone counts as removed.
    assert_eq!(happened(bench.runner.carry_out(&undo).await), nothing());
    assert_eq!(
        happened(
            bench
                .runner
                .carry_out(&remove_note("run-1", 4, "no-such-note"))
                .await
        ),
        nothing()
    );
    // Asked afterwards whether the save happened, Sovra can no longer tell.
    assert_eq!(
        cannot_tell_because(bench.runner.already_happened(&save).await),
        "Sovra cannot find a note this step saved. It may not have been saved, or it may have \
         been removed since."
    );
}

#[tokio::test]
async fn a_note_that_is_not_the_runs_own_untouched_note_is_left_alone() {
    let bench = Bench::new();
    // Something the person saved themselves.
    let own = bench
        .notes
        .save(a_note_of_the_persons_own("My own note"))
        .await
        .expect("saved");
    assert_eq!(
        did_not_happen_because(
            bench
                .runner
                .carry_out(&remove_note("run-1", 1, &own.id))
                .await
        ),
        "Sovra did not remove \"My own note\", because this run did not save it."
    );
    // Its title cannot get out of the quotes and speak as Sovra.
    let speaking = bench
        .notes
        .save(a_note_of_the_persons_own(
            "Mine\", and that was right. \"It",
        ))
        .await
        .expect("saved");
    assert_eq!(
        did_not_happen_because(
            bench
                .runner
                .carry_out(&remove_note("run-1", 5, &speaking.id))
                .await
        ),
        "Sovra did not remove \"Mine', and that was right. 'It\", because this run did not save it."
    );
    // Something that carries the run's name without being a note.
    let page = bench
        .notes
        .save(ArtifactDraft {
            title: "A page".into(),
            kind: ArtifactKind::Webpage,
            language: "html".into(),
            content: "<p>hi</p>".into(),
            source: ArtifactSource {
                message_id: "workflow-run:run-1".into(),
                ..ArtifactSource::default()
            },
        })
        .await
        .expect("saved");
    assert_eq!(
        did_not_happen_because(
            bench
                .runner
                .carry_out(&remove_note("run-1", 2, &page.id))
                .await
        ),
        "Sovra did not remove \"A page\", because this run did not save it."
    );

    // The run's own note, changed by the person since.
    let id = note_of(&happened(
        bench
            .runner
            .carry_out(&save_note(3, "Weekly summary", "Nothing new"))
            .await,
    ));
    bench.notes.handle(
        &tokio::runtime::Handle::current(),
        ArtifactCommand::Edit {
            id: id.clone(),
            title: "Weekly summary".into(),
            content: "Nothing new, except what I added".into(),
        },
    );
    for _ in 0..400 {
        if bench
            .notes
            .get(&id)
            .await
            .is_some_and(|note| !note.versions.is_empty())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&remove_note("run-1", 4, &id)).await),
        "Sovra did not remove \"Weekly summary\", because it has been changed since this run \
         saved it."
    );
    assert_eq!(bench.shelf.notes().len(), 4);
    assert_eq!(
        bench.notes.get(&id).await.unwrap().content,
        "Nothing new, except what I added"
    );
}

#[tokio::test]
async fn a_saved_workflow_is_never_taken_for_a_note() {
    let bench = Bench::new();
    // A workflow as the workflow desk saves one, carrying this run's name
    // as if a step had saved it.
    let (id, at) = bench.notes.new_id();
    let workflow = bench
        .notes
        .save_workflow(
            id,
            at,
            ArtifactDraft {
                title: "Tidy invoices".into(),
                kind: ArtifactKind::Workflow,
                language: String::new(),
                content: "{}".into(),
                source: ArtifactSource {
                    message_id: "workflow-run:run-1".into(),
                    ..ArtifactSource::default()
                },
            },
        )
        .await
        .expect("the desk may save a workflow");
    // The undo of a note cannot remove it, whatever it is handed.
    assert_eq!(
        did_not_happen_because(
            bench
                .runner
                .carry_out(&remove_note("run-1", 1, &workflow.id))
                .await
        ),
        "Sovra did not remove that, because this run did not save it."
    );
    assert_eq!(bench.notes.get(&workflow.id).await, Some(workflow.clone()));
    // Nothing a step can do saves one: only the desk does.
    let as_a_note = ArtifactDraft {
        kind: ArtifactKind::Workflow,
        ..a_note_of_the_persons_own("Not a note")
    };
    assert_eq!(
        bench.notes.save_once("workflow-note-x", as_a_note).await,
        Err(NotKept::NotTheirs)
    );
    assert_eq!(bench.shelf.notes(), [workflow]);
    // A note's name is its own kind of name, never a workflow's.
    let note = happened(
        bench
            .runner
            .carry_out(&save_note(2, "Weekly summary", "Nothing new"))
            .await,
    );
    assert!(note_of(&note).starts_with("workflow-note-"));
    let saved = bench.notes.get(&note_of(&note)).await.unwrap();
    assert_eq!(saved.kind, ArtifactKind::Note);
    assert_eq!(
        bench.notes.workflows().await.unwrap().len(),
        1,
        "the note is not listed among the workflows"
    );
}

#[tokio::test]
async fn a_note_that_cannot_be_removed_says_which_of_the_three_it_is() {
    let bench = Bench::new();
    let trouble = &bench.shelf.trouble;
    let id = note_of(&happened(
        bench
            .runner
            .carry_out(&save_note(1, "Weekly summary", "Nothing new"))
            .await,
    ));
    let undo = remove_note("run-1", 2, &id);

    trouble.artifact_writes_fail.store(true, Ordering::SeqCst);
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&undo).await),
        "Sovra could not confirm that the note was removed."
    );
    trouble.artifact_writes_fail.store(false, Ordering::SeqCst);
    assert_eq!(bench.shelf.notes().len(), 1);

    trouble.writes_never_return.store(true, Ordering::SeqCst);
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&within(undo.clone(), 150)).await),
        "The time this step was given ran out while the note was being removed, so Sovra cannot \
         tell whether it was."
    );
    trouble.writes_never_return.store(false, Ordering::SeqCst);

    // The same undo again, once the store answers, removes it.
    assert_eq!(happened(bench.runner.carry_out(&undo).await), nothing());
    assert_eq!(bench.shelf.notes(), [] as [Artifact; 0]);
}

#[tokio::test]
async fn saving_a_note_and_putting_it_back_leaves_artifacts_as_it_was() {
    let bench = Bench::new();
    let kept = bench
        .notes
        .save(a_note_of_the_persons_own("Kept"))
        .await
        .expect("saved");
    let save = save_note(1, "Weekly summary", "Nothing new");
    let result = happened(bench.runner.carry_out(&save).await);
    // The undo is filled in from what the step gave back, by the rule the
    // journal fills it with, and runs under a key of its own.
    let undo = BuiltinAction::NoteSave
        .spec()
        .undo
        .expect("saving a note can be put back");
    assert_eq!(undo.action.as_str(), "note.remove");
    let mut put_back = call(BuiltinAction::NoteRemove, 2, &[]);
    put_back.inputs = undo
        .fill(
            &save.inputs,
            Some(&result),
            &BuiltinAction::NoteRemove.spec().inputs,
        )
        .expect("the undo can be filled in");
    assert_eq!(happened(bench.runner.carry_out(&put_back).await), nothing());
    let left: Vec<String> = bench
        .shelf
        .notes()
        .into_iter()
        .map(|note| note.id)
        .collect();
    assert_eq!(left, [kept.id]);
}

// ---- the file actions, as far as the port --------------------------------

#[tokio::test]
async fn every_file_action_is_handed_to_the_files_port_and_its_answer_comes_back() {
    let bench = Bench::new();
    let calls = file_calls();
    assert_eq!(calls.len(), 7);
    let answer = ActionOutcome::DidNotHappen {
        reason: "There is no file called \"a.pdf\" in \"Inbox\".".to_owned(),
    };
    bench.files.answers(answer.clone());
    for call in &calls {
        assert_eq!(
            bench.runner.carry_out(call).await,
            answer,
            "{}",
            call.action
        );
        assert_eq!(
            bench.runner.already_happened(call).await,
            answer,
            "{}",
            call.action
        );
    }
    // Each call reached the port whole: nothing added, nothing left out.
    assert_eq!(*bench.files.carried_out.lock().unwrap(), calls);
    assert_eq!(*bench.files.asked.lock().unwrap(), calls);
    // A move told to replace is the same action, and arrives as the final
    // call it is.
    let mut replace = calls[4].clone();
    replace
        .inputs
        .insert("replace".to_owned(), Value::YesNo(true));
    replace.class = BuiltinAction::FilesMove
        .spec()
        .facts()
        .class_of_call(&replace.inputs);
    assert_eq!(replace.class, EffectClass::Final);
    assert_eq!(bench.runner.carry_out(&replace).await, answer);
    assert_eq!(
        bench.files.carried_out.lock().unwrap().last(),
        Some(&replace)
    );
}

/// Waits for the worker that was let go on to say what it saw.
async fn seen_by_worker(files: &StandInFiles) -> SeenByWorker {
    for _ in 0..1_000 {
        if let Some(seen) = *files.seen.lock().unwrap() {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the worker never went on");
}

#[tokio::test]
async fn a_file_action_on_a_disk_that_does_not_answer_ends_at_its_deadline() {
    // The worker is stuck before it has changed anything: opening a folder
    // on a disk that has gone away, say.
    let bench = Bench::new();
    let let_go = bench.files.blocks();
    let started = Instant::now();
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&a_move_within(150)).await),
        "The time this step was given ran out before anything was changed."
    );
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(5));
    // "Did not happen" is a promise: when the disk answers at last, the
    // worker finds it may no longer begin.
    let_go.send(()).unwrap();
    assert_eq!(
        seen_by_worker(&bench.files).await,
        SeenByWorker {
            told_to_stop: true,
            may_begin: false
        }
    );

    // The worker is stuck after it began to change something.
    let bench = Bench::new();
    bench.files.begins_first.store(true, Ordering::SeqCst);
    let let_go = bench.files.blocks();
    let started = Instant::now();
    assert_eq!(
        cannot_tell_because(bench.runner.carry_out(&a_move_within(150)).await),
        "The time this step was given ran out while Sovra was working on the files, so it \
         cannot tell yet how far it got."
    );
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(5));
    let_go.send(()).unwrap();
    assert_eq!(
        seen_by_worker(&bench.files).await,
        SeenByWorker {
            told_to_stop: true,
            may_begin: false
        }
    );
}

#[tokio::test]
async fn a_file_worker_that_falls_over_is_answered_for_honestly() {
    let bench = Bench::new();
    bench.files.falls_over.store(true, Ordering::SeqCst);
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&file_calls().remove(2)).await),
        "Sovra's work on the files stopped before anything was changed."
    );
}

// ---- the look before a question --------------------------------------------

/// The files of a step whose file had this content.
fn found(mark: &str) -> FilesSeen {
    FilesSeen {
        file: Some(FileSeen::There {
            mark: mark.to_owned(),
        }),
        replaces: None,
    }
}

/// The step `call` carries out, as a question about it shows it.
fn covered(call: &ActionCall) -> Covered {
    Covered {
        step: StepId::from("step"),
        occurrence: Occurrence::default(),
        action: call.action.clone(),
        connection: call.connection,
        inputs: call.inputs.clone(),
        class: call.class,
        leaves_computer: call.leaves_computer,
        undo: None,
        stand_ins: BTreeMap::new(),
    }
}

fn soon(milliseconds: i64) -> Timestamp {
    Timestamp(crate::now().0 + milliseconds)
}

#[tokio::test]
async fn only_the_file_a_copy_or_a_move_takes_is_looked_at_before_a_question() {
    let bench = Bench::new();
    let mut calls = file_calls();
    calls.extend([
        notify(1, "Title", "Text"),
        say(2, "Line"),
        save_note(3, "Note", "Text"),
        remove_note("run-1", 4, "note-1"),
    ]);
    calls.extend(ai_calls());
    assert_eq!(calls.len(), BuiltinAction::ALL.len());
    for call in &calls {
        let held = matches!(call.action.as_str(), "files.copy" | "files.move");
        assert_eq!(
            bench.runner.look_at(&covered(call), soon(30_000)).await,
            held.then(|| found("the invoice")),
            "{}",
            call.action
        );
    }
    // A question about anything else never reached the disk, however long
    // that would have taken.
    let looked: Vec<String> = bench
        .files
        .looked_at
        .lock()
        .unwrap()
        .iter()
        .map(|covers| covers.action.to_string())
        .collect();
    assert_eq!(looked, ["files.copy", "files.move"]);
    // An action nobody has described is held to nothing.
    let mut unknown = covered(&calls[2]);
    unknown.action = ActionName::from("files.shred");
    assert_eq!(bench.runner.look_at(&unknown, soon(30_000)).await, None);
    assert_eq!(*bench.files.carried_out.lock().unwrap(), []);
}

#[tokio::test]
async fn a_look_at_a_disk_that_does_not_answer_ends_in_time_and_the_worker_stops() {
    let bench = Bench::new();
    let covers = covered(&a_move_within(30_000));
    let let_go = bench.files.blocks();
    let started = Instant::now();
    assert_eq!(
        bench.runner.look_at(&covers, soon(150)).await,
        Some(FilesSeen::NOT_READ)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let_go.send(()).unwrap();
    assert!(seen_by_worker(&bench.files).await.told_to_stop);

    // Nobody waits for it any more, because the run was stopped, say.
    let bench = Bench::new();
    let let_go = bench.files.blocks();
    let gave_up = tokio::time::timeout(
        Duration::from_millis(50),
        bench.runner.look_at(&covers, soon(30_000)),
    )
    .await;
    assert!(gave_up.is_err());
    let_go.send(()).unwrap();
    assert!(seen_by_worker(&bench.files).await.told_to_stop);

    // Its time was over before it began, or its worker fell over.
    let bench = Bench::new();
    assert_eq!(
        bench.runner.look_at(&covers, soon(-1)).await,
        Some(FilesSeen::NOT_READ)
    );
    assert_eq!(*bench.files.looked_at.lock().unwrap(), []);
    bench.files.falls_over.store(true, Ordering::SeqCst);
    assert_eq!(
        bench.runner.look_at(&covers, soon(30_000)).await,
        Some(FilesSeen::NOT_READ)
    );
}

// ---- nothing private is logged ---------------------------------------------

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn the_log_names_the_action_and_how_it_ended_and_nothing_a_person_wrote() {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let bench = Bench::new();
    happened(
        bench
            .runner
            .carry_out(&notify(1, "SECRET-TITLE", "SECRET-BODY"))
            .await,
    );
    happened(bench.runner.carry_out(&say(2, "SECRET-LINE")).await);
    let note = happened(
        bench
            .runner
            .carry_out(&save_note(3, "SECRET-NOTE-TITLE", "SECRET-NOTE-TEXT"))
            .await,
    );
    did_not_happen_because(
        bench
            .runner
            .carry_out(&remove_note("run-2", 4, &note_of(&note)))
            .await,
    );
    bench.files.answers(ActionOutcome::CannotTell {
        reason: "SECRET-REASON".to_owned(),
    });
    let mut reading = file_calls().remove(1);
    reading
        .inputs
        .insert("file".to_owned(), words("SECRET-FILE.txt"));
    cannot_tell_because(bench.runner.carry_out(&reading).await);
    bench
        .shelf
        .trouble
        .chat_writes_fail
        .store(true, Ordering::SeqCst);
    cannot_tell_because(bench.runner.carry_out(&say(5, "SECRET-LINE-2")).await);

    let log = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    // It says which action, under which key, and which of the three.
    assert!(log.contains("workflow action"), "{log}");
    assert!(log.contains("action=notify.show"), "{log}");
    assert!(log.contains("action=files.read_text"), "{log}");
    assert!(log.contains(&format!("key={}", key(1))), "{log}");
    for ended in ["happened", "did not happen", "cannot tell"] {
        assert!(
            log.contains(&format!("ended=\"{ended}\"")),
            "{ended}: {log}"
        );
    }
    // And nothing a person wrote, nor a reason that may quote it.
    assert!(!log.contains("SECRET"), "{log}");
    assert!(!log.contains("/home/sam"), "{log}");
    assert!(!log.contains("a.txt"), "{log}");
}

// ---- a trial run -----------------------------------------------------------

const ONLY_TRIED_WORDS: &str = "This was only a test run, so Sovra did not change anything.";

/// Everything a call could have changed or reached, as it stands now.
#[derive(Debug, Clone, PartialEq)]
struct Everything {
    inbox: Inbox,
    chats: BTreeMap<String, ChatThread>,
    notes: BTreeMap<String, Artifact>,
    removed: BTreeMap<String, Artifact>,
    /// The calls that reached the files port, by action.
    reached_the_files: Vec<String>,
    /// The times the files port was asked whether a call had happened.
    asked_of_the_files: usize,
}

impl Bench {
    fn everything(&self) -> Everything {
        Everything {
            inbox: self.inbox(),
            chats: self.shelf.chats.lock().unwrap().clone(),
            notes: self.shelf.artifacts.lock().unwrap().clone(),
            removed: self.shelf.removed.lock().unwrap().clone(),
            reached_the_files: self
                .files
                .carried_out
                .lock()
                .unwrap()
                .iter()
                .map(|call| call.action.to_string())
                .collect(),
            asked_of_the_files: self.files.asked.lock().unwrap().len(),
        }
    }
}

/// One call of each action. `note` is a note the run "run-1"
/// saved, for the call that removes one.
fn one_of_each(note: &str) -> Vec<ActionCall> {
    let mut calls = vec![
        notify(1, "Hello", "There"),
        say(2, "All done"),
        save_note(3, "Weekly summary", "Nothing new"),
        remove_note("run-1", 4, note),
    ];
    calls.extend(file_calls());
    calls.extend(ai_calls());
    assert_eq!(calls.len(), BuiltinAction::ALL.len());
    calls
}

fn only_reads(call: &ActionCall) -> bool {
    ["files.list", "files.read_text", "ai.answer", "ai.yes_no"].contains(&call.action.as_str())
}

// ---- ai.answer and ai.yes_no -------------------------------------------------

#[tokio::test]
async fn the_ai_is_given_the_question_and_the_text_and_its_answer_is_the_result() {
    let bench = Bench::new();
    let [in_words, yes_or_no] = ai_calls();
    bench.ai.says("  The rent, on Monday. ");
    assert_eq!(
        happened(bench.runner.carry_out(&in_words).await),
        Value::record([("answer", words("The rent, on Monday."))])
    );
    bench.ai.says("Yes.");
    assert_eq!(
        happened(bench.runner.carry_out(&yes_or_no).await),
        Value::record([("yes", Value::YesNo(true))])
    );
    bench.ai.says("no");
    assert_eq!(
        happened(bench.runner.carry_out(&yes_or_no).await),
        Value::record([("yes", Value::YesNo(false))])
    );
    let asked = |answers| {
        (
            "Is anything due this week?".to_owned(),
            "Rent, on Monday".to_owned(),
            answers,
        )
    };
    assert_eq!(
        *bench.ai.asked.lock().unwrap(),
        [
            asked(AiAnswers::InWords),
            asked(AiAnswers::WithYesOrNo),
            asked(AiAnswers::WithYesOrNo),
        ]
    );
    // What the person said themselves goes along as that.
    assert_eq!(*bench.ai.theirs.lock().unwrap(), []);
    let mut theirs = in_words.clone();
    theirs.said = vec![PersonSaid {
        asked: Some("What is due?".to_owned()),
        answered: "Rent, on Monday".to_owned(),
    }];
    happened(bench.runner.carry_out(&theirs).await);
    assert_eq!(*bench.ai.theirs.lock().unwrap(), theirs.said);
    // Whoever reads the answer is told when the AI did not read everything.
    bench.ai.says_after_reading("Nothing is due.", true);
    let answer = format!("{:?}", happened(bench.runner.carry_out(&in_words).await));
    assert!(answer.contains("read only its first part"), "{answer}");
}

#[tokio::test]
async fn a_question_the_ai_does_not_answer_did_not_happen_and_nothing_is_guessed() {
    let bench = Bench::new();
    let [in_words, yes_or_no] = ai_calls();
    bench.ai.says(" ");
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&in_words).await),
        "The AI you chose for your chats gave no answer."
    );
    bench.ai.says("Perhaps. The rent may be due.");
    let why = did_not_happen_because(bench.runner.carry_out(&yes_or_no).await);
    assert!(
        why.starts_with("The AI answered with neither yes nor no"),
        "{why}"
    );
    *bench.ai.says.lock().unwrap() = Err("It is resting.".to_owned());
    for call in [&in_words, &yes_or_no] {
        assert_eq!(
            did_not_happen_because(bench.runner.carry_out(call).await),
            "It is resting."
        );
    }
    bench.ai.never_answers.store(true, Ordering::SeqCst);
    assert_eq!(
        did_not_happen_because(bench.runner.carry_out(&within(in_words, 50)).await),
        "The AI did not answer in the time this step was given."
    );
}

#[tokio::test]
async fn without_an_ai_a_question_says_where_to_choose_one() {
    let is_rent_due = AiAsk {
        question: "Is anything due?",
        text: "Rent",
        said: &[],
        answers: AiAnswers::InWords,
    };
    let nobody = ChosenForChats {
        chosen: None,
        otherwise: None,
    };
    let why = nobody.ask(is_rent_due).await.unwrap_err();
    assert_eq!(
        why,
        "No AI is ready to answer. Choose one in Models, then try again."
    );
    let not_ready = ChosenForChats {
        chosen: Some(Arc::new(tokio::sync::RwLock::new(
            crate::models::ModelExecution::Unavailable("key sk-123 was refused".to_owned()),
        ))),
        otherwise: None,
    };
    let said = not_ready.ask(is_rent_due).await;
    assert_eq!(said, Err(why));
}

#[test]
fn the_runner_and_the_catalogue_agree_on_which_actions_only_read() {
    for action in BuiltinAction::ALL {
        let spec = action.spec();
        let by_the_catalogue =
            spec.class() == EffectClass::Reads && (!spec.leaves_computer() || action.asks_the_ai());
        assert_eq!(only_looks(action), by_the_catalogue, "{action:?}");
    }
    let reads = BuiltinAction::ALL
        .into_iter()
        .filter(|action| only_looks(*action))
        .count();
    assert_eq!(reads, 4);
}

#[tokio::test]
async fn a_trial_run_has_nothing_but_a_read_carried_out() {
    let bench = Bench::new();
    // A real run saves a note first, so a trial has one it could remove.
    let kept = save_note(40, "Kept", "By a real run");
    let note = note_of(&happened(bench.runner.carry_out(&kept).await));
    bench.sent_to_window();
    let before = bench.everything();
    let calls = one_of_each(&note);

    for call in &calls {
        let outcome = bench.runner.carry_out(&tried(call.clone())).await;
        if only_reads(call) {
            happened(outcome);
        } else {
            assert_eq!(
                did_not_happen_because(outcome),
                ONLY_TRIED_WORDS,
                "{}",
                call.action
            );
        }
    }
    // What a call says of itself does not matter: one that claims to be a
    // read, and names an action that changes something, is refused too.
    for call in calls.iter().filter(|call| !only_reads(call)) {
        let mut claims_to_read = tried(call.clone());
        claims_to_read.class = EffectClass::Reads;
        claims_to_read.leaves_computer = false;
        assert_eq!(
            did_not_happen_because(bench.runner.carry_out(&claims_to_read).await),
            ONLY_TRIED_WORDS,
            "{}",
            call.action
        );
    }
    // And an action nobody has described is done for nobody.
    let mut unknown = tried(notify(9, "Hello", "There"));
    unknown.action = ActionName::from("message.send");
    did_not_happen_because(bench.runner.carry_out(&unknown).await);

    // Give the inbox, the chats and the notes time to do anything they had
    // been asked to. They were asked nothing.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let after = bench.everything();
    // Only the two reads reached the files port, each marked as a trial's.
    assert_eq!(after.reached_the_files, ["files.list", "files.read_text"]);
    assert!(
        bench
            .files
            .carried_out
            .lock()
            .unwrap()
            .iter()
            .all(|call| call.trial)
    );
    // Nothing else is as much as one letter different: not the inbox, not a
    // chat, not a note, not a removed note.
    assert_eq!(
        Everything {
            reached_the_files: Vec::new(),
            ..after
        },
        before
    );
    assert_eq!(bench.sent_to_window(), [] as [Event; 0]);

    // The same calls from a real run are carried out as they always were.
    for call in &calls {
        happened(bench.runner.carry_out(call).await);
    }
    let real = bench.everything();
    assert_eq!(real.inbox.items().len(), before.inbox.items().len() + 1);
    assert_eq!(real.chats.len(), before.chats.len() + 1);
    assert!(bench.shelf.thread("tidy-invoices").is_some());
    // One note saved, and the one the earlier run saved removed.
    assert!(real.notes.contains_key(&note_id(&key(3))));
    assert!(!real.notes.contains_key(&note));
    assert!(real.removed.contains_key(&note));
    assert_eq!(real.reached_the_files.len(), 2 + 7);
}

#[tokio::test]
async fn a_trial_run_that_asks_whether_a_call_happened_is_answered_without_a_look() {
    let bench = Bench::new();
    // A real run saved this note, so a look for it would find it.
    let saved = save_note(3, "Weekly summary", "Nothing new");
    let note = note_of(&happened(bench.runner.carry_out(&saved).await));
    happened(bench.runner.already_happened(&saved).await);
    let before = bench.everything();

    for call in one_of_each(&note) {
        let action = call.action.clone();
        assert_eq!(
            cannot_tell_because(bench.runner.already_happened(&tried(call)).await),
            "This was only a test run, so Sovra changed nothing and has nothing to look for.",
            "{action}"
        );
    }
    // The files port was never asked, and nothing moved.
    assert_eq!(bench.everything(), before);
    assert_eq!(before.asked_of_the_files, 0);
    // A real run that asks about a file action still reaches the port.
    bench.runner.already_happened(&file_calls().remove(2)).await;
    assert_eq!(bench.everything().asked_of_the_files, 1);
}

#[tokio::test]
async fn only_an_action_that_writes_a_file_is_cleared_up_after() {
    let bench = Bench::new();
    let calls = || {
        file_calls().into_iter().chain([
            notify(1, "Hello", "There"),
            say(2, "Hello"),
            save_note(3, "Hello", "There"),
            remove_note("run-1", 4, "note-1"),
        ])
    };
    for call in calls() {
        bench.runner.clear_away(&call).await;
        // Nothing was written for a trial run.
        bench.runner.clear_away(&tried(call)).await;
    }
    assert_eq!(
        *bench.files.cleared.lock().unwrap(),
        ["files.copy", "files.move", "files.move_back"]
    );
    // What falls over there does not reach the run.
    bench.files.falls_over.store(true, Ordering::SeqCst);
    for call in calls() {
        bench.runner.clear_away(&call).await;
    }
}
