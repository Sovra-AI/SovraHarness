//! Persist, tick, and dispatch local schedules. Core stays clock-free; this
//! module owns the sleep-until-next loop and the JSON file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde_json::json;
use sovra_adk::{ScheduleTools, SearchClient};
use sovra_core::connections::{ConnectionCommand, SyncedGroup};
use sovra_core::{
    Command, DueFire, Event, LocalZone, ScheduleBook, ScheduleCommand, ScheduleError,
    ScheduleEvent, ScheduleStore, Timestamp, complete_run, create_in_book, create_research_in_book,
    delete_in_book, fail_stale_runs, pause_in_book, resume_in_book, run_now_in_book,
    snapshot_event, tick,
};
use tokio::sync::RwLock;
use tokio::sync::oneshot;

/// A scheduled search that has not answered by then is recorded as not finished.
const SEARCH_LIMIT: Duration = Duration::from_secs(120);

enum Message {
    Command {
        command: ScheduleCommand,
        reply: Option<oneshot::Sender<Result<(ScheduleBook, LocalZone), String>>>,
    },
    RunFinished {
        session_id: String,
        succeeded: bool,
        error: Option<String>,
    },
}

/// JSON file behind [`ScheduleStore`]. Missing files start empty.
///
/// One running Sovra owns the file at a time. A second copy on the same data
/// would run every task twice (and send every timed message twice) and save
/// over the first copy's tasks, so it is refused until the first one closes.
#[derive(Debug)]
pub struct JsonScheduleStore {
    path: PathBuf,
    state: std::sync::Mutex<FileState>,
}

#[derive(Debug, Default)]
struct FileState {
    /// Held open for as long as this store lives; the OS drops it with the process.
    lock: Option<std::fs::File>,
    /// The saved tasks were read (or there were none), so a save cannot wipe
    /// tasks this copy never saw.
    opened: bool,
}

const OPEN_ELSEWHERE: &str = "Sovra is already open in another window, and that one runs your \
    schedules. Close the other one to manage schedules here.";

impl JsonScheduleStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            state: std::sync::Mutex::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FileState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn hold_lock(&self, state: &mut FileState) -> Result<(), ScheduleError> {
        if state.lock.is_some() {
            return Ok(());
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                ScheduleError(format!("Could not prepare the schedules folder: {error}"))
            })?;
        }
        let mut lock_path = self.path.clone();
        lock_path.set_extension("lock");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|error| ScheduleError(format!("Could not open saved schedules: {error}")))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(ScheduleError(OPEN_ELSEWHERE.into()));
            }
            // Some shared folders cannot lock at all. Schedules still work
            // there; only the two-copies guard is missing.
            Err(std::fs::TryLockError::Error(error)) => {
                tracing::debug!(%error, "this folder cannot lock the schedules file");
            }
        }
        state.lock = Some(file);
        Ok(())
    }
}

impl ScheduleStore for JsonScheduleStore {
    fn load(&self) -> Result<ScheduleBook, ScheduleError> {
        let mut state = self.state();
        self.hold_lock(&mut state)?;
        match std::fs::read(&self.path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(book) => {
                    state.opened = true;
                    Ok(book)
                }
                Err(error) => {
                    // Move the damaged file aside, so the person's tasks can
                    // still be recovered by hand and the next start is clean.
                    // If it cannot be moved, nothing may be saved over it.
                    let copy = unreadable_copy_path(&self.path);
                    match std::fs::rename(&self.path, &copy) {
                        Ok(()) => {
                            state.opened = true;
                            Err(ScheduleError(format!(
                                "Saved schedules could not be read ({error}). A copy was kept at {}.",
                                copy.display()
                            )))
                        }
                        Err(copy_error) => Err(ScheduleError(format!(
                            "Saved schedules could not be read ({error}), and no copy could be \
                             kept ({copy_error}). Nothing will be changed."
                        ))),
                    }
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                state.opened = true;
                Ok(ScheduleBook::default())
            }
            Err(error) => Err(ScheduleError(format!(
                "Could not open saved schedules: {error}"
            ))),
        }
    }

