//! Persist, tick, and dispatch local schedules. Core stays clock-free; this
//! module owns the sleep-until-next loop and the JSON file.
//!
//! Three things keep a saved task from being lost or doubled. One running copy
//! of the app owns the book at a time (an OS lock beside the file). Every save
//! is flushed to disk before it replaces the last one, and the last one is kept
//! as a backup. A timed send that fails for a passing reason stays an open run
//! and goes out again; the rules for that are pure and live in `sovra-core`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde_json::json;
use sovra_adk::{ScheduleTools, SearchClient};
use sovra_core::connections::{ConnectionCommand, SyncedGroup};
use sovra_core::people::PeopleBook;
use sovra_core::{
    AttemptOutcome, AttemptVerdict, Command, DueFire, Event, FailureKind, ScheduleBook,
    ScheduleCommand, ScheduleError, ScheduleEvent, ScheduleStore, Timestamp, complete_run,
    create_in_book, create_research_in_book, create_send_in_book, delete_in_book, due_retries,
    finish_attempt, next_retry_at, pause_in_book, pin_run_text, recover_runs, resume_in_book,
    run_now_in_book, snapshot_event, take_fresh_feature, tick,
};
use tokio::sync::RwLock;
use tokio::sync::oneshot;

enum Message {
    Command {
        command: ScheduleCommand,
        reply: Option<oneshot::Sender<Result<ScheduleBook, String>>>,
    },
    RunFinished {
        session_id: String,
        succeeded: bool,
    },
}

/// What a second copy of the app says instead of running the same tasks again.
const STANDBY: &str = "Schedules are running in another Sovra window on this computer. \
Close that window to manage them here.";
/// How often a copy without the book checks whether the owner has gone.
const CLAIM_RETRY: Duration = Duration::from_secs(5);

/// JSON file behind [`ScheduleStore`]. Missing files start empty.
#[derive(Debug)]
pub struct JsonScheduleStore {
    path: PathBuf,
    /// The open lock file while this process owns the book. The OS drops the
    /// lock when the process ends, however it ends.
    lock: std::sync::Mutex<Option<std::fs::File>>,
}

impl JsonScheduleStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lock: std::sync::Mutex::new(None),
        }
    }

    fn sibling(&self, extension: &str) -> PathBuf {
        let mut path = self.path.clone();
        path.set_extension(extension);
        path
    }

    fn prepare_folder(&self) -> Result<(), ScheduleError> {
        match self.path.parent() {
            Some(parent) => std::fs::create_dir_all(parent).map_err(|error| {
                ScheduleError(format!("Could not prepare the schedules folder: {error}"))
            }),
            None => Ok(()),
        }
    }

    /// Sets an unreadable book aside under its own name, so the next save
    /// cannot overwrite the only copy of what the person had scheduled.
    fn set_aside(&self, bytes: &[u8]) -> Option<PathBuf> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis());
        let kept = self.sibling(&format!("unreadable-{stamp}.json"));
        std::fs::write(&kept, bytes).ok().map(|()| kept)
    }
}

