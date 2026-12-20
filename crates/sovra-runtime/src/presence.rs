//! One Sovra per data folder, and what a second copy may ask of the first.
//!
//! The copy that owns a folder holds an OS lock in `<data>/running/` until its
//! process ends, and answers three words on a private loopback port: **show** (bring
//! the window forward, or open one), **status** (counts of what is running) and
//! **stop** (end in order). It accepts nothing else: no prompts, no approvals, no
//! reading of conversations and no control of the screen.
//!
//! This module also owns the orderly stop that a signal or **stop** begins, and the
//! counts ([`Residency`]) the window decides from when it closes.

mod control;
mod signals;

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};
use sovra_core::residency::{
    PresenceCommand, PresenceEvent, Residency, STOP_LIMIT, StopReason, Tracker, WindowState,
};
use sovra_core::{Command, Event};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle, JoinSet};

use crate::local_endpoint::{self, Active, CallError, OpenError, owner_lock, remove_descriptor};
use crate::private_storage::{read_private, write_private_now};
use signals::{Signal, Signals};

pub use control::{CONTROL_USAGE, ControlRequest, run_control};

/// Every word fits many times over.
const MAX_REQUEST: usize = 1024;
const MAX_ANSWER: usize = 16 * 1024;
/// How long a new connection has to show its secret.
const CREDENTIAL_TIMEOUT: Duration = Duration::from_secs(1);
/// One whole request, as the asking copy sees it. A copy that says nothing for this
/// long is stuck.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the window has to answer **show**: shorter than the request, so the
/// asking copy hears that the window is stuck instead of nothing at all.
const SHOW_TIMEOUT: Duration = Duration::from_secs(4);
/// A copy that holds the lock but has no window or port yet is starting (or on its
/// last step out); a cold start of a debug build takes several seconds.
const STARTING_LIMIT: Duration = Duration::from_secs(20);
/// Between two looks at a lock or a starting copy.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// Once everything is saved, how long the window has to leave by itself.
const EXIT_GRACE: Duration = Duration::from_secs(5);
/// How often finished replies are noticed. Nothing waits for this.
const REPLY_CHECK: Duration = Duration::from_millis(500);
const MAX_CONNECTIONS: usize = 8;

/// How long another copy may take before it counts as stuck. Tests shorten these.
#[derive(Clone, Copy)]
struct Patience {
    /// To start, or for its last step out once its port is closed.
    starting: Duration,
    /// To save and stop in order.
    stopping: Duration,
}

const PATIENCE: Patience = Patience {
    starting: STARTING_LIMIT,
    stopping: STOP_LIMIT,
};
const OWNER: &str = "owner.json";

#[derive(Debug, thiserror::Error)]
pub enum PresenceError {
    #[error("Sovra could not check whether it is already running: {0}")]
    Folder(String),
    #[error("Sovra is still running and could not be stopped.")]
    StillRunning,
    #[error("could not start the local connection")]
    Start(#[source] std::io::Error),
}

/// What a running copy says about itself. Counts and its own version only. Fields a
/// different version leaves out are empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunningCopy {
    pub version: String,
    /// The program file it was started from.
    pub executable: PathBuf,
    pub window: WindowState,
    /// It is saving and about to end.
    pub stopping: bool,
    pub running: Residency,
}

impl RunningCopy {
    /// One line for a status bar.
    pub fn line(&self) -> String {
        if self.stopping {
            return "Sovra is saving your work and closing.".to_owned();
        }
        let place = match self.window {
            WindowState::Starting => "Sovra is starting.",
            WindowState::Open => "Sovra is open.",
            WindowState::Closed => "Sovra is running with its window closed.",
        };
        format!("{place} {}", self.running.sentence())
    }

