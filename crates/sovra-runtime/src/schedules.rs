//! Persist, tick, and dispatch local schedules. Core stays clock-free; this
//! module owns the sleep-until-next loop and the JSON file.
//!
//! One running copy of the app owns the book at a time (an OS lock beside the
//! file), and every save is flushed to disk before it replaces the last one. A
//! timed send that fails for a passing reason stays an open run and goes out
//! again; the rules for that are pure and live in `sovra-core`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde_json::json;
use sovra_adk::{ScheduleTools, SearchClient};
use sovra_core::chat_group::FromGroup;
use sovra_core::connections::{ConnectionCommand, SyncedGroup};
use sovra_core::people::PeopleBook;

use sovra_core::{
    AttemptOutcome, AttemptVerdict, Command, DueFire, Event, FailureKind, LocalZone,
    MADE_WHILE_WEB_SEARCH_IS_OFF, RankedSearch, ScheduleBook, ScheduleCommand, ScheduleError,
    ScheduleEvent, ScheduleStore, Timestamp, WebLookups, check_may_look_up, complete_run,
    create_in_book, create_research_in_book, create_send_in_book, delete_in_book, due_retries,
    finish_attempt, hold_for_web_search, next_look_at, next_retry_at, pause_in_book, pin_run_text,
    recover_runs, resume_in_book, run_now_in_book, snapshot_event, take_fresh_feature, tick,
};
use tokio::sync::RwLock;
use tokio::sync::{oneshot, watch};

use crate::chat_group::TurnMark;

/// A scheduled search that has not answered by then is tried again later.
const SEARCH_LIMIT: Duration = Duration::from_secs(120);
const SEARCH_TOO_SLOW: &str = "The search took too long to answer.";

enum Message {
    Command {
        command: ScheduleCommand,
        /// The group whose words a task the AI makes here can hold.
        from_group: Option<Box<FromGroup>>,
        reply: Option<oneshot::Sender<Result<ScheduleReading, String>>>,
        /// From a helper's tools, with what the person typed lately in that chat.
        /// `None`: from the person, on the Schedules page or a paired phone.
        helper: Option<Arc<[String]>>,
    },
    RunFinished {
        session_id: String,
        succeeded: bool,
        error: Option<String>,
    },
    /// A due lookup has ended. The worker decides what goes out, because only it
    /// may change the book and it knows the web search switch of this moment.
    LookedUp(Box<Lookup>),
}

/// The tasks as they are now, for a helper's tools and a paired phone.
pub(crate) struct ScheduleReading {
    pub(crate) book: ScheduleBook,
    pub(crate) zone: LocalZone,
    pub(crate) web: WebLookups,
}

struct Lookup {
    fire: DueFire,
    research: sovra_core::ResearchSend,
    found: Found,
}

enum Found {
    /// What a saved person gets one new finding from.
    Hits(Result<RankedSearch, String>),
    /// The one note a group gets.
    Note(Result<String, String>),
    /// Web search was switched off while this was being looked up.
    SwitchedOff,
}