impl ScheduleStore for JsonScheduleStore {
    fn load(&self) -> Result<ScheduleBook, ScheduleError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ScheduleBook::default());
            }
            Err(error) => {
                return Err(ScheduleError(format!(
                    "Could not open saved schedules: {error}"
                )));
            }
        };
        let error = match serde_json::from_slice(&bytes) {
            Ok(book) => return Ok(book),
            Err(error) => error,
        };
        let kept = self.set_aside(&bytes);
        tracing::error!(
            %error,
            kept = ?kept,
            "saved schedules could not be read; trying the previous save"
        );
        let backup = std::fs::read(self.sibling("json.bak"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ScheduleBook>(&bytes).ok());
        match backup {
            Some(book) => {
                tracing::warn!(
                    schedules = book.schedules.len(),
                    "restored schedules from the previous save"
                );
                Ok(book)
            }
            None => Err(ScheduleError(match kept {
                Some(kept) => format!(
                    "Could not read saved schedules: {error}. The unreadable file was kept as {}.",
                    kept.display()
                ),
                None => format!("Could not read saved schedules: {error}"),
            })),
        }
    }

    fn save(&self, book: &ScheduleBook) -> Result<(), ScheduleError> {
        use std::io::Write as _;
        self.prepare_folder()?;
        let bytes = serde_json::to_vec_pretty(book)
            .map_err(|error| ScheduleError(format!("Could not save schedules: {error}")))?;
        let written = |error| ScheduleError(format!("Could not write schedules: {error}"));
        let tmp = self.sibling("json.tmp");
        // Flushed to the disk before it takes the old book's place: a rename
        // alone can leave an empty file behind after a power cut or a full disk.
        let mut file = std::fs::File::create(&tmp).map_err(written)?;
        file.write_all(&bytes).map_err(written)?;
        file.sync_all().map_err(written)?;
        drop(file);
        // Keep the book being replaced. If the new one is ever unreadable, the
        // loader falls back to this. A failed copy must not block the save.
        if self.path.is_file()
            && let Err(error) = std::fs::copy(&self.path, self.sibling("json.bak"))
        {
            tracing::warn!(%error, "could not keep the previous schedules save");
        }
        std::fs::rename(&tmp, &self.path).map_err(|error| {
            ScheduleError(format!("Could not replace saved schedules: {error}"))
        })?;
        sync_folder(&self.path);
        Ok(())
    }

    fn claim(&self) -> Result<bool, ScheduleError> {
        let mut held = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if held.is_some() {
            return Ok(true);
        }
        self.prepare_folder()?;
        let opened = |error| ScheduleError(format!("Could not open the schedules lock: {error}"));
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.sibling("lock"))
            .map_err(opened)?;
        match file.try_lock() {
            Ok(()) => {
                *held = Some(file);
                Ok(true)
            }
            Err(std::fs::TryLockError::WouldBlock) => Ok(false),
            Err(std::fs::TryLockError::Error(error)) => Err(opened(error)),
        }
    }
}

/// Makes the rename itself durable. Not every filesystem lets a folder be
/// flushed, and the rename has already happened, so a failure here is not a
/// failed save.
fn sync_folder(path: &Path) {
    if let Some(parent) = path.parent()
        && let Ok(folder) = std::fs::File::open(parent)
    {
        let _ = folder.sync_all();
    }
}

/// In-memory store used by tests and sessions without a file.
#[derive(Debug, Default)]
pub struct MemoryScheduleStore {
    book: std::sync::Mutex<ScheduleBook>,
}

impl ScheduleStore for MemoryScheduleStore {
    fn load(&self) -> Result<ScheduleBook, ScheduleError> {
        Ok(self
            .book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone())
    }

    fn save(&self, book: &ScheduleBook) -> Result<(), ScheduleError> {
        *self
            .book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = book.clone();
        Ok(())
    }
}

pub(crate) struct SchedulesRuntime {
    messages: Sender<Message>,
    /// How runs ended. Unbounded, because a result that is dropped when the
    /// command queue is full would leave its run open for good; there is at
    /// most one result per run going out.
    results: Sender<Message>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
    tap: tokio::task::JoinHandle<()>,
}