    /// What a second launch says once this copy's window is in front. Two builds can
    /// share one data folder; the person must not take this one for the new one.
    pub fn shown_instead_of(&self, version: &str, executable: &Path) -> String {
        if self.version == version && self.executable == executable {
            return "Sovra is already running, so its window was opened.".to_owned();
        }
        format!(
            "Sovra {} from {} is already running with the same saved work, so its window was \
             opened. The copy you just started (Sovra {version}) is not running. To use it, quit \
             the other one first.",
            self.version,
            self.executable.display()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Word {
    Show,
    Status,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Answer {
    copy: RunningCopy,
    /// For [`Word::Show`]: a window is in front now.
    #[serde(default)]
    shown: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct OwnerRecord {
    pid: u32,
    executable: PathBuf,
}

/// This process owns a data folder. Keep it until the process ends: another copy may
/// open the folder the moment it is dropped.
#[derive(Debug)]
pub struct Ownership {
    directory: PathBuf,
    lock: Arc<File>,
}

impl Ownership {
    /// Takes `<data>/running`, or says that another copy has it. Blocking.
    fn take(directory: &Path) -> Result<Self, OpenError> {
        let lock = owner_lock(directory)?;
        // Left by a copy that crashed: its port may belong to another program now.
        remove_descriptor(directory);
        let record = OwnerRecord {
            pid: std::process::id(),
            executable: std::env::current_exe().unwrap_or_default(),
        };
        let bytes =
            serde_json::to_vec(&record).map_err(|_| "Could not encode the owner.".to_owned())?;
        write_private_now(directory, OWNER, &bytes)?;
        Ok(Self {
            directory: directory.to_owned(),
            lock: Arc::new(lock),
        })
    }

    /// What the runtime needs to answer other copies. `exit` ends the process when
    /// its window does not leave by itself after everything was saved; `None` leaves
    /// the process alone (tests).
    pub fn config(&self, version: &str, exit: Option<ExitProcess>) -> PresenceConfig {
        PresenceConfig {
            directory: self.directory.clone(),
            lock: Arc::clone(&self.lock),
            version: version.to_owned(),
            exit,
        }
    }
}

/// Ends this process. `true` when everything was saved first.
pub type ExitProcess = Arc<dyn Fn(bool) + Send + Sync>;

/// Made by [`Ownership::config`].
pub struct PresenceConfig {
    directory: PathBuf,
    lock: Arc<File>,
    version: String,
    exit: Option<ExitProcess>,
}

impl std::fmt::Debug for PresenceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresenceConfig")
            .field("directory", &self.directory)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// What came of opening a data folder.
#[derive(Debug)]
pub enum Claim {
    /// Nobody else has it: start.
    Owner(Ownership),
    /// A running copy brought its window forward: this one has nothing to do.
    Shown(RunningCopy),
    /// A copy has the folder but did not answer, or could not show a window. Never
    /// start a second one on the same data; offer to try again or
    /// [`stop_and_claim`].
    NotAnswering,
}

/// Whether a copy of Sovra has a data folder open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Running {
    No,
    Yes(RunningCopy),
    /// Something holds the folder but does not answer.
    Silent,
}

/// Opens the data folder for this process, or shows the copy that has it already.
/// `directory` is `<data>/running`.
///
/// Waits for a copy that is starting or saving. Blocking for up to a minute: never
/// call it on a UI or async thread.
pub fn claim(directory: &Path) -> Result<Claim, PresenceError> {
    claim_within(directory, PATIENCE)
}

fn claim_within(directory: &Path, limits: Patience) -> Result<Claim, PresenceError> {
    block_on(async {
        let started = Instant::now();
        // It said that it is saving. Its port closes before its process ends, so the
        // silence that follows is not a copy that is stuck.
        let mut leaving = false;
        loop {
            match take(directory).await {
                Ok(ownership) => return Ok(Claim::Owner(ownership)),
                Err(OpenError::Failed(message)) => return Err(PresenceError::Folder(message)),
                Err(OpenError::Held) => {}
            }
            let patience = match ask(directory, Word::Show).await {
                Ok(answer) if answer.copy.stopping => {
                    leaving = true;
                    Duration::ZERO
                }
                Ok(answer) if answer.shown => return Ok(Claim::Shown(answer.copy)),
                Ok(answer) if answer.copy.window == WindowState::Starting => limits.starting,
                Err(CallError::Absent) => limits.starting,
                Ok(_) | Err(CallError::Invalid | CallError::Failed(_) | CallError::TimedOut) => {
                    Duration::ZERO
                }
            };
            let patience = if leaving {
                limits.stopping + limits.starting
            } else {
                patience
            };
            if started.elapsed() >= patience {
                return Ok(Claim::NotAnswering);
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    })?
}

/// Brings the running copy's window forward. Starts nothing. Blocking.
fn show(directory: &Path) -> Result<Running, PresenceError> {
    word(directory, Word::Show)
}

/// What the copy that has this folder is doing. Blocking.
fn status(directory: &Path) -> Result<Running, PresenceError> {
    word(directory, Word::Status)
}

/// Asks the running copy to save and end, and waits until it has. `Ok(false)` when
/// none was running. Never ends it by force. Blocking for up to a minute.
fn stop(directory: &Path) -> Result<bool, PresenceError> {
    if matches!(status(directory)?, Running::No) {
        return Ok(false);
    }
    block_on(async {
        match ask(directory, Word::Stop).await {
            Ok(_) => {}
            // It ended by itself between the two requests.
            Err(CallError::Absent) if is_free(directory).await => return Ok(true),
            Err(_) => return Err(PresenceError::StillRunning),
        }
        wait_until_free(directory, STOP_LIMIT + EXIT_GRACE + EXIT_GRACE)
            .await
            .map(|_| true)
            .ok_or(PresenceError::StillRunning)
    })?
}

/// "Stop it and open Sovra": asks a copy that did not answer to stop, then ends its
/// process, and takes the folder. Work that copy had not saved is lost, so ask the
/// person first. Blocking for up to about a minute.
pub fn stop_and_claim(directory: &Path) -> Result<Ownership, PresenceError> {
    block_on(async {
        // It may only have been slow: an orderly stop loses nothing.
        let asked = ask(directory, Word::Stop).await.is_ok();
        if asked
            && let Some(ownership) =
                wait_until_free(directory, STOP_LIMIT + EXIT_GRACE + EXIT_GRACE).await
        {
            return Ok(ownership);
        }
        for force in [false, true] {
            // Free already, or ended since the last look.
            if let Ok(ownership) = take(directory).await {
                return Ok(ownership);
            }
            let record: Option<OwnerRecord> = read_private(directory, OWNER)
                .await
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok());
            let told = record.is_some_and(|record| end_process(&record, force));
            // The first signal begins the same orderly stop as the request, which may
            // have failed for a healthy copy (no port, a full disk): let it save.
            let patience = if told && !force && !asked {
                STOP_LIMIT + EXIT_GRACE
            } else {
                EXIT_GRACE
            };
            if let Some(ownership) = wait_until_free(directory, patience).await {
                return Ok(ownership);
            }
        }
        Err(PresenceError::StillRunning)
    })?
}

fn word(directory: &Path, word: Word) -> Result<Running, PresenceError> {
    // Asking must not make a folder for someone who never opened Sovra.
    if !directory.exists() {
        return Ok(Running::No);
    }
    block_on(async {
        let started = Instant::now();
        loop {
            match ask(directory, word).await {
                Ok(answer) if word == Word::Show && !answer.shown && !answer.copy.stopping => {
                    return Ok(Running::Silent);
                }
                Ok(answer) => return Ok(Running::Yes(answer.copy)),
                // Nobody has the lock, or its owner is between lock and port.
                Err(CallError::Absent) => {
                    if is_free(directory).await {
                        return Ok(Running::No);
                    }
                    if started.elapsed() >= REQUEST_TIMEOUT {
                        return Ok(Running::Silent);
                    }
                }
                Err(_) => return Ok(Running::Silent),
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    })?
}

async fn ask(directory: &Path, word: Word) -> Result<Answer, CallError> {
    local_endpoint::call(directory, word, MAX_ANSWER, REQUEST_TIMEOUT).await
}

async fn take(directory: &Path) -> Result<Ownership, OpenError> {
    let directory = directory.to_owned();
    tokio::task::spawn_blocking(move || Ownership::take(&directory))
        .await
        .map_err(|_| OpenError::Failed("Local connection setup failed.".to_owned()))?
}

/// Whether nobody holds the folder. Holds the lock only for the look itself; a copy
/// that starts in that moment looks again.
async fn is_free(directory: &Path) -> bool {
    let directory = directory.to_owned();
    tokio::task::spawn_blocking(move || owner_lock(&directory).is_ok())
        .await
        .unwrap_or(false)
}

async fn wait_until_free(directory: &Path, limit: Duration) -> Option<Ownership> {
    let started = Instant::now();
    loop {
        if let Ok(ownership) = take(directory).await {
            return Some(ownership);
        }
        if started.elapsed() >= limit {
            return None;
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}

/// Ends the process a lock holder wrote down. The lock is still held, so its owner is
/// alive, and every owner writes itself down as soon as it has the lock. `false` when
/// there was nobody to tell.
fn end_process(record: &OwnerRecord, force: bool) -> bool {
    let Ok(pid) = i32::try_from(record.pid) else {
        return false;
    };
    if pid <= 1 || record.pid == std::process::id() || !is_the_program(record) {
        tracing::warn!("the recorded owner of this folder is not a running Sovra");
        return false;
    }
    tracing::warn!(pid, force, "ending a copy of Sovra that does not answer");
    #[cfg(unix)]
    {
        use nix::sys::signal::{Signal, kill};
        let signal = if force {
            Signal::SIGKILL
        } else {
            Signal::SIGTERM
        };
        kill(nix::unistd::Pid::from_raw(pid), signal).is_ok()
    }
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new("taskkill");
        command.args(["/PID", &pid.to_string()]);
        if force {
            command.arg("/F");
        }
        command.output().is_ok_and(|output| output.status.success())
    }
}

/// A process id can be given to another program once its owner is gone. Linux can say
/// which program it is; a replaced file reads as `<path> (deleted)`.
#[cfg(target_os = "linux")]
fn is_the_program(record: &OwnerRecord) -> bool {
    std::fs::read_link(format!("/proc/{}/exe", record.pid)).is_ok_and(|running| {
        let running = running.to_string_lossy();
        Path::new(running.strip_suffix(" (deleted)").unwrap_or(&running))
            == strip_deleted(&record.executable)
    })
}

#[cfg(target_os = "linux")]
fn strip_deleted(path: &Path) -> &Path {
    path.to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
        .map_or(path, Path::new)
}

#[cfg(not(target_os = "linux"))]
fn is_the_program(_: &OwnerRecord) -> bool {
    true
}

fn block_on<T>(work: impl Future<Output = T>) -> Result<T, PresenceError> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(PresenceError::Start)?
        .block_on(work))
}

/// When stopping began. Everyone who waits for Sovra to finish counts down from the
/// same moment, so two waits in a row do not add up.
#[derive(Debug, Clone, Default)]
pub(crate) struct StopClock(Arc<OnceLock<Instant>>);

impl StopClock {
    pub(crate) fn begin(&self) {
        let _ = self.0.set(Instant::now());
    }

    pub(crate) fn left(&self) -> Duration {
        self.0.get().map_or(STOP_LIMIT, |began| {
            STOP_LIMIT.saturating_sub(began.elapsed())
        })
    }
}

struct Incoming {
    word: Word,
    reply: oneshot::Sender<Answer>,
}

enum Note {
    Window(PresenceCommand),
    /// The runtime is stopping, whoever asked.
    Stopping,
}

pub(crate) struct PresenceRuntime {
    notes: Sender<Note>,
    replies: Sender<AbortHandle>,
    task: JoinHandle<()>,
}

impl PresenceRuntime {
    /// Starts answering, and puts the counting in front of `downstream`. Returns the
    /// sender every other service emits into.
    pub(crate) async fn start(
        config: PresenceConfig,
        downstream: Sender<Event>,
        commands: Sender<Command>,
        completion: crate::Completion,
        handle: &tokio::runtime::Handle,
    ) -> (Self, Sender<Event>) {
        let (tap, tapped) = async_channel::unbounded();
        let (replies, started) = async_channel::unbounded();
        let (counts, residency) = watch::channel(Residency::default());
        // Ends by itself once every service has dropped its sender, like the inbox:
        // the runtime waits for such tasks before it says that it has stopped.
        drop(handle.spawn(count(tapped, downstream.clone(), started, counts)));
        let endpoint = match Active::listen(&config.directory, Arc::clone(&config.lock)).await {
            Ok(endpoint) => Some(endpoint),
            Err(error) => {
                tracing::warn!(%error, "another copy of Sovra cannot reach this one");
                None
            }
        };
        let (notes, noted) = async_channel::unbounded();
        let worker = Worker {
            version: config.version,
            executable: std::env::current_exe().unwrap_or_default(),
            exit: config.exit,
            events: downstream,
            commands,
            completion,
            residency,
            window: WindowState::default(),
            stopping: false,
            pending: BTreeMap::new(),
            sequence: 0,
        };
        let task = handle.spawn(worker.run(endpoint, Signals::listen(), noted));
        (
            Self {
                notes,
                replies,
                task,
            },
            tap,
        )
    }

    pub(crate) fn send(&self, command: PresenceCommand) {
        let _ = self.notes.try_send(Note::Window(command));
    }

    /// Counts a reply until its task ends, however it ends.
    pub(crate) fn writing(&self, task: &JoinHandle<()>) {
        let _ = self.replies.try_send(task.abort_handle());
    }

    /// Other copies are told "closing" from here on.
    pub(crate) fn stopping(&self) {
        let _ = self.notes.try_send(Note::Stopping);
    }

    /// Closes the port. The folder's lock stays with the process.
    pub(crate) async fn close(self) {
        self.notes.close();
        let _ = self.task.await;
    }
}

/// Passes every event on and tells the window when the counts change.
async fn count(
    events: Receiver<Event>,
    downstream: Sender<Event>,
    started: Receiver<AbortHandle>,
    counts: watch::Sender<Residency>,
) {
    let mut tracker = Tracker::default();
    let mut replies: Vec<AbortHandle> = Vec::new();
    let mut check = tokio::time::interval(REPLY_CHECK);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut more_replies = true;
    loop {
        let changed = tokio::select! {
            event = events.recv() => {
                // Every sender is gone: the runtime is stopping.
                let Ok(event) = event else { break };
                let changed = tracker.observe(&event);
                // Forward first, so the window sees the change before what it means.
                if downstream.send(event).await.is_err() {
                    break;
                }
                changed
            }
            reply = started.recv(), if more_replies => {
                match reply {
                    Ok(reply) => replies.push(reply),
                    Err(_) => more_replies = false,
                }
                tracker.replies(replies.len())
            }
            _ = check.tick(), if !replies.is_empty() => {
                replies.retain(|reply| !reply.is_finished());
                tracker.replies(replies.len())
            }
        };
        if let Some(residency) = changed {
            counts.send_replace(residency);
            let _ = downstream
                .send(Event::Presence(PresenceEvent::Residency(residency)))
                .await;
        }
    }
}

struct Pending {
    deadline: tokio::time::Instant,
    reply: oneshot::Sender<Answer>,
}

struct Worker {
    version: String,
    executable: PathBuf,
    exit: Option<ExitProcess>,
    events: Sender<Event>,
    commands: Sender<Command>,
    completion: crate::Completion,
    residency: watch::Receiver<Residency>,
    window: WindowState,
    stopping: bool,
    /// Requests to show the window that it has not answered yet.
    pending: BTreeMap<u64, Pending>,
    sequence: u64,
}

impl Worker {
    async fn run(mut self, endpoint: Option<Active>, mut signals: Signals, notes: Receiver<Note>) {
        let (incoming_tx, incoming) = async_channel::bounded::<Incoming>(MAX_CONNECTIONS);
        let mut connections = JoinSet::new();
        let mut rest_until: Option<tokio::time::Instant> = None;
        loop {
            let overdue = self.pending.values().map(|pending| pending.deadline).min();
            tokio::select! {
                biased;
                note = notes.recv() => match note {
                    Ok(Note::Window(command)) => self.window_says(&command),
                    Ok(Note::Stopping) => self.stopping = true,
                    Err(_) => break,
                },
                signal = signals.next() => match signal {
                    Signal::Stop => self.begin_stop(StopReason::Signal),
                    // The terminal that started Sovra was closed. Nobody asked the
                    // agents to stop.
                    Signal::HangUp => tracing::info!("terminal closed; Sovra keeps running"),
                },
                request = incoming.recv() => if let Ok(request) = request {
                    self.answer(request).await;
                },
                () = wait_for(overdue) => {
                    let now = tokio::time::Instant::now();
                    while let Some(entry) = self.pending.first_entry() {
                        // Ids and deadlines both only grow.
                        if entry.get().deadline > now {
                            break;
                        }
                        let late = entry.remove();
                        let _ = late.reply.send(self.describe(false));
                    }
                }
                () = wait_for(rest_until), if rest_until.is_some() => rest_until = None,
                accepted = accept(endpoint.as_ref().map(|endpoint| &endpoint.listener)),
                    if rest_until.is_none() && connections.len() < MAX_CONNECTIONS =>
                {
                    match (accepted, &endpoint) {
                        (Ok(stream), Some(endpoint)) => {
                            let token = endpoint.descriptor.token.clone();
                            let incoming = incoming_tx.clone();
                            connections.spawn(async move {
                                let served = serve_connection(stream, &token, incoming);
                                if let Ok(Err(error)) =
                                    tokio::time::timeout(REQUEST_TIMEOUT, served).await
                                {
                                    tracing::debug!(%error, "refused a local request");
                                }
                            });
                        }
                        (Ok(_), None) => {}
                        (Err(error), _) => {
                            tracing::warn!(%error, "the local connection failed");
                            // A lasting failure (no file descriptors) must not spin.
                            rest_until = Some(tokio::time::Instant::now() + CREDENTIAL_TIMEOUT);
                        }
                    }
                }
                _ = connections.join_next(), if !connections.is_empty() => {}
            }
        }
        // A request already taken is answered before the copy goes: the one that asked
        // to stop would otherwise be told nothing and report a copy still running.
        // Dropping the unanswered ones ends their connections at once.
        self.pending.clear();
        drop(incoming);
        let answered = async { while connections.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(CREDENTIAL_TIMEOUT, answered).await;
        connections.abort_all();
        while connections.join_next().await.is_some() {}
        if let Some(endpoint) = endpoint {
            endpoint.close().await;
        }
    }

    fn describe(&self, shown: bool) -> Answer {
        Answer {
            copy: RunningCopy {
                version: self.version.clone(),
                executable: self.executable.clone(),
                window: self.window,
                stopping: self.stopping,
                running: *self.residency.borrow(),
            },
            shown,
        }
    }

    fn window_says(&mut self, command: &PresenceCommand) {
        match *command {
            PresenceCommand::Window(window) => self.window = window,
            PresenceCommand::Shown { request_id, shown } => {
                if let Some(pending) = self.pending.remove(&request_id) {
                    let _ = pending.reply.send(self.describe(shown));
                }
            }
        }
    }

    async fn answer(&mut self, Incoming { word, reply }: Incoming) {
        match word {
            Word::Status => {
                let _ = reply.send(self.describe(false));
            }
            Word::Stop => {
                self.begin_stop(StopReason::Asked);
                let _ = reply.send(self.describe(false));
            }
            // A window must not open on a copy that is leaving: the asking copy
            // waits for the folder and starts properly.
            Word::Show if self.stopping => {
                let _ = reply.send(self.describe(false));
            }
            Word::Show => {
                self.sequence += 1;
                let request_id = self.sequence;
                self.pending.insert(
                    request_id,
                    Pending {
                        deadline: tokio::time::Instant::now() + SHOW_TIMEOUT,
                        reply,
                    },
                );
                let _ = self
                    .events
                    .send(Event::Presence(PresenceEvent::Show { request_id }))
                    .await;
            }
        }
    }

    /// Saves and ends everything, then makes sure the process ends too.
    fn begin_stop(&mut self, reason: StopReason) {
        if std::mem::replace(&mut self.stopping, true) {
            return;
        }
        tracing::info!(?reason, "stopping in order");
        self.completion.clock.begin();
        let _ = self
            .events
            .try_send(Event::Presence(PresenceEvent::Stopping(reason)));
        let _ = self.commands.try_send(Command::Shutdown);
        if let Some(exit) = self.exit.clone() {
            let completion = self.completion.clone();
            // Outside the runtime, which is what it waits for.
            let guard = std::thread::Builder::new()
                .name("sovra-exit".into())
                .spawn(move || {
                    let saved = completion.wait(completion.clock.left());
                    // The window normally leaves at once and takes this thread along.
                    let (_held, never) = std::sync::mpsc::channel::<()>();
                    let _ = never.recv_timeout(EXIT_GRACE);
                    if !saved {
                        crate::terminal::end_owned_groups();
                    }
                    exit(saved);
                });
            if let Err(error) = guard {
                tracing::warn!(%error, "nothing will end a window that stays");
            }
        }
    }
}

async fn serve_connection(
    mut stream: TcpStream,
    token: &str,
    incoming: Sender<Incoming>,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt as _;
    let word =
        local_endpoint::read_request(&mut stream, token, MAX_REQUEST, CREDENTIAL_TIMEOUT).await?;
    let (reply, answer) = oneshot::channel();
    incoming
        .try_send(Incoming { word, reply })
        .map_err(|_| "Too many requests.")?;
    let answer = answer.await.map_err(|_| "Sovra ended.")?;
    let mut bytes = serde_json::to_vec(&answer).map_err(|_| "Could not encode the answer.")?;
    bytes.push(b'\n');
    stream
        .write_all(&bytes)
        .await
        .map_err(|error| crate::private_storage::io_error(&error))
}

async fn accept(listener: Option<&TcpListener>) -> std::io::Result<TcpStream> {
    match listener {
        Some(listener) => listener.accept().await.map(|(stream, _)| stream),
        None => std::future::pending().await,
    }
}

async fn wait_for(moment: Option<tokio::time::Instant>) {
    match moment {
        Some(moment) => tokio::time::sleep_until(moment).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests;