    fn save(&self, book: &ScheduleBook) -> Result<(), ScheduleError> {
        let mut state = self.state();
        self.hold_lock(&mut state)?;
        if !state.opened {
            if self.path.exists() {
                return Err(ScheduleError(
                    "Your saved schedules could not be opened yet, so nothing was changed. \
                     Sovra will try again in a moment."
                        .into(),
                ));
            }
            state.opened = true;
        }
        let bytes = serde_json::to_vec_pretty(book)
            .map_err(|error| ScheduleError(format!("Could not save schedules: {error}")))?;
        let tmp = tmp_path(&self.path);
        write_synced(&tmp, &bytes)
            .map_err(|error| ScheduleError(format!("Could not write schedules: {error}")))?;
        std::fs::rename(&tmp, &self.path).map_err(|error| {
            ScheduleError(format!("Could not replace saved schedules: {error}"))
        })?;
        sync_folder(&self.path);
        Ok(())
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut tmp = path.to_owned();
    tmp.set_extension("json.tmp");
    tmp
}

/// A power cut between write and rename must not leave an empty schedules file.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// The rename itself lives in the folder, so a power cut straight after it
/// could bring the old file back unless the folder is flushed too. Best effort:
/// the save already succeeded, and Windows records a rename without this.
fn sync_folder(path: &Path) {
    #[cfg(unix)]
    if let Some(folder) = path.parent()
        && let Ok(folder) = std::fs::File::open(folder)
        && let Err(error) = folder.sync_all()
    {
        tracing::debug!(%error, "could not flush the schedules folder");
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn unreadable_copy_path(path: &Path) -> PathBuf {
    let mut copy = path.to_owned();
    copy.set_extension(format!("unreadable-{}.json", now().0));
    copy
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

/// What the scheduler reads from the rest of the runtime. It changes none of it.
pub(crate) struct Surroundings {
    pub(crate) zone_clock: ZoneClock,
    /// Groups the connections actor has stored. Create reads this; it does not send.
    pub(crate) groups: Arc<RwLock<Vec<SyncedGroup>>>,
    pub(crate) search: SearchClient,
    /// The skills switched on now, so a task naming one is checked before it is saved.
    pub(crate) skills: Arc<RwLock<Arc<sovra_core::skills::SkillCatalog>>>,
}

pub(crate) struct SchedulesRuntime {
    messages: Sender<Message>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
    tap: tokio::task::JoinHandle<()>,
    /// Runs the worker started by itself and that have not ended. Nobody is
    /// watching those, so their helper may read the tasks but not change them.
    unattended: OpenSessions,
}

impl SchedulesRuntime {
    pub(crate) fn start(
        store: Option<Arc<dyn ScheduleStore>>,
        events: Sender<Event>,
        commands_tx: Sender<Command>,
        handle: &tokio::runtime::Handle,
        surroundings: Surroundings,
    ) -> (Self, Sender<Event>) {
        let Surroundings {
            zone_clock,
            groups,
            search,
            skills,
        } = surroundings;
        let store = store.unwrap_or_else(|| Arc::new(MemoryScheduleStore::default()));
        let (messages, inbox) = async_channel::bounded(64);
        let (tapped_tx, tapped_rx) = async_channel::unbounded();
        let open_sessions = OpenSessions::default();
        let unattended = OpenSessions::default();
        let worker = Worker {
            open_sessions: open_sessions.clone(),
            unattended: unattended.clone(),
            store,
            book: ScheduleBook::default(),
            events: events.clone(),
            commands_tx,
            detected_zone: zone_clock(),
            zone_clock,
            told_zone_unknown: false,
            loaded: false,
            last_load_error: None,
            groups,
            search,
            skills,
            inbox: messages.clone(),
            searches: tokio::task::JoinSet::new(),
        };
        let task = handle.spawn(worker.run(inbox));
        let tap_inbox = messages.clone();
        let tap = handle.spawn(tap_agent_lifecycle(
            tapped_rx,
            events,
            tap_inbox,
            open_sessions,
        ));
        (
            Self {
                messages,
                events: tapped_tx.clone(),
                task,
                tap,
                unattended,
            },
            tapped_tx,
        )
    }

    /// Closes the scheduled run for `session_id`, if any, with a plain reason.
    pub(crate) fn run_finished(&self, session_id: String, succeeded: bool, error: Option<String>) {
        let _ = self.messages.try_send(Message::RunFinished {
            session_id,
            succeeded,
            error,
        });
    }

    pub(crate) fn send(&self, command: ScheduleCommand) {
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

    /// The schedule tools for the turn in `session_id`. A run a task started by
    /// itself may only read the list: it cannot add, start, pause or resume
    /// tasks, so one task can never grow into many while nobody is looking.
    pub(crate) fn tools_for(&self, session_id: &str) -> ScheduleTools {
        let unattended = self
            .unattended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(session_id);
        if unattended {
            self.tools().listing_only()
        } else {
            self.tools()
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
                let (book, zone) = wait
                    .await
                    .map_err(|_| "The schedule helper stopped unexpectedly.".to_owned())??;
                let at = now();
                Ok(json!({
                    "ok": true,
                    // Times below are on this clock, so "tomorrow" means the person's tomorrow.
                    "time_zone": zone.label(at),
                    "schedules": book.schedules.iter().map(|item| json!({
                        "id": item.id,
                        "name": item.name,
                        "cadence": item.cadence_label(),
                        "status": item.status.label(),
                        "next_run": item.next_run_label(at, &zone),
                        "prompt": item.prompt,
                        "send": item.send.as_ref().map(|send| json!({
                            "channel": send.channel,
                            "recipient": send.recipient,
                            "text": send.text,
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

/// Sessions of scheduled runs that have not ended, kept by the worker. Every
/// event of every chat passes the tap below; this lets an ordinary chat's
/// ending go straight through instead of waiting on the worker's queue.
type OpenSessions = Arc<std::sync::Mutex<std::collections::HashSet<String>>>;

async fn tap_agent_lifecycle(
    incoming: Receiver<Event>,
    outgoing: Sender<Event>,
    inbox: Sender<Message>,
    open_sessions: OpenSessions,
) {
    while let Ok(event) = incoming.recv().await {
        // Ordinary chat ends with the Agent events; deep research, coding and
        // team runs end with the AG-UI run events instead. A failure comes
        // first, and a closed run ignores a later ending.
        let ending = match &event {
            Event::AgentCompleted { session_id }
            | Event::AgUi {
                session_id,
                event: sovra_core::AgUiEvent::RunFinished { .. },
            } => Some((session_id, None)),
            Event::AgentError {
                session_id,
                message,
            }
            | Event::AgUi {
                session_id,
                event: sovra_core::AgUiEvent::RunError { message },
            } => Some((session_id, Some(message))),
            _ => None,
        };
        let scheduled = ending.filter(|(session_id, _)| {
            open_sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(session_id.as_str())
        });
        if let Some((session_id, error)) = scheduled {
            let _ = inbox
                .send(Message::RunFinished {
                    session_id: session_id.clone(),
                    succeeded: error.is_none(),
                    error: error.cloned(),
                })
                .await;
        }
        if outgoing.send(event).await.is_err() {
            break;
        }
    }
}

/// Finds this computer's time zone (with its daylight-saving rules), or
/// `None` when it cannot be found.
pub(crate) type ZoneClock = Arc<dyn Fn() -> Option<LocalZone> + Send + Sync>;

struct Worker {
    store: Arc<dyn ScheduleStore>,
    book: ScheduleBook,
    events: Sender<Event>,
    commands_tx: Sender<Command>,
    /// This computer's zone, as last reported by `zone_clock`.
    detected_zone: Option<LocalZone>,
    zone_clock: ZoneClock,
    /// "The zone could not be found" is logged once, not every minute.
    told_zone_unknown: bool,
    /// The saved tasks are in `book`. Until then the worker keeps retrying and
    /// the store refuses saves, so an unread file is never replaced by an empty one.
    loaded: bool,
    last_load_error: Option<String>,
    /// Groups the connections actor has stored. Create reads this; it does not send.
    groups: Arc<RwLock<Vec<SyncedGroup>>>,
    search: SearchClient,
    skills: Arc<RwLock<Arc<sovra_core::skills::SkillCatalog>>>,
    /// The worker's own inbox, so a finished search reports back like any message.
    inbox: Sender<Message>,
    /// Searches for due research tasks. They run beside the worker so one slow
    /// search never holds up other tasks; dropping the worker cancels them.
    searches: tokio::task::JoinSet<()>,
    /// Shared with the event tap; refreshed whenever the book is saved, which
    /// always happens before a run's work is started.
    open_sessions: OpenSessions,
    /// Shared with [`SchedulesRuntime::tools_for`]: runs this worker started
    /// that ask the AI and have not ended.
    unattended: OpenSessions,
}

impl Worker {
    /// Reads the saved tasks. Returns whether they are now in `book`.
    async fn load(&mut self) -> bool {
        let loaded = tokio::task::spawn_blocking({
            let store = self.store.clone();
            move || store.load()
        })
        .await
        .unwrap_or_else(|_| Err(ScheduleError("Could not load saved schedules.".into())));
        let book = match loaded {
            Ok(book) => book,
            Err(error) => {
                // Retried at every wake; say each problem once, not every minute.
                let message = error.to_string();
                if self.last_load_error.as_ref() != Some(&message) {
                    self.last_load_error = Some(message.clone());
                    self.report_error(message).await;
                }
                return false;
            }
        };
        self.book = book;
        self.loaded = true;
        self.last_load_error = None;
        let closed = fail_stale_runs(&mut self.book, now());
        self.note_open_sessions();
        // Place every task in this computer's zone: a move since the last
        // session, or a book saved before zones were kept. 9:00 stays 9:00.
        let zone = self.zone();
        let moved = self.book.follow_zone(&zone, now());
        if (closed || moved)
            && let Err(error) = self.persist().await
        {
            self.report_error(error).await;
        }
        true
    }

    async fn run(mut self, inbox: Receiver<Message>) {
        self.load().await;
        let mut retry_at: Option<tokio::time::Instant> = None;
        loop {
            let wait = next_wake(&self.book, now()).max(retry_at.map_or(Duration::ZERO, |at| {
                at.saturating_duration_since(tokio::time::Instant::now())
            }));
            tokio::select! {
                message = inbox.recv() => {
                    let Ok(message) = message else { break };
                    self.handle(message).await;
                }
                Some(_) = self.searches.join_next(), if !self.searches.is_empty() => {}
                () = tokio::time::sleep(wait) => {
                    if !self.loaded && self.load().await {
                        self.publish_snapshot().await;
                    }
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
                error,
            } => {
                self.unattended
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&session_id);
                if complete_run(&mut self.book, &session_id, succeeded, error, now())
                    && let Err(error) = self.persist_and_snapshot().await
                {
                    // The reply already finished; retain its truthful in-memory status.
                    self.report_error(error).await;
                    self.publish_snapshot().await;
                }
            }
            Message::Command { command, reply } => {
                // Only the helper tools wait for a reply; the page does not.
                // A helper may not switch a paused message task back on.
                let refused = match (&reply, &command) {
                    (Some(_), ScheduleCommand::Resume { id }) => {
                        if !self.loaded {
                            self.load().await;
                        }
                        sovra_core::check_helper_may_resume(&self.book, id).err()
                    }
                    _ => None,
                };
                if let Some(error) = refused {
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(error.to_string()));
                    }
                    return;
                }
                let result = self.apply_command(command).await;
                if let Some(reply) = reply {
                    let _ = reply.send(result.map(|book| (book, self.zone())));
                }
            }
        }
    }

    async fn apply_command(&mut self, command: ScheduleCommand) -> Result<ScheduleBook, String> {
        if !self.loaded {
            self.load().await;
        }
        let previous = self.book.clone();
        let result = self.apply_command_inner(command).await;
        if let Err(error) = &result {
            self.book = previous;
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
        let zone = self.zone();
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
                // A timed message carries its own words; only a prompt can name a skill.
                if send.is_none() {
                    let skills = Arc::clone(&*self.skills.read().await);
                    sovra_core::check_scheduled_skill(&skills, &prompt)
                        .map_err(|error| error.to_string())?;
                }
                created = Some(
                    create_in_book(&mut self.book, &name, &cadence, &prompt, send, at, &zone)
                        .map_err(|error| error.to_string())?,
                );
            }
            ScheduleCommand::CreateResearch {
                name,
                cadence,
                prompt,
                request,
            } => {
                let groups = self.groups.read().await.clone();
                created = Some(
                    create_research_in_book(
                        &mut self.book,
                        &name,
                        &cadence,
                        &prompt,
                        request,
                        &groups,
                        at,
                        &zone,
                    )
                    .map_err(|error| error.to_string())?,
                );
            }
            ScheduleCommand::Pause { id } => {
                pause_in_book(&mut self.book, &id).map_err(|error| error.to_string())?;
            }
            ScheduleCommand::Resume { id } => {
                resume_in_book(&mut self.book, &id, at, &zone)
                    .map_err(|error| error.to_string())?;
            }
            ScheduleCommand::Delete { id } => {
                // A deleted task's open run would never be closed or stopped.
                let open = self.open_prompt_runs(&id);
                let _ = delete_in_book(&mut self.book, &id);
                self.persist_and_snapshot().await?;
                self.stop_runs(open).await;
                return Ok(self.book.clone());
            }
            ScheduleCommand::RunNow { id, session_id } => {
                if self.book.is_running(&id) {
                    // Said out loud: a second press would otherwise do nothing, silently.
                    return Err("That task is already running.".to_owned());
                }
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
                succeeded,
                error,
            } => {
                complete_run(&mut self.book, &session_id, succeeded, error, at);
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

    async fn apply_tick(&mut self, at: Timestamp) -> Result<(), String> {
        let previous = self.book.clone();
        let previous_zone = self.detected_zone.clone();
        let moved = self.follow_zone_change(at);
        let zone = self.zone();
        let effect = tick(&mut self.book, at, &zone);
        if !effect.changed() && !moved {
            // With no task to move, the page still needs the new zone to show
            // times and check a one-off against this computer's clock.
            if self.detected_zone != previous_zone {
                self.publish_snapshot().await;
            }
            return Ok(());
        }
        if let Err(error) = self.persist_and_snapshot().await {
            self.book = previous;
            self.detected_zone = previous_zone;
            return Err(error);
        }
        // Marking a run failed does not end its work: stop it, or it keeps its
        // tools, its open question and its place in the queue for the AI.
        self.stop_runs(effect.timed_out).await;
        for fire in effect.fire {
            self.dispatch_fire(fire).await;
        }
        Ok(())
    }

    /// Sessions of runs of task `id` that asked the AI and have not ended.
    /// Message and search runs are left out: they end through the messaging path.
    fn open_prompt_runs(&self, id: &str) -> Vec<String> {
        let asks_the_ai = self
            .book
            .schedules
            .iter()
            .any(|item| item.id == id && item.send.is_none() && item.research.is_none());
        if !asks_the_ai {
            return Vec::new();
        }
        self.book
            .runs
            .iter()
            .filter(|run| run.schedule_id == id && run.finished_at.is_none())
            .map(|run| run.session_id.clone())
            .collect()
    }

    async fn stop_runs(&self, sessions: Vec<String>) {
        for session_id in sessions {
            let _ = self
                .commands_tx
                .send(Command::InterruptSession { session_id })
                .await;
        }
    }

    async fn dispatch_fire(&mut self, fire: DueFire) {
        let _ = self
            .events
            .send(Event::Schedule(ScheduleEvent::Fired {
                schedule_id: fire.schedule_id,
                session_id: fire.session_id.clone(),
                name: fire.name,
            }))
            .await;
        if let Some(research) = fire.research {
            let search = self.search.clone();
            let commands = self.commands_tx.clone();
            let inbox = self.inbox.clone();
            self.searches.spawn(async move {
                let digest =
                    tokio::time::timeout(SEARCH_LIMIT, search.digest(&research.query)).await;
                let digest = digest
                    .unwrap_or_else(|_| Err("The search took too long to answer.".to_owned()));
                match digest {
                    Ok(summary) => {
                        let _ = commands
                            .send(Command::Connections(ConnectionCommand::SendScheduled {
                                session_id: fire.session_id,
                                channel: research.channel,
                                recipient: research.recipient,
                                text: summary,
                            }))
                            .await;
                    }
                    Err(error) => {
                        let _ = inbox
                            .send(Message::RunFinished {
                                session_id: fire.session_id,
                                succeeded: false,
                                error: Some(error),
                            })
                            .await;
                    }
                }
            });
            return;
        }
        if fire.send.is_none() {
            // Marked before the run is started, so its first tool list is already the short one.
            self.unattended
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(fire.session_id.clone());
        }
        let command = match fire.send {
            Some(send) => Command::Connections(ConnectionCommand::SendScheduled {
                session_id: fire.session_id,
                channel: send.channel,
                recipient: send.recipient,
                text: send.text,
            }),
            // `/team …` goes to the person's helpers, exactly as it does in chat.
            None => match sovra_core::teams::strip_team_command(&fire.prompt) {
                Some(request) => Command::Teams(sovra_core::teams::TeamCommand::Run {
                    session_id: fire.session_id,
                    prompt: request.to_owned(),
                    context: sovra_core::ConversationContext::default(),
                    room: sovra_core::teams::TeamRoom::ordinary(),
                }),
                None => Command::RunPrompt {
                    context: None,
                    session_id: fire.session_id,
                    prompt: fire.prompt,
                },
            },
        };
        let _ = self.commands_tx.send(command).await;
    }

    /// Travel, or a new zone in the computer's settings, while Sovra stays
    /// open: clock-time tasks follow the new zone's wall clock before deciding
    /// what is due. Zones are compared whole (name and rules), not by today's
    /// offset. Daylight saving needs nothing here: each run was placed by the
    /// zone's rules. A zone that cannot be found keeps the last known one.
    fn follow_zone_change(&mut self, now: Timestamp) -> bool {
        let Some(zone) = (self.zone_clock)() else {
            if !self.told_zone_unknown {
                self.told_zone_unknown = true;
                tracing::warn!(
                    "this computer's time zone could not be found; schedules use the last known UTC offset"
                );
            }
            return false;
        };
        if self.detected_zone.as_ref() == Some(&zone) {
            return false;
        }
        tracing::info!(
            zone = zone.name().unwrap_or("unnamed"),
            "schedules follow this computer's time zone"
        );
        self.detected_zone = Some(zone.clone());
        self.book.follow_zone(&zone, now)
    }

    /// The zone tasks run in. Without an OS answer, a fixed offset stands in:
    /// the newest saved task's, rather than silently switching to UTC. The page
    /// says the zone could not be found.
    fn zone(&self) -> LocalZone {
        self.detected_zone.clone().unwrap_or_else(|| {
            LocalZone::unknown(
                self.book
                    .schedules
                    .last()
                    .map_or(0, |item| item.tz_offset_minutes),
            )
        })
    }

    /// Tells the event tap which runs are open. Called before anything is
    /// dispatched, so a run's ending is never mistaken for an ordinary chat's.
    fn note_open_sessions(&self) {
        let open = self
            .book
            .runs
            .iter()
            .filter(|run| run.finished_at.is_none())
            .map(|run| run.session_id.clone())
            .collect();
        *self
            .open_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = open;
    }

    async fn persist(&self) -> Result<(), String> {
        self.note_open_sessions();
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
            .send(Event::Schedule(snapshot_event(&self.book, &self.zone())))
            .await;
    }
}

fn next_wake(book: &ScheduleBook, at: Timestamp) -> Duration {
    let next = book
        .schedules
        .iter()
        .filter(|item| item.status == sovra_core::ScheduleStatus::Active)
        .map(|item| item.next_run_at.0)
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

    fn surroundings(zone_clock: ZoneClock, search: SearchClient) -> Surroundings {
        let skills = sovra_core::skills::SkillCatalog::new(sovra_core::skills::builtin_skills())
            .expect("built-in skills");
        Surroundings {
            zone_clock,
            groups: Arc::new(RwLock::new(Vec::new())),
            search,
            skills: Arc::new(RwLock::new(Arc::new(skills))),
        }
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
            &LocalZone::utc(),
        )
        .expect("create");
        store.save(&written).expect("save");
        // The next start: the first copy has closed.
        drop(store);
        let loaded = JsonScheduleStore::new(&path).load().expect("reload");
        assert_eq!(loaded.schedules.len(), 1);
        assert_eq!(loaded.schedules[0].name, "Weekday briefing");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_file_is_kept_before_anything_overwrites_it() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-sched-damaged-{}-{}",
            std::process::id(),
            now().0
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("schedules.json");
        std::fs::write(&path, b"{\"schedules\": [ cut off").expect("damaged");
        let store = JsonScheduleStore::new(&path);
        let error = store.load().expect_err("damaged file");
        assert!(error.0.contains("A copy was kept"), "{error}");
        assert!(!path.exists(), "the damaged file was moved aside");
        assert_eq!(
            store.load(),
            Ok(ScheduleBook::default()),
            "then starts clean"
        );
        store.save(&ScheduleBook::default()).expect("save");
        let kept: Vec<_> = std::fs::read_dir(&dir)
            .expect("list")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("unreadable"))
            .collect();
        assert_eq!(kept.len(), 1, "one copy of the damaged file");
        assert_eq!(
            std::fs::read(kept[0].path()).expect("copy"),
            b"{\"schedules\": [ cut off"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two copies of Sovra on the same data would run every task twice and
    /// save over each other. The second is refused until the first closes.
    #[test]
    fn a_second_copy_cannot_read_or_replace_the_first_copys_schedules() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-sched-two-copies-{}-{}",
            std::process::id(),
            now().0
        ));
        let path = dir.join("schedules.json");
        let first = JsonScheduleStore::new(&path);
        let mut book = first.load().expect("first copy opens");
        create_in_book(
            &mut book,
            "Mine",
            "every hour",
            "Hi",
            None,
            Timestamp(0),
            &LocalZone::utc(),
        )
        .expect("create");
        first.save(&book).expect("first copy saves");

        let second = JsonScheduleStore::new(&path);
        let refused = second.load().expect_err("second copy").0;
        assert!(
            refused.contains("already open in another window"),
            "{refused}"
        );
        let refused = second
            .save(&ScheduleBook::default())
            .expect_err("second copy must not save")
            .0;
        assert!(
            refused.contains("already open in another window"),
            "{refused}"
        );
        assert_eq!(first.load().expect("still there").schedules.len(), 1);

        drop(first);
        assert_eq!(
            second
                .load()
                .expect("opens once the first closed")
                .schedules
                .len(),
            1,
            "and sees the first copy's tasks"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file that exists but was never read must not be replaced.
    #[test]
    fn a_save_before_the_tasks_were_read_changes_nothing() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-sched-unread-{}-{}",
            std::process::id(),
            now().0
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("schedules.json");
        std::fs::write(&path, b"{\"schedules\":[],\"runs\":[]}").expect("existing");
        let store = JsonScheduleStore::new(&path);
        let refused = store.save(&ScheduleBook::default()).expect_err("unread").0;
        assert!(refused.contains("nothing was changed"), "{refused}");
        store.load().expect("read");
        store
            .save(&ScheduleBook::default())
            .expect("now it may save");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_slow_search_does_not_hold_up_other_tasks() {
        const HOUR: i64 = 3_600_000;
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Plain",
            "every hour",
            "Say hi",
            None,
            Timestamp(0),
            &LocalZone::utc(),
        )
        .expect("plain");
        // Built directly: saving a research task (group lookup) is covered elsewhere.
        let mut research = book.schedules[0].clone();
        "sched-research".clone_into(&mut research.id);
        "Research".clone_into(&mut research.name);
        research.research = Some(sovra_core::ResearchSend {
            channel: sovra_core::connections::ChannelKind::WhatsApp,
            recipient: "120363@g.us".into(),
            query: "news".into(),
        });
        // First in the book, so it is dispatched before the plain task.
        book.schedules.insert(0, research);
        let store = Arc::new(MemoryScheduleStore::default());
        store.save(&book).expect("seed");

        let (events_tx, events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let never_answers = SearchClient::from_fn(|_| std::future::pending());
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(store),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(Arc::new(|| Some(LocalZone::utc())), never_answers),
        );
        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(HOUR),
        });
        let dispatched = tokio::time::timeout(Duration::from_secs(5), commands.recv())
            .await
            .expect("the plain task is not held up by the search")
            .expect("command");
        assert!(
            matches!(&dispatched, Command::RunPrompt { prompt, .. } if prompt.contains("Say hi")),
            "{dispatched:?}"
        );
        runtime.send(ScheduleCommand::Load);
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(event) = events.recv().await {
                if let Event::Schedule(ScheduleEvent::Snapshot { runs, .. }) = event
                    && runs.len() == 2
                {
                    return;
                }
            }
        })
        .await
        .expect("the worker still answers while the search waits");
    }

    /// Moving to another zone while Sovra stays open: the next tick moves a
    /// 9:00 task to the new zone, so it still runs at 9:00 by the wall clock.
    #[tokio::test]
    async fn a_zone_change_while_open_keeps_the_wall_clock_time() {
        const HOUR: i64 = 3_600_000;
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Morning",
            "every day at 9",
            "Say hi",
            None,
            Timestamp(0),
            &LocalZone::utc(),
        )
        .expect("create");
        assert_eq!(book.schedules[0].next_run_at, Timestamp(9 * HOUR));
        let store = Arc::new(MemoryScheduleStore::default());
        store.save(&book).expect("seed");

        let offset = Arc::new(std::sync::atomic::AtomicI32::new(0));
        let clock = Arc::clone(&offset);
        let (events_tx, events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(Arc::clone(&store) as Arc<dyn ScheduleStore>),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(
                Arc::new(move || {
                    Some(LocalZone::fixed_offset(
                        clock.load(std::sync::atomic::Ordering::SeqCst),
                    ))
                }),
                SearchClient::from_fn(|_| std::future::pending()),
            ),
        );
        // At 02:00 the computer moves an hour east; nothing is due yet.
        offset.store(60, std::sync::atomic::Ordering::SeqCst);
        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(2 * HOUR),
        });
        let moved = tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(event) = events.recv().await {
                if let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = event
                    && schedules
                        .first()
                        .is_some_and(|item| item.tz_offset_minutes == 60)
                {
                    return schedules;
                }
            }
            Vec::new()
        })
        .await
        .expect("the change is noticed at the next tick");
        assert_eq!(moved[0].next_run_at, Timestamp(8 * HOUR), "9:00 at +1 hour");
        assert_eq!(
            store.load().expect("load").schedules[0].tz_offset_minutes,
            60,
            "the move is saved"
        );
        assert!(commands.try_recv().is_err(), "nothing ran early");
    }

    /// The page checks "today at 9" against the computer's own time zone, so
    /// every list the runtime sends says which one, and a change is sent even
    /// when there are no tasks to move.
    #[tokio::test]
    async fn the_list_says_which_time_zone_the_computer_is_in() {
        let offset = Arc::new(std::sync::atomic::AtomicI32::new(240));
        let clock = Arc::clone(&offset);
        let (events_tx, events) = async_channel::unbounded();
        let (commands_tx, _commands) = async_channel::unbounded();
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(Arc::new(MemoryScheduleStore::default()) as Arc<dyn ScheduleStore>),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(
                Arc::new(move || {
                    Some(LocalZone::fixed_offset(
                        clock.load(std::sync::atomic::Ordering::SeqCst),
                    ))
                }),
                SearchClient::from_fn(|_| std::future::pending()),
            ),
        );
        let reported = |wanted: i32| {
            let events = events.clone();
            async move {
                tokio::time::timeout(Duration::from_secs(5), async {
                    while let Ok(event) = events.recv().await {
                        if let Event::Schedule(ScheduleEvent::Snapshot { zone, .. }) = event
                            && zone == LocalZone::fixed_offset(wanted)
                        {
                            return;
                        }
                    }
                })
                .await
                .is_ok()
            }
        };
        runtime.send(ScheduleCommand::Load);
        assert!(reported(240).await, "the list carries the computer's zone");
        offset.store(300, std::sync::atomic::Ordering::SeqCst);
        runtime.send(ScheduleCommand::Tick { now: now() });
        assert!(
            reported(300).await,
            "a change is sent with no tasks to move"
        );
    }

    /// A schedules file written before zones were kept has only offsets. It
    /// loads, each clock-time task is placed in this computer's zone, and that
    /// is saved, with nothing run or lost on the way.
    #[tokio::test]
    async fn an_older_schedules_file_loads_into_the_computers_zone() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-sched-old-{}-{}",
            std::process::id(),
            now().0
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("schedules.json");
        // 9:00 at UTC+4 tomorrow, by the test's clock.
        let nine = (now().0 / 86_400_000 + 1) * 86_400_000 + 5 * 3_600_000;
        std::fs::write(
            &path,
            format!(
                r#"{{"schedules":[{{"id":"sched-1","name":"Brief",
                "cadence":{{"daily":{{"hour":9,"minute":0}}}},"prompt":"Brief me",
                "status":"active","created_at":0,"next_run_at":{nine},
                "tz_offset_minutes":240}}],"runs":[],"next_seq":1}}"#
            ),
        )
        .expect("old file");
        let store = Arc::new(JsonScheduleStore::new(&path));
        let (events_tx, events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(Arc::clone(&store) as Arc<dyn ScheduleStore>),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(
                Arc::new(|| Some(LocalZone::fixed_offset(240))),
                SearchClient::from_fn(|_| std::future::pending()),
            ),
        );
        runtime.send(ScheduleCommand::Load);
        let loaded = tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(event) = events.recv().await {
                if let Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) = event
                    && !schedules.is_empty()
                {
                    return schedules;
                }
            }
            Vec::new()
        })
        .await
        .expect("the older file loads");
        assert_eq!(loaded[0].next_run_at, Timestamp(nine), "the same run");
        let due = loaded[0].due_local.map(String::from).unwrap_or_default();
        assert!(due.ends_with("T09:00"), "{due}");
        drop(runtime);
        let saved = std::fs::read_to_string(&path).expect("saved");
        assert!(saved.contains("due_local"), "{saved}");
        assert!(commands.try_recv().is_err(), "nothing ran");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A skill is only recognised at the very start of a message, so a task
    /// that starts with one is sent as written, with no label in front.
    #[tokio::test]
    async fn a_task_that_starts_with_a_skill_is_sent_as_written() {
        const HOUR: i64 = 3_600_000;
        let (events_tx, _events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let (runtime, _tapped) = SchedulesRuntime::start(
            None,
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(
                Arc::new(|| Some(LocalZone::utc())),
                SearchClient::from_fn(|_| std::future::pending()),
            ),
        );
        runtime.send(ScheduleCommand::Create {
            name: "News".into(),
            cadence: "every hour".into(),
            prompt: "/web-search today's top headlines".into(),
            send: None,
        });
        // Far enough ahead to be due whatever the real clock says at creation.
        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(now_ms() + 2 * HOUR),
        });
        let dispatched = tokio::time::timeout(Duration::from_secs(5), commands.recv())
            .await
            .expect("the task fires")
            .expect("command");
        let Command::RunPrompt { prompt, .. } = &dispatched else {
            panic!("{dispatched:?}");
        };
        assert_eq!(prompt, "/web-search today's top headlines");
        let skills = sovra_core::skills::SkillCatalog::new(sovra_core::skills::builtin_skills())
            .expect("built-in skills");
        let skill = crate::skills::resolve(&skills, prompt)
            .expect("resolves")
            .0
            .expect("the run uses the skill");
        assert_eq!(skill.name, "web-search");
    }

    /// Deep research, coding and team runs end with an AG-UI run event, not
    /// the ordinary chat one. The scheduler must hear those too, or the task
    /// stays "running" and its next times are skipped.
    #[tokio::test]
    async fn a_run_that_ends_with_a_run_event_is_closed_with_its_outcome() {
        const HOUR: i64 = 3_600_000;
        for (ending, expected) in [
            (
                sovra_core::AgUiEvent::RunFinished {
                    run_id: "research-1".into(),
                },
                (sovra_core::RunOutcome::Succeeded, None),
            ),
            (
                sovra_core::AgUiEvent::RunError {
                    message: "Research could not finish".into(),
                },
                (
                    sovra_core::RunOutcome::Failed,
                    Some("Research could not finish".to_owned()),
                ),
            ),
        ] {
            let (events_tx, events) = async_channel::unbounded();
            let (commands_tx, commands) = async_channel::unbounded();
            let (runtime, tapped) = SchedulesRuntime::start(
                None,
                events_tx,
                commands_tx,
                &tokio::runtime::Handle::current(),
                surroundings(
                    Arc::new(|| Some(LocalZone::utc())),
                    SearchClient::from_fn(|_| std::future::pending()),
                ),
            );
            runtime.send(ScheduleCommand::Create {
                name: "Deep dive".into(),
                cadence: "every hour".into(),
                prompt: "/deep-research battery wear".into(),
                send: None,
            });
            runtime.send(ScheduleCommand::Tick {
                now: Timestamp(now_ms() + 2 * HOUR),
            });
            let dispatched = tokio::time::timeout(Duration::from_secs(5), commands.recv())
                .await
                .expect("fires")
                .expect("command");
            let Command::RunPrompt { session_id, .. } = dispatched else {
                panic!("{dispatched:?}");
            };
            tapped
                .send(Event::AgUi {
                    session_id,
                    event: ending,
                })
                .await
                .expect("tap");
            let closed = tokio::time::timeout(Duration::from_secs(5), async {
                while let Ok(event) = events.recv().await {
                    if let Event::Schedule(ScheduleEvent::Snapshot { runs, .. }) = event
                        && let Some(run) = runs.iter().find(|run| run.finished_at.is_some())
                    {
                        return (run.outcome, run.error.clone());
                    }
                }
                (None, None)
            })
            .await
            .expect("the run is closed, not left running");
            assert_eq!(closed, (Some(expected.0), expected.1));
        }
    }

    /// `/team …` in a task asks the person's helpers, as it does in chat.
    #[tokio::test]
    async fn a_task_that_starts_with_team_is_sent_to_the_helpers() {
        const HOUR: i64 = 3_600_000;
        let (events_tx, _events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let (runtime, _tapped) = SchedulesRuntime::start(
            None,
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(
                Arc::new(|| Some(LocalZone::utc())),
                SearchClient::from_fn(|_| std::future::pending()),
            ),
        );
        runtime.send(ScheduleCommand::Create {
            name: "Meals".into(),
            cadence: "every hour".into(),
            prompt: "/team plan this week's meals".into(),
            send: None,
        });
        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(now_ms() + 2 * HOUR),
        });
        let dispatched = tokio::time::timeout(Duration::from_secs(5), commands.recv())
            .await
            .expect("the task fires")
            .expect("command");
        let Command::Teams(sovra_core::teams::TeamCommand::Run { prompt, room, .. }) = &dispatched
        else {
            panic!("{dispatched:?}");
        };
        assert_eq!(prompt, "plan this week's meals");
        assert_eq!(room, &sovra_core::teams::TeamRoom::ordinary());
    }

    /// Regression: a run given up on after two hours was only marked failed.
    /// Its work kept going, so it must be told to stop. The same goes for the
    /// open run of a deleted task, and a second "run now" must say why it did nothing.
    #[tokio::test]
    async fn a_run_that_is_given_up_on_or_deleted_is_told_to_stop() {
        const HOUR: i64 = 3_600_000;
        let (events_tx, events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(Arc::new(MemoryScheduleStore::default())),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(
                Arc::new(|| Some(LocalZone::utc())),
                SearchClient::from_fn(|_| std::future::pending()),
            ),
        );
        let next = || async {
            tokio::time::timeout(Duration::from_secs(5), commands.recv())
                .await
                .expect("a command arrives")
                .expect("command")
        };
        runtime.send(ScheduleCommand::Create {
            name: "Stuck".into(),
            cadence: "every hour".into(),
            prompt: "Wait for an answer nobody gives".into(),
            send: None,
        });
        let first_tick = now_ms() + 2 * HOUR;
        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(first_tick),
        });
        let Command::RunPrompt {
            session_id: stuck, ..
        } = next().await
        else {
            panic!("the task fires");
        };

        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(first_tick + 3 * HOUR),
        });
        assert_eq!(
            next().await,
            Command::InterruptSession {
                session_id: stuck.clone()
            },
            "the run that was given up on is stopped"
        );
        let Command::RunPrompt {
            session_id: second, ..
        } = next().await
        else {
            panic!("the task runs again");
        };
        assert_ne!(second, stuck);

        let id = stuck
            .split("-at-")
            .next()
            .expect("the session names its task")
            .to_owned();
        runtime.send(ScheduleCommand::RunNow {
            id: id.clone(),
            session_id: None,
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(event) = events.recv().await {
                if let Event::Schedule(ScheduleEvent::Error(message)) = event {
                    assert_eq!(message, "That task is already running.");
                    return;
                }
            }
        })
        .await
        .expect("a second run-now says the task is already running");

        runtime.send(ScheduleCommand::Delete { id });
        assert_eq!(
            next().await,
            Command::InterruptSession { session_id: second },
            "a deleted task's open run is stopped"
        );
    }

    fn now_ms() -> i64 {
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_millis(),
        )
        .expect("fits")
    }

    /// Regression (12.1): a task that ran by itself could add or start more
    /// tasks, and a helper could switch a paused message task back on.
    #[tokio::test]
    async fn an_unattended_run_only_lists_and_a_helper_cannot_resume_a_message_task() {
        const HOUR: i64 = 3_600_000;
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Plain",
            "every hour",
            "Say hi",
            None,
            Timestamp(0),
            &LocalZone::utc(),
        )
        .expect("plain");
        let send = create_in_book(
            &mut book,
            "Text Mum",
            "every hour",
            "Text Mum",
            Some(sovra_core::ScheduledSend {
                channel: sovra_core::connections::ChannelKind::WhatsApp,
                recipient: "me".into(),
                text: "on my way".into(),
            }),
            Timestamp(0),
            &LocalZone::utc(),
        )
        .expect("send");
        pause_in_book(&mut book, &send.id).expect("pause");
        let store = Arc::new(MemoryScheduleStore::default());
        store.save(&book).expect("seed");

        let (events_tx, _events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let search = SearchClient::from_fn(|_| std::future::pending());
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(store.clone()),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            surroundings(Arc::new(|| Some(LocalZone::utc())), search),
        );
        assert!(!runtime.tools_for("a-chat").is_listing_only());

        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(HOUR),
        });
        let dispatched = tokio::time::timeout(Duration::from_secs(5), commands.recv())
            .await
            .expect("the plain task fires")
            .expect("command");
        let Command::RunPrompt { session_id, .. } = dispatched else {
            panic!("{dispatched:?}");
        };
        assert!(
            runtime.tools_for(&session_id).is_listing_only(),
            "a run nobody is watching may only read the list"
        );
        assert!(!runtime.tools_for("a-chat").is_listing_only());

        let refused = runtime
            .tools()
            .call(ScheduleCommand::Resume {
                id: send.id.clone(),
            })
            .await
            .expect_err("a helper may not switch a message task back on");
        assert!(refused.contains("only the person"), "{refused}");
        assert_eq!(
            store.load().expect("book").schedules[1].status,
            sovra_core::ScheduleStatus::Paused
        );
    }
}