impl SchedulesRuntime {
    #[expect(
        clippy::too_many_arguments,
        reason = "the schedule worker is wired once from the composition root; each dependency stays a separate argument"
    )]
    pub(crate) fn start(
        store: Option<Arc<dyn ScheduleStore>>,
        events: Sender<Event>,
        commands_tx: Sender<Command>,
        tz_offset_minutes: i32,
        handle: &tokio::runtime::Handle,
        groups: Arc<RwLock<Vec<SyncedGroup>>>,
        people: Arc<RwLock<PeopleBook>>,
        search: SearchClient,
    ) -> (Self, Sender<Event>) {
        let store = store.unwrap_or_else(|| Arc::new(MemoryScheduleStore::default()));
        let (messages, inbox) = async_channel::bounded(64);
        let (results, outcomes) = async_channel::unbounded();
        let (tapped_tx, tapped_rx) = async_channel::unbounded();
        let worker = Worker {
            store,
            owner: false,
            book: ScheduleBook::default(),
            events: events.clone(),
            commands_tx,
            tz_offset_minutes,
            groups,
            people,
            search,
        };
        let task = handle.spawn(worker.run(inbox, outcomes));
        let tap_inbox = results.clone();
        let tap = handle.spawn(tap_agent_lifecycle(tapped_rx, events, tap_inbox));
        (
            Self {
                messages,
                results,
                events: tapped_tx.clone(),
                task,
                tap,
            },
            tapped_tx,
        )
    }

    pub(crate) fn run_finished(&self, session_id: String, succeeded: bool) {
        let _ = self.results.try_send(Message::RunFinished {
            session_id,
            succeeded,
        });
    }

    pub(crate) fn send(&self, command: ScheduleCommand) {
        if matches!(command, ScheduleCommand::FinishRun { .. }) {
            let _ = self.results.try_send(Message::Command {
                command,
                reply: None,
            });
            return;
        }
        if self
            .messages
            .try_send(Message::Command {
                command,
                reply: None,
            })
            .is_err()
        {
            let _ = self.events.try_send(Event::Schedule(ScheduleEvent::Error(
                "Too many schedule updates are pending. Wait briefly and try again.".into(),
            )));
        }
    }

    pub(crate) fn tools(&self) -> ScheduleTools {
        let messages = self.messages.clone();
        ScheduleTools::from_fn(move |command| {
            let messages = messages.clone();
            async move {
                let (reply, wait) = oneshot::channel();
                messages
                    .send(Message::Command {
                        command,
                        reply: Some(reply),
                    })
                    .await
                    .map_err(|_| "Schedules are not running in this session.".to_owned())?;
                let book = wait
                    .await
                    .map_err(|_| "The schedule helper stopped unexpectedly.".to_owned())??;
                Ok(json!({
                    "ok": true,
                    "schedules": book.schedules.iter().map(|item| json!({
                        "id": item.id,
                        "name": item.name,
                        "cadence": item.cadence_label(),
                        "status": item.status.label(),
                        "next_run": item.next_run_label(now()),
                        "prompt": item.prompt,
                        "send": item.send.as_ref().map(|send| json!({
                            "channel": send.channel,
                            "recipient": send.recipient,
                            "text": send.text,
                            "alternatives": send.alternatives,
                            "stops_after_last": send.stop_after_last,
                            "messages_left": send.remaining(),
                        })),
                        "research": item.research.as_ref().map(|research| json!({
                            "channel": research.channel,
                            "recipient": research.recipient,
                            "query": research.query,
                        })),
                    })).collect::<Vec<_>>(),
                }))
            }
        })
    }
}

impl Drop for SchedulesRuntime {
    fn drop(&mut self) {
        self.task.abort();
        self.tap.abort();
    }
}

async fn tap_agent_lifecycle(
    incoming: Receiver<Event>,
    outgoing: Sender<Event>,
    inbox: Sender<Message>,
) {
    while let Ok(event) = incoming.recv().await {
        match &event {
            Event::AgentCompleted { session_id } => {
                let _ = inbox
                    .send(Message::RunFinished {
                        session_id: session_id.clone(),
                        succeeded: true,
                    })
                    .await;
            }
            Event::AgentError { session_id, .. } => {
                let _ = inbox
                    .send(Message::RunFinished {
                        session_id: session_id.clone(),
                        succeeded: false,
                    })
                    .await;
            }
            _ => {}
        }
        if outgoing.send(event).await.is_err() {
            break;
        }
    }
}

struct Worker {
    store: Arc<dyn ScheduleStore>,
    /// Whether this running copy owns the book. A copy that does not shows the
    /// saved tasks but never fires or saves.
    owner: bool,
    book: ScheduleBook,
    events: Sender<Event>,
    commands_tx: Sender<Command>,
    tz_offset_minutes: i32,
    /// Groups the connections actor has stored. Create reads this; it does not send.
    groups: Arc<RwLock<Vec<SyncedGroup>>>,
    /// Saved people a timed message may name by any part of the name.
    people: Arc<RwLock<PeopleBook>>,
    search: SearchClient,
}