/// JSON file behind [`ScheduleStore`]. Missing files start empty.
///
/// One running Sovra owns the file at a time. A second copy on the same data
/// would run every task twice (and send every timed message twice) and save
/// over the first copy's tasks, so it is refused until the first one closes.
#[derive(Debug)]
pub struct JsonScheduleStore {
    path: PathBuf,
    vault: sovra_core::SharedVaultCipher,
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
            vault: sovra_core::SharedVaultCipher::plaintext(),
            state: std::sync::Mutex::default(),
        }
    }

    #[must_use]
    pub fn with_vault(mut self, vault: sovra_core::SharedVaultCipher) -> Self {
        self.vault = vault;
        self
    }

    fn aad(&self) -> &[u8] {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("schedules.json")
            .as_bytes()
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
            Ok(raw) => {
                let bytes =
                    match self
                        .vault
                        .decrypt_for(crate::vault::DOMAIN_SCHEDULES, self.aad(), &raw)
                    {
                        Ok(bytes) => bytes,
                        Err(sovra_core::VaultError::Locked) => {
                            return Err(ScheduleError(sovra_core::VaultError::Locked.to_string()));
                        }
                        Err(error) => {
                            return Err(ScheduleError(format!(
                                "Could not decrypt saved schedules: {error}"
                            )));
                        }
                    };
                match serde_json::from_slice(&bytes) {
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
                }
            }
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
        let encoded = self
            .vault
            .encrypt_for(crate::vault::DOMAIN_SCHEDULES, self.aad(), &bytes)
            .map_err(|error| ScheduleError(format!("Could not encrypt schedules: {error}")))?;
        let tmp = tmp_path(&self.path);
        write_synced(&tmp, &encoded)
            .map_err(|error| ScheduleError(format!("Could not write schedules: {error}")))?;
        std::fs::rename(&tmp, &self.path).map_err(|error| {
            ScheduleError(format!("Could not replace saved schedules: {error}"))
        })?;
        #[cfg(windows)]
        let _ = sovra_providers::apply_owner_only_dacl(&self.path);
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
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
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
    /// Saved people a timed message may name by any part of the name.
    pub(crate) people: Arc<RwLock<PeopleBook>>,
    pub(crate) search: SearchClient,
    /// The person's Web search switch. Nothing is looked up while it is off.
    pub(crate) web: watch::Receiver<WebLookups>,
    /// The skills switched on now, so a task naming one is checked before it is saved.
    pub(crate) skills: Arc<RwLock<Arc<sovra_core::skills::SkillCatalog>>>,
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
    /// Runs the worker started by itself and that have not ended. Nobody is
    /// watching those, so their helper may read the tasks but not change them.
    unattended: RunsByThemselves,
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
            people,
            search,
            mut web,
            skills,
        } = surroundings;
        let seen_web = *web.borrow_and_update();
        let store = store.unwrap_or_else(|| Arc::new(MemoryScheduleStore::default()));
        let (messages, inbox) = async_channel::bounded(64);
        let (results, outcomes) = async_channel::unbounded();
        let (tapped_tx, tapped_rx) = async_channel::unbounded();
        let open_sessions = OpenSessions::default();
        let unattended = RunsByThemselves::default();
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
            people,
            search,
            web,
            seen_web,
            skills,
            inbox: results.clone(),
            searches: tokio::task::JoinSet::new(),
        };
        let task = handle.spawn(worker.run(inbox, outcomes));
        let tap_inbox = results.clone();
        let tap = handle.spawn(tap_agent_lifecycle(
            tapped_rx,
            events,
            tap_inbox,
            open_sessions,
        ));
        (
            Self {
                messages,
                results,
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
        let _ = self.results.try_send(Message::RunFinished {
            session_id,
            succeeded,
            error,
        });
    }

    pub(crate) fn send(&self, command: ScheduleCommand) {
        if matches!(command, ScheduleCommand::FinishRun { .. }) {
            let _ = self.results.try_send(Message::Command {
                command,
                from_group: None,
                reply: None,
                helper: None,
            });
            return;
        }
        if self
            .messages
            .try_send(Message::Command {
                command,
                from_group: None,
                reply: None,
                helper: None,
            })
            .is_err()
        {
            let _ = self.events.try_send(Event::Schedule(ScheduleEvent::Error(
                "Too many schedule updates are pending. Wait briefly and try again.".into(),
            )));
        }
    }

    /// Whether `session_id` is a task this scheduler started and nobody is watching.
    pub(crate) fn is_unattended(&self, session_id: &str) -> bool {
        self.unattended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(session_id)
    }

    /// The schedule tools for the turn in `session_id`. A run a task started by
    /// itself may only read the list: it cannot add, start, pause or resume
    /// tasks, so one task can never grow into many while nobody is looking.
    ///
    /// `asked` is what the person typed lately in this chat
    /// ([`sovra_core::ConversationContext::typed_lately`]): only a skill named there may
    /// go into a task when the person keeps it for themselves.
    ///
    /// What the answer can hold is kept with a task it makes, and a task that `turn` may
    /// not read is left out of the list.
    pub(crate) fn tools_for(
        &self,
        session_id: &str,
        asked: &[String],
        turn: impl Into<TurnMark>,
    ) -> ScheduleTools {
        let turn = turn.into();
        if self.is_unattended(session_id) {
            self.tools(asked, turn).listing_only()
        } else {
            self.tools(asked, turn)
        }
    }

    /// The group whose words the task behind this run can hold.
    pub(crate) fn task_holds(&self, session_id: &str) -> Option<FromGroup> {
        *(self.unattended.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(session_id)?
    }

    /// The current book and the person's zone, for a paired phone's Schedules list.
    /// A plain read: `Load` changes nothing, and the page refreshes along the way.
    pub(crate) fn reader(&self) -> crate::remote_control::ScheduleReader {
        let messages = self.messages.clone();
        Arc::new(move || {
            let messages = messages.clone();
            Box::pin(async move {
                let (reply, wait) = oneshot::channel();
                messages
                    .send(Message::Command {
                        command: ScheduleCommand::Load,
                        from_group: None,
                        reply: Some(reply),
                        helper: None,
                    })
                    .await
                    .map_err(|_| "Schedules are not running in this session.".to_owned())?;
                wait.await
                    .map_err(|_| "The schedule helper stopped unexpectedly.".to_owned())?
            })
        })
    }

    fn tools(&self, asked: &[String], turn: TurnMark) -> ScheduleTools {
        let messages = self.messages.clone();
        let asked: Arc<[String]> = asked.into();
        ScheduleTools::from_fn(move |command| {
            let messages = messages.clone();
            let asked = Arc::clone(&asked);
            let turn = turn.clone();
            let makes_look_up = matches!(command, ScheduleCommand::CreateResearch { .. });
            async move {
                let (reply, wait) = oneshot::channel();
                messages
                    .send(Message::Command {
                        command,
                        from_group: turn.holds().map(Box::new),
                        reply: Some(reply),
                        helper: Some(asked),
                    })
                    .await
                    .map_err(|_| "Schedules are not running in this session.".to_owned())?;
                let ScheduleReading { book, zone, web } = wait
                    .await
                    .map_err(|_| "The schedule helper stopped unexpectedly.".to_owned())??;
                let at = now();
                let (readable, left_out): (Vec<_>, Vec<_>) =
                    (book.schedules.iter()).partition(|item| turn.may_read(item.from_group));
                let mut answer = json!({
                    "ok": true,
                    // Times below are on this clock, so "tomorrow" means the person's tomorrow.
                    "time_zone": zone.label(at),
                    "schedules": readable.iter().map(|item| json!({
                        "id": item.id,
                        "name": item.name,
                        "cadence": item.cadence_label(),
                        "status": item.status.label(),
                        "next_run": item.next_run_label(at, &zone),
                        "waiting": item.waiting_label(web),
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
                });
                if let Some(why) = turn.left_out(left_out.iter().map(|item| item.from_group)) {
                    answer["left_out"] = json!(why);
                }
                if makes_look_up && web == WebLookups::Off {
                    answer["tell_the_person"] = json!(MADE_WHILE_WEB_SEARCH_IS_OFF);
                }
                Ok(answer)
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

/// The runs nobody is watching, each with the group whose words its task can hold.
type RunsByThemselves = Arc<std::sync::Mutex<std::collections::HashMap<String, Option<FromGroup>>>>;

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
    /// Saved people a timed message may name by any part of the name.
    people: Arc<RwLock<PeopleBook>>,
    search: SearchClient,
    /// The Web search switch as it is right now.
    web: watch::Receiver<WebLookups>,
    /// The switch as the tasks have last been settled under.
    seen_web: WebLookups,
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
    unattended: RunsByThemselves,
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
        // A send waiting to retry keeps waiting; anything caught mid-way is
        // closed, because nothing from an earlier session can report its end.
        let closed = recover_runs(&mut self.book, now());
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

    async fn run(mut self, inbox: Receiver<Message>, outcomes: Receiver<Message>) {
        self.load().await;
        let mut retry_at: Option<tokio::time::Instant> = None;
        // Ends when the settings do: then the last answer stands.
        let mut switch = self.web.clone();
        let mut switch_lives = true;
        loop {
            let wait = next_wake(&self.book, now(), self.seen_web).max(
                retry_at.map_or(Duration::ZERO, |at| {
                    at.saturating_duration_since(tokio::time::Instant::now())
                }),
            );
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
                changed = switch.changed(), if switch_lives => {
                    switch_lives = changed.is_ok();
                    self.follow_switch().await;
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

    /// Settles what came due while the switch said one thing before the other
    /// one counts: a time missed with web search off is left out, and is not
    /// taken for one that Sovra was closed for.
    async fn follow_switch(&mut self) {
        let web = *self.web.borrow_and_update();
        if web == self.seen_web || !self.loaded {
            self.seen_web = web;
            return;
        }
        tracing::info!(?web, "the web search switch changed for scheduled tasks");
        if let Err(error) = self.apply_tick(now()).await {
            self.report_error(error).await;
        }
        self.seen_web = web;
        if let Err(error) = self.apply_tick(now()).await {
            self.report_error(error).await;
        }
    }

    /// What a task may do now. It may look something up only when the switch is
    /// on at this moment and the times missed before that have been settled.
    fn lookups(&self) -> WebLookups {
        let live = *self.web.borrow();
        if live.allowed() { self.seen_web } else { live }
    }

    async fn handle(&mut self, message: Message) {
        self.follow_switch().await;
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
            Message::LookedUp(lookup) => {
                let Lookup {
                    fire,
                    research,
                    found,
                } = *lookup;
                if !self.lookups().allowed() {
                    self.wait_for_switch(&fire.session_id).await;
                    return;
                }
                match found {
                    Found::Hits(ranked) => self.send_person_feature(fire, research, ranked).await,
                    Found::Note(note) => self.send_group_note(fire, research, note).await,
                    // It is back on already: look it up again.
                    Found::SwitchedOff => self.wait_for_switch(&fire.session_id).await,
                }
            }
            Message::Command {
                command,
                from_group,
                reply,
                helper,
            } => {
                if let Some(asked) = helper
                    && let Err(error) = self.helper_may(&command, &asked).await
                {
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(error.to_string()));
                    }
                    return;
                }
                let result = self
                    .apply_command(command, from_group.as_deref().copied())
                    .await;
                if let Some(reply) = reply {
                    let _ = reply.send(result.map(|book| ScheduleReading {
                        book,
                        zone: self.zone(),
                        web: self.lookups(),
                    }));
                }
            }
        }
    }

    /// What only the person may do: switch a paused message task back on, and have a
    /// task start a skill they keep for themselves. `asked` is what they typed lately.
    async fn helper_may(
        &mut self,
        command: &ScheduleCommand,
        asked: &[String],
    ) -> Result<(), ScheduleError> {
        if !self.loaded {
            self.load().await;
        }
        if let ScheduleCommand::Resume { id } = command {
            sovra_core::check_helper_may_resume(&self.book, id)?;
        }
        let skills = Arc::clone(&*self.skills.read().await);
        sovra_core::check_helper_may_start_skill(&self.book, &skills, command, asked)
    }

    async fn apply_command(
        &mut self,
        command: ScheduleCommand,
        from_group: Option<FromGroup>,
    ) -> Result<ScheduleBook, String> {
        if !self.loaded {
            self.load().await;
        }
        // How a send ended is a fact, not a request. It stays true in memory
        // even when the disk refuses the save, so the run is not left open.
        let is_result = matches!(command, ScheduleCommand::FinishRun { .. });
        let previous = self.book.clone();
        let result = self.apply_command_inner(command, from_group).await;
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
        from_group: Option<FromGroup>,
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
                    match send {
                        Some(send) => {
                            let people = self.people.read().await.clone();
                            create_send_in_book(
                                &mut self.book,
                                &people,
                                &name,
                                &cadence,
                                &prompt,
                                send,
                                at,
                                &zone,
                            )
                        }
                        None => create_in_book(
                            &mut self.book,
                            &name,
                            &cadence,
                            &prompt,
                            None,
                            at,
                            &zone,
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
                // Trying it in chat only asks the AI, which follows the switch itself.
                if session_id.is_none() {
                    check_may_look_up(&self.book, &id, self.lookups())
                        .map_err(|error| error.to_string())?;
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
                outcome,
            } => {
                if !self.finish_run(&session_id, outcome, at).await {
                    return Ok(self.book.clone());
                }
            }
        }
        if let (Some(made), Some(from)) = (&mut created, from_group) {
            made.from_group = Some(from);
            let kept = self.book.schedules.iter_mut();
            for item in kept.filter(|item| item.id == made.id) {
                item.from_group = Some(from);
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
        let previous_zone = self.detected_zone.clone();
        let moved = self.follow_zone_change(at);
        let zone = self.zone();
        let web = self.lookups();
        let effect = tick(&mut self.book, at, &zone, web);
        let retries = due_retries(&mut self.book, at, web);
        if self.book == previous && !moved {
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
        for skipped in &effect.skipped {
            tracing::warn!(schedule_id = %skipped, "schedule skipped; its last run is still going");
        }
        for waiting in &effect.web_off {
            tracing::info!(schedule_id = %waiting, "schedule let its time pass; web search is off");
        }
        // Marking a run failed does not end its work: stop it, or it keeps its
        // tools, its open question and its place in the queue for the AI.
        self.stop_runs(effect.timed_out).await;
        for fire in effect.fire.into_iter().chain(retries) {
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
        let looks_up = fire.research.is_some()
            || self
                .book
                .schedules
                .iter()
                .any(|item| item.id == fire.schedule_id && item.research.is_some());
        if looks_up && !self.lookups().allowed() {
            // Switched off since the run was recorded.
            self.wait_for_switch(&fire.session_id).await;
            return;
        }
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
            // Searches run beside the worker so one slow search never holds
            // up other tasks; dropping the worker cancels them.
            let search = self.search.clone();
            let results = self.inbox.clone();
            let mut web = self.web.clone();
            self.searches.spawn(async move {
                // A saved person gets one finding this job has not already
                // sent. A group gets one short note that can mention several.
                let to_person = research.recipient.starts_with("person:");
                let look_up = async {
                    if to_person {
                        Found::Hits(in_time(search.ranked(&research.query)).await)
                    } else {
                        Found::Note(in_time(search.digest(&research.query)).await)
                    }
                };
                // Switching web search off stops a lookup that has begun.
                let found = tokio::select! {
                    biased;
                    () = switched_off(&mut web) => Found::SwitchedOff,
                    found = look_up => found,
                };
                let _ = results
                    .send(Message::LookedUp(Box::new(Lookup {
                        fire,
                        research,
                        found,
                    })))
                    .await;
            });
            return;
        }
        if fire.send.is_none() {
            let from_group = (self.book.schedules.iter())
                .find(|item| item.id == fire.schedule_id)
                .and_then(|item| item.from_group);
            // Marked before the run is started, so its first tool list is already the short one.
            self.unattended
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(fire.session_id.clone(), from_group);
        }
        let command = match fire.send {
            Some(send) => Command::Connections(ConnectionCommand::SendScheduled {
                session_id: fire.session_id,
                channel: send.channel,
                recipient: send.recipient,
                text: send.text,
                wire_id: fire.wire_id,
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

    /// Puts a run back to wait for the switch. Nothing of it has been sent.
    async fn wait_for_switch(&mut self, session_id: &str) {
        if !hold_for_web_search(&mut self.book, session_id, now()) {
            return;
        }
        tracing::info!(session_id, "scheduled lookup waits; web search is off");
        if let Err(error) = self.persist().await {
            self.report_error(error).await;
        }
        self.publish_snapshot().await;
    }

    /// Sends a group the note its lookup wrote.
    async fn send_group_note(
        &mut self,
        fire: DueFire,
        research: sovra_core::ResearchSend,
        note: Result<String, String>,
    ) {
        let text = match note {
            Ok(text) => text,
            Err(error) => {
                self.retry_failed_lookup(&fire.session_id, error).await;
                return;
            }
        };
        let _ = self
            .commands_tx
            .send(Command::Connections(ConnectionCommand::SendScheduled {
                session_id: fire.session_id,
                channel: research.channel,
                recipient: research.recipient,
                text,
                // The note is written afresh each time, so an earlier
                // attempt's id does not belong to it.
                wire_id: None,
            }))
            .await;
    }

    /// Sends a saved person the one finding this job has not already sent,
    /// once its lookup has answered.
    async fn send_person_feature(
        &mut self,
        fire: DueFire,
        research: sovra_core::ResearchSend,
        ranked: Result<RankedSearch, String>,
    ) {
        let ranked = match ranked {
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

/// The answer of a search, or the plain reason there is none in time.
async fn in_time<T>(search: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(SEARCH_LIMIT, search)
        .await
        .unwrap_or_else(|_| Err(SEARCH_TOO_SLOW.to_owned()))
}

/// Returns once web search is not allowed, and never while it stays on.
async fn switched_off(web: &mut watch::Receiver<WebLookups>) {
    if web.wait_for(|web| !web.allowed()).await.is_err() {
        // The settings have gone, and with them anyone who could switch it off.
        std::future::pending::<()>().await;
    }
}

fn next_wake(book: &ScheduleBook, at: Timestamp, web: WebLookups) -> Duration {
    let next = book
        .schedules
        .iter()
        .filter_map(|item| next_look_at(item, at, web))
        .chain(next_retry_at(book, web))
        .map(|at| at.0)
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

pub(crate) fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| {
            i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
        });
    Timestamp(millis)
}

#[cfg(test)]
mod web_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Web search is on here; `web_tests` is about the switch.
    pub(super) fn surroundings(zone_clock: ZoneClock, search: SearchClient) -> Surroundings {
        let skills = sovra_core::skills::SkillCatalog::new(sovra_core::skills::builtin_skills())
            .expect("built-in skills");
        Surroundings {
            zone_clock,
            groups: Arc::new(RwLock::new(Vec::new())),
            people: Arc::new(RwLock::new(PeopleBook::default())),
            search,
            web: watch::channel(WebLookups::On).1,
            skills: Arc::new(RwLock::new(Arc::new(skills))),
        }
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
            &LocalZone::utc(),
        )
        .expect("create");
        let due = Timestamp(600_000);
        let fire = tick(&mut book, due, &LocalZone::utc(), WebLookups::On)
            .fire
            .pop()
            .expect("due");
        // The one-off is spent, so only the retry can wake the scheduler.
        assert_eq!(
            next_wake(&book, due, WebLookups::On),
            Duration::from_secs(60)
        );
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
        let wait = next_wake(&book, due, WebLookups::On);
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
            sent: Vec::new(),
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
            assert!(
                runtime.is_unattended(&session_id),
                "a scheduled research task cannot wait for a choice"
            );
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
                alternatives: Vec::new(),
                stop_after_last: false,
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
        assert!(!runtime.tools_for("a-chat", &[], None).is_listing_only());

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
            runtime.tools_for(&session_id, &[], None).is_listing_only(),
            "a run nobody is watching may only read the list"
        );
        assert!(!runtime.tools_for("a-chat", &[], None).is_listing_only());

        let refused = runtime
            .tools_for("a-chat", &["Switch it back on".into()], None)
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

    /// The AI writes a task's words from a group's notes. Another chat that reads the
    /// list, and the run itself, must not carry them to a second group.
    #[tokio::test]
    async fn a_task_written_with_a_groups_notes_is_left_out_for_any_other_turn() {
        use sovra_core::chat_group::{LEFT_OUT, SeenBy};
        use sovra_core::group::GroupId;
        let from = |group: u8| {
            Some(FromGroup {
                group: GroupId([group; 32]),
                seen_by: SeenBy::Everyone,
            })
        };
        let (family, work) = (from(1), from(2));
        let store = Arc::new(MemoryScheduleStore::default());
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
        let make = |prompt: &str| ScheduleCommand::Create {
            name: prompt.into(),
            cadence: "every hour".into(),
            prompt: prompt.into(),
            send: None,
        };
        let for_family = runtime.tools_for("home", &[], family);
        let made = for_family.call(make("zebra lantern")).await;
        assert!(made.expect("made").to_string().contains("zebra lantern"));
        let for_nobody = runtime.tools_for("plain", &[], None);
        for_nobody.call(make("water plants")).await.expect("made");
        let kept = store.load().expect("book").schedules;
        assert_eq!(kept[0].from_group, family);
        assert_eq!(kept[1].from_group, None);

        for (turn, reads_it) in [(family, true), (work, false), (None, false)] {
            let tools = runtime.tools_for("any", &[], turn);
            let listed = tools.call(ScheduleCommand::Load).await.expect("listed");
            let listed = listed.to_string();
            assert!(listed.contains("water plants"), "{listed}");
            assert_eq!(listed.contains("zebra lantern"), reads_it, "{listed}");
            assert_eq!(listed.contains(LEFT_OUT), !reads_it, "{listed}");
        }

        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(now_ms() + 2 * 3_600_000),
        });
        for _ in 0..2 {
            let run = tokio::time::timeout(Duration::from_secs(5), commands.recv())
                .await
                .expect("both are due")
                .expect("command");
            let Command::RunPrompt {
                session_id, prompt, ..
            } = run
            else {
                panic!("{run:?}");
            };
            let held = if prompt.contains("zebra") {
                family
            } else {
                None
            };
            assert_eq!(runtime.task_holds(&session_id), held, "{prompt}");
        }
        assert_eq!(runtime.task_holds("any"), None);
    }

    /// A skill set to run only when its person picks it cannot be started by a task the
    /// AI writes or starts, unless the person named it in the message being answered.
    /// Their own tasks with it, also those saved earlier, run as before.
    #[tokio::test]
    async fn a_helper_cannot_use_a_task_to_start_a_skill_only_the_person_starts() {
        const HOUR: i64 = 3_600_000;
        const ASKED: &str = "Look at my tasks and sort out the boiler bill";
        let mut skills = sovra_core::skills::builtin_skills();
        let mut pay = skills
            .iter()
            .find(|skill| skill.name == "table")
            .expect("a built-in procedure")
            .clone();
        "pay-bills".clone_into(&mut pay.name);
        "Pay the bills".clone_into(&mut pay.title);
        pay.aliases = Vec::new();
        pay.builtin = false;
        pay.auto_apply = false;
        skills.push(pay);
        let skills = sovra_core::skills::SkillCatalog::new(skills).expect("skills");
        // A task saved before this rule.
        let mut book = ScheduleBook::default();
        let saved = create_in_book(
            &mut book,
            "Bills",
            "every hour",
            "/pay-bills now",
            None,
            Timestamp(0),
            &LocalZone::utc(),
        )
        .expect("create");
        let store = Arc::new(MemoryScheduleStore::default());
        store.save(&book).expect("seed");

        let (events_tx, _events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(store.clone()),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            Surroundings {
                skills: Arc::new(RwLock::new(Arc::new(skills))),
                ..surroundings(
                    Arc::new(|| Some(LocalZone::utc())),
                    SearchClient::from_fn(|_| std::future::pending()),
                )
            },
        );
        let create = |prompt: &str| ScheduleCommand::Create {
            name: "Mine".into(),
            cadence: "every day at 9".into(),
            prompt: prompt.into(),
            send: None,
        };
        let run = || ScheduleCommand::RunNow {
            id: saved.id.clone(),
            session_id: None,
        };
        let resume = || ScheduleCommand::Resume {
            id: saved.id.clone(),
        };
        let helper = runtime.tools_for("a-chat", &[ASKED.into()], None);
        for command in [create("/pay-bills now"), run(), resume()] {
            let refused = helper
                .call(command.clone())
                .await
                .expect_err("only the person starts it");
            assert!(refused.contains("Schedules page"), "{refused}");
            assert!(commands.try_recv().is_err(), "{command:?} ran something");
            assert_eq!(store.load().expect("book"), book, "{command:?}");
        }
        let started = || async {
            let command = tokio::time::timeout(Duration::from_secs(5), commands.recv())
                .await
                .expect("the task runs")
                .expect("command");
            match command {
                Command::RunPrompt {
                    prompt, session_id, ..
                } => (prompt, session_id),
                other => panic!("{other:?}"),
            }
        };
        // It comes due, and the person presses Run now and makes one on the page.
        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(HOUR),
        });
        let (prompt, session_id) = started().await;
        assert_eq!(prompt, "/pay-bills now");
        runtime.run_finished(session_id, true, None);
        runtime.send(run());
        let (prompt, _) = started().await;
        assert_eq!(prompt, "/pay-bills now");
        runtime.send(create("/pay-bills each morning"));
        // The person named it before the AI asked back: it may write that task for them.
        let typed = ["Please run /pay-bills every evening".into(), "At 9".into()];
        let named = runtime.tools_for("a-chat", &typed, None);
        named
            .call(create("/pay-bills each evening"))
            .await
            .expect("the person asked for this skill");
        let prompts: Vec<_> = store
            .load()
            .expect("book")
            .schedules
            .into_iter()
            .map(|item| item.prompt)
            .collect();
        for made in ["/pay-bills each morning", "/pay-bills each evening"] {
            assert!(prompts.iter().any(|prompt| prompt == made), "{prompts:?}");
        }
    }
}