impl Worker {
    /// Tries to become the one copy that runs these schedules, and on success
    /// loads the book and settles runs a previous session left open.
    ///
    /// `announce` publishes the loaded tasks. A copy that takes over later must
    /// tell its page; at startup the page asks for them itself.
    async fn take_charge(&mut self, announce: bool) {
        let store = self.store.clone();
        match tokio::task::spawn_blocking(move || store.claim()).await {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) | Err(_) => return,
            Ok(Err(error)) => {
                // A lock that cannot even be opened must not stop schedules from
                // running at all. Carry on as the owner and say what happened.
                tracing::warn!(%error, "schedules lock unavailable; running without it");
            }
        }
        self.owner = true;
        self.load_book().await;
        tracing::info!(
            schedules = self.book.schedules.len(),
            runs = self.book.runs.len(),
            "schedules loaded"
        );
        if recover_runs(&mut self.book, now())
            && let Err(error) = self.persist().await
        {
            self.report_error(error).await;
        }
        if announce {
            self.publish_snapshot().await;
        }
    }

    async fn load_book(&mut self) {
        let store = self.store.clone();
        match tokio::task::spawn_blocking(move || store.load()).await {
            Ok(Ok(book)) => self.book = book,
            Ok(Err(error)) => {
                tracing::error!(%error, "saved schedules could not be loaded");
                self.report_error(error.to_string()).await;
            }
            Err(_) => {
                self.report_error("Could not load saved schedules.".into())
                    .await;
            }
        }
    }

    async fn run(mut self, inbox: Receiver<Message>, outcomes: Receiver<Message>) {
        self.take_charge(false).await;
        if !self.owner {
            tracing::warn!("another Sovra window runs the schedules; this one only shows them");
            self.load_book().await;
        }
        let mut retry_at: Option<tokio::time::Instant> = None;
        // A fixed moment, not a fresh wait per loop: commands arriving more
        // often than the wait would otherwise put the next check off for ever.
        let mut claim_at = tokio::time::Instant::now() + CLAIM_RETRY;
        loop {
            if !self.owner {
                tokio::select! {
                    message = inbox.recv() => {
                        let Ok(message) = message else { break };
                        self.handle(message).await;
                    }
                    // A copy that fires nothing has no runs to close.
                    outcome = outcomes.recv() => if outcome.is_err() { break },
                    () = tokio::time::sleep_until(claim_at) => {
                        self.take_charge(true).await;
                        claim_at = tokio::time::Instant::now() + CLAIM_RETRY;
                    }
                }
                continue;
            }
            let wait = next_wake(&self.book, now()).max(retry_at.map_or(Duration::ZERO, |at| {
                at.saturating_duration_since(tokio::time::Instant::now())
            }));
            tokio::select! {
                // Results first: a run that has ended must be closed before a
                // tick decides whether its task is still busy.
                biased;
                outcome = outcomes.recv() => {
                    let Ok(outcome) = outcome else { break };
                    self.handle(outcome).await;
                }
                message = inbox.recv() => {
                    let Ok(message) = message else { break };
                    self.handle(message).await;
                }
                () = tokio::time::sleep(wait) => {
                    if let Err(error) = self.apply_tick(now()).await {
                        self.report_error(error).await;
                        self.publish_snapshot().await;
                        // A due task stays due after a failed write. Avoid hammering
                        // unavailable storage while still accepting manual commands.
                        retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(30));
                    } else {
                        retry_at = None;
                    }
                }
            }
        }
    }

    async fn handle(&mut self, message: Message) {
        match message {
            Message::RunFinished {
                session_id,
                succeeded,
            } => {
                if self.owner
                    && complete_run(&mut self.book, &session_id, succeeded, None, now())
                    && let Err(error) = self.persist_and_snapshot().await
                {
                    // The reply already finished; retain its truthful in-memory status.
                    self.report_error(error).await;
                    self.publish_snapshot().await;
                }
            }
            Message::Command { command, reply } => {
                let result = self.apply_command(command).await;
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
        }
    }

    async fn apply_command(&mut self, command: ScheduleCommand) -> Result<ScheduleBook, String> {
        if !self.owner {
            // Show what is saved, and change nothing: the owning copy would
            // overwrite it, or both copies would send the same message.
            if command == ScheduleCommand::Load {
                self.load_book().await;
                self.publish_snapshot().await;
                return Ok(self.book.clone());
            }
            self.report_error(STANDBY.into()).await;
            return Err(STANDBY.into());
        }
        // How a send ended is a fact, not a request. It stays true in memory
        // even when the disk refuses the save, so the run is not left open.
        let is_result = matches!(command, ScheduleCommand::FinishRun { .. });
        let previous = self.book.clone();
        let result = self.apply_command_inner(command).await;
        if let Err(error) = &result {
            if !is_result {
                self.book = previous;
            }
            self.report_error(error.clone()).await;
            self.publish_snapshot().await;
        }
        result
    }

    async fn apply_command_inner(
        &mut self,
        command: ScheduleCommand,
    ) -> Result<ScheduleBook, String> {
        let at = now();
        let mut created = None;
        match command {
            ScheduleCommand::Load => {
                self.publish_snapshot().await;
                return Ok(self.book.clone());
            }
            ScheduleCommand::Create {
                name,
                cadence,
                prompt,
                send,
            } => {
                created = Some(
                    match send {
                        Some(send) => {
                            let people = self.people.read().await.clone();
                            let groups = self.groups.read().await.clone();
                            create_send_in_book(
                                &mut self.book,
                                &people,
                                &groups,
                                &name,
                                &cadence,
                                &prompt,
                                send,
                                at,
                                self.tz_offset_minutes,
                            )
                        }
                        None => create_in_book(
                            &mut self.book,
                            &name,
                            &cadence,
                            &prompt,
                            None,
                            at,
                            self.tz_offset_minutes,
                        ),
                    }
                    .map_err(|error| error.to_string())?,
                );
            }
            ScheduleCommand::CreateResearch {
                name,
                cadence,
                prompt,
                request,
            } => {
                let people = self.people.read().await.clone();
                let groups = self.groups.read().await.clone();
                created = Some(
                    create_research_in_book(
                        &mut self.book,
                        &name,
                        &cadence,
                        &prompt,
                        request,
                        &people,
                        &groups,
                        at,
                        self.tz_offset_minutes,
                    )
                    .map_err(|error| error.to_string())?,
                );
            }
            ScheduleCommand::Pause { id } => {
                pause_in_book(&mut self.book, &id).map_err(|error| error.to_string())?;
            }
            ScheduleCommand::Resume { id } => {
                resume_in_book(&mut self.book, &id, at).map_err(|error| error.to_string())?;
            }
            ScheduleCommand::Delete { id } => {
                let _ = delete_in_book(&mut self.book, &id);
            }
            ScheduleCommand::RunNow { id, session_id } => {
                match run_now_in_book(&mut self.book, &id, session_id, at) {
                    Ok(Some(fire)) => {
                        self.persist_and_snapshot().await?;
                        self.dispatch_fire(fire).await;
                        return Ok(self.book.clone());
                    }
                    Ok(None) => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            ScheduleCommand::Tick { now } => {
                self.apply_tick(now).await?;
                return Ok(self.book.clone());
            }
            ScheduleCommand::FinishRun {
                session_id,
                outcome,
            } => {
                if !self.finish_run(&session_id, outcome, at).await {
                    return Ok(self.book.clone());
                }
            }
        }
        self.persist_and_snapshot().await?;
        if let Some(schedule) = created {
            let _ = self
                .events
                .send(Event::Schedule(ScheduleEvent::Created {
                    schedule: Box::new(schedule),
                }))
                .await;
        }
        Ok(self.book.clone())
    }

    /// Records how one attempt of a timed send ended. Returns whether the book
    /// changed.
    async fn finish_run(
        &mut self,
        session_id: &str,
        outcome: AttemptOutcome,
        at: Timestamp,
    ) -> bool {
        let failure = match &outcome {
            AttemptOutcome::Sent => None,
            AttemptOutcome::Failed { reason, .. } => Some(reason.clone()),
        };
        match finish_attempt(&mut self.book, session_id, outcome, at) {
            AttemptVerdict::Unknown => {
                tracing::debug!(session_id, "result for a run that is not going out");
                false
            }
            AttemptVerdict::Retry { at: retry } => {
                tracing::warn!(
                    session_id,
                    reason = failure.as_deref().unwrap_or_default(),
                    retry_in_ms = retry.0.saturating_sub(at.0),
                    "scheduled send failed; it will go out again"
                );
                true
            }
            AttemptVerdict::Finished => {
                match failure {
                    None => tracing::info!(session_id, "scheduled send confirmed"),
                    Some(reason) => {
                        tracing::error!(session_id, %reason, "scheduled send given up");
                        let name = self.run_name(session_id);
                        self.report_error(format!("“{name}” was not sent. {reason}"))
                            .await;
                    }
                }
                true
            }
        }
    }

    fn run_name(&self, session_id: &str) -> String {
        self.book
            .runs
            .iter()
            .rev()
            .find(|run| run.session_id == session_id)
            .and_then(|run| {
                self.book
                    .schedules
                    .iter()
                    .find(|item| item.id == run.schedule_id)
            })
            .map_or_else(|| "A timed message".to_owned(), |item| item.name.clone())
    }

    /// Fires what is due, and sends again what was waiting to retry. Nothing is
    /// dispatched until the book that records it has been saved.
    async fn apply_tick(&mut self, at: Timestamp) -> Result<(), String> {
        let previous = self.book.clone();
        let effect = tick(&mut self.book, at);
        let retries = due_retries(&mut self.book, at);
        if self.book == previous {
            return Ok(());
        }
        if let Err(error) = self.persist_and_snapshot().await {
            self.book = previous;
            return Err(error);
        }
        for skipped in &effect.skipped {
            tracing::warn!(schedule_id = %skipped, "schedule skipped; its last run is still going");
        }
        for fire in effect.fire.into_iter().chain(retries) {
            self.dispatch_fire(fire).await;
        }
        Ok(())
    }

    async fn dispatch_fire(&mut self, fire: DueFire) {
        tracing::info!(
            schedule_id = %fire.schedule_id,
            session_id = %fire.session_id,
            attempt = fire.attempt,
            "schedule fired"
        );
        let _ = self
            .events
            .send(Event::Schedule(ScheduleEvent::Fired {
                schedule_id: fire.schedule_id.clone(),
                session_id: fire.session_id.clone(),
                name: fire.name.clone(),
            }))
            .await;
        if let Some(research) = fire.research.clone() {
            if research.recipient.starts_with("person:") {
                self.dispatch_person_feature(fire, research).await;
            } else {
                self.dispatch_research_summary(fire, research).await;
            }
            return;
        }
        let command = match fire.send {
            Some(send) => Command::Connections(ConnectionCommand::SendScheduled {
                session_id: fire.session_id,
                channel: send.channel,
                recipient: send.recipient,
                text: send.text,
                wire_id: fire.wire_id,
            }),
            None => Command::RunPrompt {
                context: None,
                session_id: fire.session_id,
                prompt: fire.prompt,
            },
        };
        let _ = self.commands_tx.send(command).await;
    }

    /// A saved person gets one finding this job has not already sent.
    async fn dispatch_person_feature(&mut self, fire: DueFire, research: sovra_core::ResearchSend) {
        let ranked = match self.search.ranked(&research.query).await {
            Ok(ranked) => ranked,
            Err(error) => {
                self.retry_failed_lookup(&fire.session_id, error).await;
                return;
            }
        };
        let Some(text) = take_fresh_feature(&mut self.book, &fire.schedule_id, &ranked) else {
            self.finish_research_without_send(&fire.session_id, "Nothing new to send.".into())
                .await;
            return;
        };
        // The finding is now marked as sent. Keep its words on the run, so a
        // retry sends this same finding and does not spend another one.
        pin_run_text(
            &mut self.book,
            &fire.session_id,
            sovra_core::ScheduledSend {
                channel: research.channel,
                recipient: research.recipient.clone(),
                text: text.clone(),
                alternatives: Vec::new(),
                stop_after_last: false,
            },
        );
        if let Err(error) = self.persist().await {
            if let Some(saved) = self
                .book
                .schedules
                .iter_mut()
                .find(|item| item.id == fire.schedule_id)
                .and_then(|item| item.research.as_mut())
            {
                saved.sent.pop();
            }
            self.report_error(error).await;
            self.finish_research_without_send(&fire.session_id, "Could not save schedules.".into())
                .await;
            return;
        }
        let _ = self
            .commands_tx
            .send(Command::Connections(ConnectionCommand::SendScheduled {
                session_id: fire.session_id,
                channel: research.channel,
                recipient: research.recipient,
                text,
                wire_id: None,
            }))
            .await;
    }

    /// A group still gets one short note that can mention several findings.
    async fn dispatch_research_summary(
        &mut self,
        fire: DueFire,
        research: sovra_core::ResearchSend,
    ) {
        match self.search.digest(&research.query).await {
            Ok(summary) => {
                let _ = self
                    .commands_tx
                    .send(Command::Connections(ConnectionCommand::SendScheduled {
                        session_id: fire.session_id,
                        channel: research.channel,
                        recipient: research.recipient,
                        text: summary,
                        // The note is written afresh each time, so an
                        // earlier attempt's id does not belong to it.
                        wire_id: None,
                    }))
                    .await;
            }
            Err(error) => self.retry_failed_lookup(&fire.session_id, error).await,
        }
    }

    /// A lookup that failed sent nothing, so it is worth another try.
    async fn retry_failed_lookup(&mut self, session_id: &str, error: String) {
        let outcome = AttemptOutcome::Failed {
            reason: error,
            kind: FailureKind::Transient,
            wire_id: None,
        };
        self.finish_run(session_id, outcome, now()).await;
        if let Err(error) = self.persist().await {
            self.report_error(error).await;
        }
        self.publish_snapshot().await;
    }

    async fn finish_research_without_send(&mut self, session_id: &str, error: String) {
        complete_run(&mut self.book, session_id, false, Some(error), now());
        if let Err(error) = self.persist().await {
            self.report_error(error).await;
        }
        self.publish_snapshot().await;
    }

    async fn persist(&self) -> Result<(), String> {
        let store = self.store.clone();
        let book = self.book.clone();
        tokio::task::spawn_blocking(move || store.save(&book))
            .await
            .map_err(|_| "Could not save schedules.".to_owned())?
            .map_err(|error| error.to_string())
    }

    async fn report_error(&self, message: String) {
        let _ = self
            .events
            .send(Event::Schedule(ScheduleEvent::Error(message)))
            .await;
    }

    async fn persist_and_snapshot(&self) -> Result<(), String> {
        self.persist().await?;
        self.publish_snapshot().await;
        Ok(())
    }

    async fn publish_snapshot(&self) {
        let _ = self
            .events
            .send(Event::Schedule(snapshot_event(&self.book)))
            .await;
    }
}

fn next_wake(book: &ScheduleBook, at: Timestamp) -> Duration {
    let next = book
        .schedules
        .iter()
        .filter(|item| item.status == sovra_core::ScheduleStatus::Active)
        .map(|item| item.next_run_at.0)
        .chain(next_retry_at(book).map(|retry| retry.0))
        .min();
    match next {
        Some(due) if due <= at.0 => Duration::from_millis(50),
        Some(due) => {
            let wait = u64::try_from((due - at.0).min(60_000)).unwrap_or(60_000);
            Duration::from_millis(wait.max(50))
        }
        None => Duration::from_secs(60),
    }
}

fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| {
            i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
        });
    Timestamp(millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "sovra-sched-{tag}-{}-{}",
                std::process::id(),
                now().0
            ));
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }

        fn book(&self) -> PathBuf {
            self.0.join("schedules.json")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn book_with(name: &str) -> ScheduleBook {
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            name,
            "every hour",
            "Say hello",
            None,
            Timestamp(0),
            0,
        )
        .expect("create");
        book
    }

    #[test]
    fn only_one_store_owns_the_book_and_the_next_takes_over_when_it_goes() {
        let dir = TempDir::new("lock");
        let first = JsonScheduleStore::new(dir.book());
        let second = JsonScheduleStore::new(dir.book());
        assert!(first.claim().expect("claim"));
        assert!(first.claim().expect("claim"), "the owner stays the owner");
        assert!(
            !second.claim().expect("claim"),
            "a second copy must not run the same schedules"
        );
        drop(first);
        assert!(
            second.claim().expect("claim"),
            "the lock goes with its owner"
        );
    }

    #[test]
    fn an_unreadable_book_is_set_aside_and_the_previous_save_is_loaded() {
        let dir = TempDir::new("backup");
        let store = JsonScheduleStore::new(dir.book());
        store.save(&book_with("First")).expect("save");
        let mut two = book_with("First");
        create_in_book(
            &mut two,
            "Second",
            "every hour",
            "Say hello",
            None,
            Timestamp(0),
            0,
        )
        .expect("create");
        store.save(&two).expect("save");
        // A full disk or a crash mid-write leaves an empty or cut-off file.
        std::fs::write(dir.book(), b"{\"schedules\": [{\"id\": ").expect("damage");

        let loaded = JsonScheduleStore::new(dir.book()).load().expect("backup");
        assert_eq!(loaded.schedules.len(), 1, "the save before the damaged one");
        assert_eq!(loaded.schedules[0].name, "First");
        let kept: Vec<_> = std::fs::read_dir(&dir.0)
            .expect("dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("schedules.unreadable-"))
            .collect();
        assert_eq!(kept.len(), 1, "the damaged file is kept for recovery");
        assert_eq!(
            std::fs::read(dir.0.join(&kept[0])).expect("kept"),
            b"{\"schedules\": [{\"id\": "
        );
    }

    #[test]
    fn an_unreadable_book_with_no_backup_is_reported_and_never_overwritten_unseen() {
        let dir = TempDir::new("nobackup");
        std::fs::write(dir.book(), b"not json").expect("damage");
        let error = JsonScheduleStore::new(dir.book())
            .load()
            .expect_err("nothing readable");
        assert!(
            error.to_string().contains("schedules.unreadable-"),
            "{error}"
        );
        let kept = std::fs::read_dir(&dir.0)
            .expect("dir")
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("schedules.unreadable-")
            });
        assert!(kept);
    }

    #[test]
    fn a_wake_is_planned_for_a_waiting_retry_as_well_as_the_next_task() {
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Note",
            "in 10 minutes",
            "Send a note",
            Some(sovra_core::ScheduledSend {
                channel: sovra_core::connections::ChannelKind::WhatsApp,
                recipient: "+447700900123".into(),
                text: "hello".into(),
                alternatives: Vec::new(),
                stop_after_last: false,
            }),
            Timestamp(0),
            0,
        )
        .expect("create");
        let due = Timestamp(600_000);
        let fire = tick(&mut book, due).fire.pop().expect("due");
        // The one-off is spent, so only the retry can wake the scheduler.
        assert_eq!(next_wake(&book, due), Duration::from_secs(60));
        let offline = AttemptOutcome::Failed {
            reason: "offline".into(),
            kind: FailureKind::Transient,
            wire_id: None,
        };
        let AttemptVerdict::Retry { at } =
            finish_attempt(&mut book, &fire.session_id, offline, due)
        else {
            panic!("retry")
        };
        let wait = next_wake(&book, due);
        assert_eq!(
            wait,
            Duration::from_millis(u64::try_from(at.0 - due.0).unwrap())
        );
        assert!(wait <= Duration::from_secs(6), "{wait:?}");
    }

    #[test]
    fn missing_file_loads_an_empty_book() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-sched-store-{}-{}",
            std::process::id(),
            now().0
        ));
        let path = dir.join("schedules.json");
        let store = JsonScheduleStore::new(&path);
        let book = store.load().expect("empty");
        assert_eq!(book.schedules, Vec::new());
        let mut written = ScheduleBook::default();
        create_in_book(
            &mut written,
            "Weekday briefing",
            "every weekday at 9",
            "Say hello",
            None,
            Timestamp(0),
            0,
        )
        .expect("create");
        store.save(&written).expect("save");
        let loaded = JsonScheduleStore::new(&path).load().expect("reload");
        assert_eq!(loaded.schedules.len(), 1);
        assert_eq!(loaded.schedules[0].name, "Weekday briefing");
        let _ = std::fs::remove_dir_all(dir);
    }
}
