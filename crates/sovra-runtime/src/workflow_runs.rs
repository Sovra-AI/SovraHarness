//! Runs workflows for the app: owns the driver, and turns a person's commands
//! into what the driver does and the driver's notices into events.
//!
//! - **The driver starts in the background.** The store it needs arrives once
//!   the database is open, and the runs an earlier Sovra left are read back
//!   after that. Nothing here holds the app up while that happens, and a
//!   command that arrives first is told "Sovra is still starting up. Try again
//!   in a moment."
//! - **It waits outside while the door is shut.** While Sovra is locked, while
//!   nobody is signed in, and while the saved data is being moved, there is no
//!   service and no driver: nothing starts, goes on, comes due, is answered or
//!   is read, and whoever asks is told why in a sentence. When the door shuts,
//!   a step that is going has a moment to end and be written down, and is cut
//!   off after it, as when Sovra closes. When the door opens, the service
//!   starts again as Sovra does: runs go on from what they wrote down, and a
//!   set time that has passed is dealt with as one that was missed.
//! - **One loop, and nothing slow in it.** Starting, stopping and answering
//!   each run as a task of their own, so a start that waits never holds up a
//!   stop. Reads are done together, a moment after something changed.
//! - **Notices are gathered, not passed on.** The driver sends a small notice
//!   for every entry a run writes. They are gathered for a moment and the
//!   screens are told once what the run, the list and the questions look like
//!   now, so a fast run is a few events and not hundreds. A slow screen never
//!   holds the driver up: after notices were missed everything shown is read
//!   again from the driver.
//! - **Every command is a person's.** Nothing here is reachable from
//!   `HelperRequest`.
//! - **A set time starts a run as a press does.** [`set_times`] says when a
//!   workflow is due, and the start is decided here by the same rules. It
//!   changes nothing that a screen or a phone is watching.
//! - **Off means nothing more is done.** The runs of a workflow that is turned
//!   off are stopped, and the driver holds each stop until it is saved. A new
//!   driver knows nothing of a stop that never was, so it is started only once
//!   every run of a workflow that is off has its stop written down.
//! - **A try is a run that changes nothing.** **Try it** starts a trial run
//!   of the workflow as the person has it open, read from the desk at that
//!   moment. It is watched, answered and stopped like any run. Nothing asks for
//!   one first. When one ends, the desk is told how it went, so that a screen
//!   can say it beside the workflow. The service keeps a list of the tries it
//!   has not told the desk of, and looks at them again after missed notices and
//!   once a minute, so an end nobody announced is heard of all the same.

mod followed;
mod in_chats;
mod on_their_way;
mod reader;
mod set_times;
mod watched;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use futures::{StreamExt as _, stream};
use sovra_core::Event;
use sovra_core::workflow_desk::{HelperAnswer, PersonAt, Tried, TurnedOff, WorkflowStanding};
use sovra_core::workflow_files::WorkflowFiles;
use sovra_core::workflow_runs::{
    LatestRun, MAX_NOT_RUN_SHOWN, MAX_QUESTIONS_SHOWN, MAX_RUNS_SHOWN, MadeFrom, NotRunRow,
    QuestionRow, RunRefusal, RunRow, RunWatch, RunsStanding, STARTING_UP, SetTimeRow, StartAnswer,
    StopWhat, TriesSoFar, TryAnswer, WAITING_ITS_TURN, WhyNot, WhyWaiting, WorkflowCommand,
    WorkflowEvent, WorkflowRuns as ListedRuns, may_try_now, next_starts, press_is_sound,
    room_for_a_try,
};
use sovra_core::workflows::{
    ActedFrom, ActionRunner, Definition, HeldTimes, MAX_RUNS_LISTED, OnExpiry, OpenWait, Outcome,
    RunCursor, RunEvent, RunId, RunIndex, RunListing, StartedBy, Step, StepId, TriggerEventId,
    TurnWent, WaitAbout, WaitId, Who, WhyNotStarted, WorkflowError, WorkflowId, WorkflowStore,
    runner_gaps, shared_builtin_actions, trial_result,
};
use sovra_core::{MemoryStore, Timestamp};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;

use self::followed::Followed;
use self::in_chats::InChats;
use self::on_their_way::{OnTheirWay, Place, Stop};
use self::reader::{Message, Read, RunsOverview, RunsPage};
pub(crate) use self::reader::{OpenQuestions, OpenedRun, RunsNotRead, RunsReader};
use self::set_times::{DueStart, DueWent, SavedTimes, SetTimes};
use self::watched::{Turn, Watched};
use crate::workflow_desk::{DeskDefinitions, DeskReader, PressedRun, RunDoor, turned_off_at};
use crate::workflow_door::{Inside, WorkflowDoor};
use crate::workflow_store::WorkflowStoreTaker;
use crate::workflow_talk::WorkflowTalk;
use crate::workflows::{
    DriverError, DriverPorts, DriverSettings, LiveActions, NotRunWhy, Notice, Notices, RunChange,
    RunSnapshot, StartOutcome, StartRequest, StartTrigger, Stopped, TrialRequest, TrialStarted,
    WorkflowClock, WorkflowDriver,
};

/// Commands that may wait their turn.
const QUEUE: usize = 256;
/// How long changes are gathered before the screens are told. Long enough
/// that a run which writes many entries at once is told a few times, short
/// enough that a person sees a step move.
const GATHER: Duration = Duration::from_millis(150);
/// How many runs may be marked as changed before everything is read again
/// instead of each of them.
const MOST_MARKED: usize = 1_024;
/// How long the rows of the workflows wait for the newest runs that have more
/// to say than is kept beside them, all of them together. A row whose run
/// did not come in that time goes out without it, and is made whole later.
const ROWS_WAIT: Duration = Duration::from_secs(1);
/// How many of those runs are read at once.
const READ_AT_ONCE: usize = 8;
/// How long stopping waits for a command that is being carried out.
const STOP_WAIT: Duration = Duration::from_secs(5);
/// When the door shuts: how long the commands that are being carried out have
/// to end, and after them how long a step that is going has.
const COMMANDS_END: Duration = Duration::from_secs(1);
const STEPS_END: Duration = Duration::from_secs(2);
/// How long the driver waits at the start for the connected apps to be read. It is one
/// small file, unless the computer keeps Sovra from it.
const APPS_WAIT: Duration = Duration::from_secs(10);
/// How many runs are remembered as a try or a real run, so that a question
/// can say which it belongs to without its run being read again.
const KINDS_KEPT: usize = 512;

const NOT_SET_UP: &str = "This copy of Sovra cannot run workflows.";
const NO_STORE: &str = "Sovra could not open where it keeps workflow runs, so workflows cannot \
                        run. Restart Sovra to try again.";
const NOT_READ: &str = "Sovra could not read its saved runs just now. Try again.";
const NOT_SAVED: &str = "Sovra could not read or save this run just now. Try again.";
const SHUT_DOWN: &str = "The part of Sovra that runs workflows has shut down.";
const TRY_AGAIN: &str = "Sovra cannot take this just now. Try again in a moment.";
const BUSY: &str = "Too many requests are waiting. Wait a moment and try again.";
const BAD_PRESS: &str = "Sovra could not tell this press of Run from another. Press Run again.";
const BAD_TRY_PRESS: &str =
    "Sovra could not tell this press of Test run from another. Press Test run again.";
const NOT_OPENED: &str = "Sovra could not read this workflow just now. Try again.";
const TRY_NOT_NOTED: &str = "Sovra could not save how a test run went beside its workflow. You \
                             can still see that test run under Past runs.";
const ONLY_A_TRY: &str = "This is a real run, and a real run gives every question its full \
                          time. Only a test run can be moved on.";
const WAITS_FOR_YOU: &str = "This one waits for you however long it takes, so there is nothing \
                             to move on. Choose one of its answers.";
const STOPPED: &str = "Stopped.";
const STOPPED_NOT_WRITTEN_DOWN: &str = "Stopped. Sovra could not write that down yet, and keeps \
                                        trying.";
const TURNED_OFF_MEANWHILE: &str =
    "This workflow was turned off as the run started, so the run was stopped.";
const TURNED_OFF_NOT_WRITTEN_DOWN: &str = "This workflow was turned off as the run started, so the run does nothing more. Sovra could \
     not write that down yet, and keeps trying.";
const RUNS_STILL_STOPPING: &str = "A workflow was turned off, and Sovra could not find its runs \
                                   to stop them yet. It goes on trying.";
const OFF_BEFORE_STARTING: &str = "Sovra could not stop the runs of a workflow that is off, so it \
                                   is not running any workflow yet. It goes on trying.";
const NOT_WRITTEN_DOWN: &str = "Sovra could not write this down yet. Everything is stopped while \
                                Sovra is open, and Sovra keeps trying to write it down.";

// ---------------------------------------------------------------------------
// What the composition root hands over
// ---------------------------------------------------------------------------

/// What carries a workflow's actions out.
pub enum WorkflowActions {
    /// The built-in actions, carried out for real. The runtime builds their
    /// runner from the inbox, the saved chats and the artifact library it
    /// already owns. `files` does the file actions: the composition root
    /// supplies the one over local disks, because the runtime may not name
    /// the crate that has it.
    BuiltIn { files: Arc<dyn WorkflowFiles> },
    /// A runner the caller brings, such as a test's script.
    Runner(Arc<dyn ActionRunner>),
}

/// What the runtime needs to run workflows.
pub struct WorkflowServices {
    /// Where runs are kept.
    pub store: WorkflowStoreTaker,
    pub actions: WorkflowActions,
    /// How long the driver waits for things. The defaults suit a running
    /// Sovra; a test shortens them.
    pub settings: DriverSettings,
    /// The clock and the time zone workflows go by. `None` is this
    /// computer's own; a test brings one that it moves by hand.
    pub clock: Option<WorkflowClock>,
}

impl WorkflowServices {
    pub fn new(store: WorkflowStoreTaker, actions: WorkflowActions) -> Self {
        Self {
            store,
            actions,
            settings: DriverSettings::default(),
            clock: None,
        }
    }
}

/// What the service is started with, once the runtime has built the runner.
/// It is started with the same again each time the door opens.
#[derive(Clone)]
pub(crate) struct BringUp {
    pub(crate) store: WorkflowStoreTaker,
    pub(crate) runner: Arc<dyn ActionRunner>,
    pub(crate) settings: DriverSettings,
    pub(crate) clock: Option<WorkflowClock>,
    /// Where it is written down when each workflow starts next, beside the
    /// workflows themselves. Without one it is known until Sovra closes.
    pub(crate) records: Option<Arc<dyn MemoryStore>>,
}

impl std::fmt::Debug for WorkflowActions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BuiltIn { .. } => "WorkflowActions::BuiltIn",
            Self::Runner(_) => "WorkflowActions::Runner",
        })
    }
}

impl std::fmt::Debug for WorkflowServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowServices")
            .field("actions", &self.actions)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// The handle
// ---------------------------------------------------------------------------

pub(crate) struct WorkflowRuns {
    messages: Sender<Message>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
}

/// What the service has from the desk, which keeps the workflows.
pub(crate) struct FromTheDesk {
    pub(crate) reader: DeskReader,
    /// Puts a workflow to use when a person presses **Run**.
    pub(crate) run_door: RunDoor,
    /// Each workflow the desk turns off, and where that was done.
    pub(crate) turned_off: Receiver<(WorkflowId, TurnedOff)>,
}

impl WorkflowRuns {
    /// Starts the service. It answers commands at once, and the driver comes
    /// up behind it.
    pub(crate) fn start(
        services: Option<BringUp>,
        desk: FromTheDesk,
        talk: WorkflowTalk,
        actions: LiveActions,
        door: WorkflowDoor,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (messages, inbox) = async_channel::bounded(QUEUE);
        let keeper = Keeper {
            services,
            desk,
            talk,
            actions,
            door,
            events: events.clone(),
            messages: messages.clone(),
        };
        let task = handle.spawn(keeper.keep(inbox));
        Self {
            messages,
            events,
            task,
        }
    }

    pub(crate) fn send(&self, command: WorkflowCommand) {
        let message = Message::Command {
            command,
            reply: None,
        };
        if let Err(full) = self.messages.try_send(message)
            && let Message::Command { command, .. } = full.into_inner()
        {
            let refusal = command.refused(WhyNot::NotNow, BUSY);
            let _ = self
                .events
                .try_send(Event::Workflow(WorkflowEvent::Refused(refusal)));
        }
    }

    /// Has the screens be told how `runs` stand until each has ended.
    pub(crate) fn follow(&self, runs: Vec<RunId>) {
        if self.messages.try_send(Message::Follow { runs }).is_err() {
            tracing::warn!("too much waits to be done to follow runs for lines in chats");
        }
    }

    /// The door for whoever asks on the person's behalf and has to give the
    /// answer back, such as a paired phone. It is a person's: never hand one
    /// to anything of the helper's.
    pub(crate) fn reader(&self) -> RunsReader {
        RunsReader::new(self.messages.clone())
    }

    /// Ends the service and the driver. Nothing is written: a step in flight
    /// is found unfinished when Sovra next starts, as after a crash.
    pub(crate) async fn stop(self) {
        self.messages.close();
        let mut task = self.task;
        if tokio::time::timeout(STOP_WAIT, &mut task).await.is_err() {
            tracing::warn!("workflow commands were still being carried out when Sovra stopped");
            task.abort();
        }
    }
}

/// What outlives the service when the door shuts. It is a few numbers and
/// nothing of what any workflow or run says.
#[derive(Default)]
struct AtTheDoor {
    /// What the screens show, shown again once the door is open.
    watched: Watched,
    listed: Option<WorkflowId>,
    /// The runs that lines in chats are about.
    followed: Followed,
    /// Workflows turned off with no driver to stop their runs.
    turned_off: BTreeMap<WorkflowId, TurnedOff>,
    /// Tries whose end the desk has not been told of.
    untold: BTreeMap<RunId, WorkflowId>,
    /// What was asked after the door had shut. It is not done.
    too_late: Option<Message>,
    shut_at: Option<Timestamp>,
}

/// Has the service there while the door is open, and speaks for it while it
/// is not.
struct Keeper {
    services: Option<BringUp>,
    desk: FromTheDesk,
    talk: WorkflowTalk,
    actions: LiveActions,
    door: WorkflowDoor,
    events: Sender<Event>,
    messages: Sender<Message>,
}

impl Keeper {
    /// Until Sovra closes.
    async fn keep(self, inbox: Receiver<Message>) {
        let mut waiting = AtTheDoor::default();
        // When workflows had to wait, for a time that passes meanwhile.
        let mut held = HeldTimes::default();
        while let Some(inside) = self.go_in(&inbox, &mut waiting, &mut held).await {
            let service = self.service(waiting, Arc::new(held.clone()));
            let shut = service.run(&inbox, &self.desk.turned_off, &self.door).await;
            // Everything it had open is let go of by now.
            drop(inside);
            let Some(left) = shut else { return };
            waiting = left;
            if self.window_forgets() {
                waiting.watched = Watched::default();
                waiting.listed = None;
            }
            tracing::info!(why = ?self.door.why_shut(), "workflows wait");
        }
    }

    /// Whether a window that showed a run does not any more. Whoever unlocks
    /// Sovra or signs in next begins with nothing open.
    fn window_forgets(&self) -> bool {
        match self.door.why_shut() {
            Some(WhyWaiting::Locked | WhyWaiting::SignedOut) => true,
            Some(WhyWaiting::MovingData | WhyWaiting::StartingUp) | None => false,
        }
    }

    /// Waits until the door is open, and answers whoever asks meanwhile.
    /// `None` when Sovra closes.
    async fn go_in(
        &self,
        inbox: &Receiver<Message>,
        waiting: &mut AtTheDoor,
        held: &mut HeldTimes,
    ) -> Option<Inside> {
        let clock = self.clock();
        let mut since = waiting.shut_at.take().unwrap_or_else(|| clock.now());
        let mut why = self.door.why_shut();
        if let Some(message) = waiting.too_late.take() {
            self.turn_away(message, waiting).await;
        }
        let mut desk_open = true;
        loop {
            tokio::select! {
                // In first, so that nobody is turned away from an open door.
                biased;
                inside = self.door.enter() => {
                    note(held, since, clock.now(), why);
                    return Some(inside);
                }
                other = self.door.no_longer(why) => {
                    let now = clock.now();
                    note(held, since, now, why);
                    (since, why) = (now, other);
                }
                turned_off = self.desk.turned_off.recv(), if desk_open => match turned_off {
                    Ok((id, how)) => {
                        waiting.turned_off.insert(id, how);
                    }
                    Err(_) => desk_open = false,
                },
                message = inbox.recv() => match message {
                    Ok(message) => self.turn_away(message, waiting).await,
                    Err(_) => return None,
                },
            }
        }
    }

    fn clock(&self) -> WorkflowClock {
        self.services
            .as_ref()
            .and_then(|services| services.clock.clone())
            .unwrap_or_else(|| WorkflowClock::system(crate::local_zone))
    }

    /// Why nothing can be done now, in the words a person is told.
    fn why(&self) -> &'static str {
        let Some(services) = &self.services else {
            return NOT_SET_UP;
        };
        // None: it has opened since.
        let why = self.door.why_shut().unwrap_or(WhyWaiting::StartingUp);
        // Without the database nobody will find out who is signed in.
        if why == WhyWaiting::StartingUp && services.store.has_none() {
            return NO_STORE;
        }
        why.words()
    }

    async fn turn_away(&self, message: Message, waiting: &mut AtTheDoor) {
        let why = self.why();
        match message {
            Message::Command { command, reply } => {
                if !self.window_forgets() {
                    remember(&command, &mut waiting.watched, &mut waiting.listed);
                }
                let refusal = WorkflowEvent::Refused(command.refused(WhyNot::NotNow, why));
                if let Some(reply) = reply {
                    let _ = reply.send(refusal.clone());
                }
                let _ = self.events.send(Event::Workflow(refusal)).await;
            }
            Message::Read(read) => read.refuse(if why == STARTING_UP {
                RunsNotRead::Starting
            } else {
                RunsNotRead::Unavailable(why)
            }),
            Message::Follow { runs } => {
                waiting.followed.add(runs);
            }
            // Whoever minds the set times has ended with the service, and
            // plans again when the next one does.
            Message::Due { .. } | Message::NotStarted { .. } => {}
        }
    }

    /// A service that begins as Sovra does: with nothing read, and its driver
    /// still to come up.
    fn service(&self, waiting: AtTheDoor, held: Arc<HeldTimes>) -> Service {
        let given = self.services.as_ref();
        let parts = Parts {
            desk: self.desk.reader.clone(),
            run_door: self.desk.run_door.clone(),
            talk: self.talk.clone(),
            definitions: Arc::new(DeskDefinitions::new(self.desk.reader.clone())),
            events: self.events.clone(),
            catalogue: self.actions.clone(),
            clock: self.clock(),
            held,
            one_try_at_a_time: Arc::default(),
            times: SavedTimes::new(given.and_then(|services| services.records.clone())),
        };
        let mut coming_up = JoinSet::new();
        let driver = match given {
            Some(services) => {
                coming_up.spawn(bring_up(services.clone(), parts.clone()));
                Driver::Starting
            }
            None => Driver::Absent(NOT_SET_UP),
        };
        Service {
            driver,
            coming_up,
            parts,
            watched: waiting.watched,
            on_their_way: OnTheirWay::default(),
            listed: waiting.listed,
            marked: Marked::default(),
            told_questions: None,
            told_standing: None,
            told_latest: BTreeMap::new(),
            told_from: None,
            followed: waiting.followed,
            turned_off_early: waiting.turned_off,
            store: None,
            settings: given.map_or_else(DriverSettings::default, |services| services.settings),
            asking: BTreeMap::new(),
            in_chats: InChats::default(),
            // One may have ended with nobody left to hear of it.
            look_at: waiting.untold.keys().cloned().collect(),
            untold: waiting.untold,
            looking: JoinSet::new(),
            jobs: JoinSet::new(),
            starting_by_the_clock: JoinSet::new(),
            set_times: watch::channel(BTreeMap::new()).1,
            messages: self.messages.clone(),
            notices: None,
        }
    }
}

fn note(held: &mut HeldTimes, since: Timestamp, until: Timestamp, why: Option<WhyWaiting>) {
    if let Some(why) = why {
        held.note(since, until, why);
    }
}

/// What a screen asked to be shown is remembered, and shown once the driver
/// is up without being asked for again. A change is not remembered: a person
/// presses again.
fn remember(command: &WorkflowCommand, watched: &mut Watched, listed: &mut Option<WorkflowId>) {
    match command {
        WorkflowCommand::OpenRun { run } => watched.open(run.clone()),
        WorkflowCommand::ListRuns { workflow } => *listed = Some(workflow.clone()),
        WorkflowCommand::RunNow { .. }
        | WorkflowCommand::TryNow { .. }
        | WorkflowCommand::StopRun { .. }
        | WorkflowCommand::StopWorkflow { .. }
        | WorkflowCommand::StopEverything { .. }
        | WorkflowCommand::ResumeEverything { .. }
        | WorkflowCommand::Answer { .. }
        | WorkflowCommand::FinishWaitNow { .. }
        | WorkflowCommand::MoreRuns { .. }
        | WorkflowCommand::ListQuestions => {}
    }
}

/// Starts the driver once its store is there. A store that cannot be reached
/// is tried again, so a database that is slow to open does not leave Sovra
/// without workflows until it is restarted.
async fn bring_up(services: BringUp, parts: Parts) -> Result<Up, &'static str> {
    let BringUp {
        store,
        runner,
        settings,
        clock: _,
        records: _,
    } = services;
    let Some(store) = store.take().await else {
        tracing::warn!("no store for workflow runs was handed over; workflows cannot run");
        return Err(NO_STORE);
    };
    let gaps = runner_gaps(&shared_builtin_actions(), runner.as_ref());
    if !gaps.is_empty() {
        tracing::warn!(
            gaps = gaps.len(),
            "the actions workflows may use and the actions that can be carried out differ"
        );
    }
    // A run that is taken up, or one that is due at once, may use a connected app.
    parts.catalogue.read(APPS_WAIT).await;
    let ports = DriverPorts {
        store: Arc::clone(&store),
        runner,
        catalogue: parts.catalogue.clone(),
        definitions: parts.definitions.clone(),
        clock: parts.clock.clone(),
        settings,
    };
    let mut stopped = BTreeMap::new();
    let mut told = false;
    loop {
        // What an earlier Sovra left is listed before the driver takes it up:
        // a try that ends as it is taken up is on no list afterwards, and no
        // one is listening for notices yet.
        let left = match store.runs_in_progress().await {
            Ok(left) => left,
            Err(error) => {
                tracing::warn!(%error, "unfinished workflow runs could not be listed; trying again");
                tokio::time::sleep(settings.retry_nap).await;
                continue;
            }
        };
        if let Err(error) = stop_what_is_off(&parts, store.as_ref(), &left, &mut stopped).await {
            tracing::warn!(%error, "the runs of a workflow that is off could not be stopped; no workflow is run until they are");
            if !std::mem::replace(&mut told, true) {
                parts
                    .tell(WorkflowEvent::Failed {
                        message: OFF_BEFORE_STARTING.to_owned(),
                    })
                    .await;
            }
            tokio::time::sleep(settings.retry_nap).await;
            continue;
        }
        match WorkflowDriver::start(ports.clone()).await {
            Ok(driver) => {
                return Ok(Up {
                    driver,
                    store,
                    left,
                    stopped,
                });
            }
            Err(error) => {
                tracing::warn!(%error, "the workflow driver could not start; trying again");
                tokio::time::sleep(settings.retry_nap).await;
            }
        }
    }
}

/// Writes a stop into every real run in `left` that a person turning its
/// workflow off should have stopped, before there is a driver to carry one on.
/// Sovra may have closed, or its store have failed, between the two. The driver
/// takes each run up with its stop in it, and ends it without a step.
///
/// A run they started by hand after that is no such run: they wanted it while
/// the workflow was off. Neither is a try, nor any run of a workflow that is
/// not on only because no clock starts it. A run whose
/// history cannot be trusted is left as it is, and the driver does nothing
/// with it. `stopped` gains each run that was stopped, by its workflow.
async fn stop_what_is_off(
    parts: &Parts,
    store: &dyn WorkflowStore,
    left: &[(RunId, WorkflowId)],
    stopped: &mut BTreeMap<WorkflowId, Vec<RunId>>,
) -> Result<(), WorkflowError> {
    let of: BTreeSet<WorkflowId> = left.iter().map(|(_, of)| of.clone()).collect();
    if of.is_empty() {
        return Ok(());
    }
    let off = parts
        .desk
        .off_among(of)
        .await
        .map_err(WorkflowError::Unavailable)?;
    let mut owner = None;
    for (run, workflow) in left {
        let Some(turned_off) = off.get(workflow) else {
            continue;
        };
        let stored = match store.load(run).await {
            Ok(stored) => stored,
            Err(WorkflowError::NotFound(_)) => continue,
            Err(error) => return Err(error),
        };
        let Ok(mut state) = stored.state() else {
            continue;
        };
        if state.is_trial() || !state.is_in_progress() || state.stopped().is_some() {
            continue;
        }
        let wanted = match state.started_by() {
            Some(StartedBy::ByHand { .. }) => state
                .started_at()
                .is_some_and(|began| began > turned_off.at),
            Some(StartedBy::AtATime { .. }) | None => false,
        };
        if wanted {
            continue;
        }
        let owner = match owner {
            Some(owner) => owner,
            None => *owner.insert(store.next_owner().await?),
        };
        // As a driver takes a run over: first that it is taken over, so a
        // step the last Sovra left open is known to be cut off, then the stop.
        let stop = RunEvent::Stopped {
            by: Who::Me,
            from: at(&turned_off.by),
        };
        for event in [RunEvent::Resumed, stop] {
            let entry = state.entry(owner, parts.clock.now(), event);
            state.apply(&entry)?;
            store.append(run, entry, RunIndex::of(&state)).await?;
        }
        tracing::info!(%workflow, %run, "a run of a workflow that is off was stopped before it was taken up");
        stopped
            .entry(workflow.clone())
            .or_default()
            .push(run.clone());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------

/// The driver once it is up, and what the service needs beside it.
struct Up {
    driver: WorkflowDriver,
    /// The store the driver runs on. It is asked for the list of a
    /// workflow's runs, which the driver does not keep.
    store: Arc<dyn WorkflowStore>,
    /// The runs that were in progress before the driver was started.
    left: Vec<(RunId, WorkflowId)>,
    /// Which of them were stopped then, by workflow: the workflow is off.
    stopped: BTreeMap<WorkflowId, Vec<RunId>>,
}

enum Driver {
    /// Its store has not arrived, or it has not started on it yet.
    Starting,
    Ready(WorkflowDriver),
    /// There is none, and why, in plain words.
    Absent(&'static str),
}

/// What every task of the service is given.
#[derive(Clone)]
struct Parts {
    desk: DeskReader,
    /// How a press of **Run** puts the workflow to use first.
    run_door: RunDoor,
    /// Where the questions and their answers are written.
    talk: WorkflowTalk,
    definitions: Arc<DeskDefinitions>,
    events: Sender<Event>,
    /// What a workflow may use now, connected apps included.
    catalogue: LiveActions,
    /// The clock the driver runs by.
    clock: WorkflowClock,
    /// When this Sovra was open and nothing could start.
    held: Arc<HeldTimes>,
    /// Held from counting the tries there are to starting one more, so two
    /// presses at once are not both counted as the last there is room for.
    one_try_at_a_time: Arc<tokio::sync::Mutex<()>>,
    /// When each workflow with a set time starts next, and the times at which
    /// it did not.
    times: SavedTimes,
}

impl Parts {
    async fn tell(&self, event: WorkflowEvent) {
        let _ = self.events.send(Event::Workflow(event)).await;
    }

    /// Tells the screens, and first whoever waits for the same answer.
    async fn answer(&self, reply: Option<oneshot::Sender<WorkflowEvent>>, event: WorkflowEvent) {
        if let Some(reply) = reply {
            let _ = reply.send(event.clone());
        }
        self.tell(event).await;
    }
}

/// The things a screen shows that a person can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shown {
    /// The watched run.
    Run,
    /// The listed workflow's runs.
    Runs,
    Questions,
}

/// What is known of a run that asks a question, read once and remembered.
struct AskingRun {
    /// It is a try.
    trial: bool,
    /// The chat it was started from.
    chat: Option<String>,
    /// Who each of its questions passes to when nobody answers in time, for
    /// the questions that do.
    asks_next: BTreeMap<StepId, Vec<Who>>,
    /// The version it keeps to, which says where an answer goes.
    definition: Option<Arc<Definition>>,
}

impl AskingRun {
    fn of(snapshot: &RunSnapshot) -> Self {
        let rows = snapshot
            .definition
            .as_ref()
            .map(|definition| definition.outline())
            .unwrap_or_default();
        Self {
            definition: snapshot.definition.clone(),
            trial: snapshot.trial,
            chat: snapshot.state.chat().map(str::to_owned),
            asks_next: rows
                .into_iter()
                .filter_map(|row| match row.step {
                    Step::AskMeFirst(ask) => match &ask.on_expiry {
                        OnExpiry::AskSomeoneElse { who, .. } => Some((ask.id.clone(), who.clone())),
                        OnExpiry::Refuse | OnExpiry::Skip => None,
                    },
                    Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
                })
                .collect(),
        }
    }

    /// Who is asked when nobody answers `wait` in time. Nobody after the
    /// question was passed on once.
    fn next_after(&self, wait: &WaitId) -> Vec<Who> {
        match wait.about {
            WaitAbout::Question { round: 1 } => {
                self.asks_next.get(&wait.step).cloned().unwrap_or_default()
            }
            WaitAbout::Question { .. } | WaitAbout::Trouble { .. } => Vec::new(),
        }
    }
}

/// What changed since the screens were last told.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent marks, each taken up by itself"
)]
#[derive(Default)]
struct Marked {
    runs: BTreeSet<RunId>,
    workflows: BTreeSet<WorkflowId>,
    /// Everything that is shown is read again: notices were missed, or a
    /// command was carried out.
    everything: bool,
    /// How the runs of every workflow stand is read again, and not only of
    /// those in `workflows`: Sovra has just started, or notices were missed.
    every_workflow: bool,
    /// The open questions and how things stand overall are read again. They
    /// are with anything else that is marked, so this is for when nothing is.
    overall: bool,
    /// Workflows whose newest run could not be read, so that their rows say
    /// what is kept beside it. They are read again as the others are, but
    /// nobody is told that something is missing because of it.
    rows_without_run: BTreeSet<WorkflowId>,
    /// Followed runs that were just asked for or could not be read. Nobody is
    /// told that something is missing because of these either.
    lines: BTreeSet<RunId>,
    /// What a person asked to be shown, so it is told even when nothing
    /// changed.
    asked: BTreeSet<Shown>,
    /// Something was asked for, so the screens are told now, not in a moment.
    now: bool,
    /// Something could not be read, so it is read again after a longer pause
    /// than changes are gathered for.
    unread: bool,
}

impl Marked {
    fn any(&self) -> bool {
        self.missing() || !self.rows_without_run.is_empty() || !self.lines.is_empty()
    }

    /// Whether what the screens were told last may not be how things are.
    fn missing(&self) -> bool {
        self.everything
            || self.every_workflow
            || self.overall
            || !self.asked.is_empty()
            || !self.runs.is_empty()
            || !self.workflows.is_empty()
    }
}

/// What a finished task asks of the loop.
#[derive(Default)]
struct After {
    /// The run that was started, for the window to watch.
    watch: Option<RunId>,
    /// When the person at the window asked for that start. None for a start
    /// from anywhere else, which never changes what the window watches.
    turn: Option<Turn>,
    /// Tries that are going, or were a moment ago: the desk has to be told
    /// how each of them ends.
    trying: Vec<(RunId, WorkflowId)>,
    /// The task only read: nothing a screen shows has to be read again
    /// because of it.
    nothing_changed: bool,
}

impl After {
    fn nothing_changed() -> Self {
        Self {
            nothing_changed: true,
            ..Self::default()
        }
    }
}

/// How one try stands for the desk.
enum TryStands {
    /// It has not ended.
    Going,
    /// The desk has been told, or there is nothing to tell it.
    DealtWith,
    /// It could not be read just now.
    Unread,
}

/// What a look at the tries came to.
#[derive(Default)]
struct Looked {
    dealt_with: Vec<RunId>,
    /// These have to be looked at again: they could not be read.
    unread: Vec<RunId>,
}

struct Service {
    driver: Driver,
    /// The one task that starts the driver, until it has.
    coming_up: JoinSet<Result<Up, &'static str>>,
    parts: Parts,
    /// The run a screen is watching.
    watched: Watched,
    on_their_way: OnTheirWay,
    /// The workflow whose runs a screen lists.
    listed: Option<WorkflowId>,
    marked: Marked,
    /// The questions and the standing as the screens were last told, so they
    /// are told again only when these change.
    told_questions: Option<(Vec<QuestionRow>, usize)>,
    told_standing: Option<RunsStanding>,
    /// How each workflow's runs stand, as the screens were last told.
    told_latest: BTreeMap<WorkflowId, LatestRun>,
    /// The watched run whose workflow the screens have already been given.
    told_from: Option<RunId>,
    /// The runs that lines in chats are about.
    followed: Followed,
    /// Workflows turned off before the driver was up. Their runs are stopped
    /// once it is.
    turned_off_early: BTreeMap<WorkflowId, TurnedOff>,
    /// Where runs are kept, once the driver is up.
    store: Option<Arc<dyn WorkflowStore>>,
    settings: DriverSettings,
    /// What is known of the runs that ask questions, as far as it has been
    /// read. None of it changes while a run goes on.
    asking: BTreeMap<RunId, AskingRun>,
    /// Where each open question stands in a chat.
    in_chats: InChats,
    /// Tries whose end the desk has not been told of, each with its
    /// workflow. A try stays here until it has ended and the desk knows, so
    /// that an end whose notice was dropped is not lost.
    untold: BTreeMap<RunId, WorkflowId>,
    /// Which of `untold` to look at next: each may have ended.
    look_at: BTreeSet<RunId>,
    /// The one task that looks at them. One at a time, so many missed
    /// notices are one more look and not many.
    looking: JoinSet<Looked>,
    jobs: JoinSet<After>,
    /// The one task that waits for set times. It is there once the driver is
    /// up, and ends before it.
    starting_by_the_clock: JoinSet<()>,
    /// What that task last told the screens.
    set_times: watch::Receiver<BTreeMap<WorkflowId, SetTimeRow>>,
    /// The way in to this service, for that task.
    messages: Sender<Message>,
    /// What the driver says has changed, once it is up.
    notices: Option<Notices>,
}

impl Service {
    /// Until the door shuts, and then what is still to be done once it is open
    /// again; or until Sovra closes, and then `None`. Either way nothing that
    /// is saved is open any more afterwards.
    async fn run(
        mut self,
        inbox: &Receiver<Message>,
        turned_off: &Receiver<(WorkflowId, TurnedOff)>,
        door: &WorkflowDoor,
    ) -> Option<AtTheDoor> {
        let mut tell_at: Option<tokio::time::Instant> = None;
        let mut look_over: Option<tokio::time::Instant> = None;
        let mut desk_open = true;
        let mut too_late = None;
        let shut = loop {
            tokio::select! {
                () = door.shut() => break true,
                message = inbox.recv() => match message {
                    // It was asked after the door had shut, and only looked
                    // at first.
                    Ok(message) if door.why_shut().is_some() => {
                        too_late = Some(message);
                        break true;
                    }
                    Ok(Message::Command { command, reply }) => {
                        // Turning a workflow off comes in by another way. What
                        // was turned off before this was pressed is taken up
                        // before it.
                        while let Ok((id, how)) = turned_off.try_recv() {
                            self.turned_off(id, how);
                        }
                        self.command(command, reply).await;
                    }
                    Ok(Message::Read(read)) => self.read(read).await,
                    Ok(Message::Due { due, reply }) => self.start_due(due, reply),
                    Ok(Message::NotStarted { workflow }) => {
                        self.marked.workflows.insert(workflow);
                    }
                    // Without a driver they are told of once it is up, with
                    // everything else.
                    Ok(Message::Follow { runs }) => {
                        self.marked.lines.extend(self.followed.add(runs));
                    }
                    Err(_) => break false,
                },
                id = turned_off.recv(), if desk_open => match id {
                    Ok((id, how)) => self.turned_off(id, how),
                    Err(_) => desk_open = false,
                },
                Some(driver) = self.coming_up.join_next(), if !self.coming_up.is_empty() => {
                    self.notices = self.came_up(driver.unwrap_or(Err(SHUT_DOWN)));
                }
                notice = next_notice(&mut self.notices) => match notice {
                    Some(notice) => self.noticed(notice),
                    None => self.notices = None,
                },
                () = wait_until(tell_at), if tell_at.is_some() => {
                    tell_at = None;
                    self.tell_what_changed().await;
                }
                () = wait_until(look_over), if look_over.is_some() => {
                    look_over = None;
                    self.look_at.extend(self.untold.keys().cloned());
                }
                Some(done) = self.jobs.join_next(), if !self.jobs.is_empty() => {
                    if let Ok(after) = done {
                        self.done(after);
                    }
                }
                stands = self.in_chats.written() => {
                    // Each question says which chat it stands in.
                    self.marked.overall |= stands;
                }
                Some(looked) = self.looking.join_next(), if !self.looking.is_empty() => {
                    let looked = looked.unwrap_or_default();
                    for run in looked.dealt_with {
                        // It has ended, whether or not anyone was told.
                        self.marked.workflows.extend(self.untold.remove(&run));
                        self.marked.runs.insert(run);
                    }
                    self.look_at.extend(looked.unread);
                }
            }
            self.look_at_tries();
            if let Driver::Ready(driver) = &self.driver {
                self.in_chats.write(&self.parts, driver, &self.settings);
            }
            // No notice is relied on alone: a try whose end is not heard of
            // would never count.
            if self.untold.is_empty() {
                look_over = None;
            } else if look_over.is_none() {
                look_over = Some(tokio::time::Instant::now() + self.settings.longest_nap);
            }
            if self.marked.any() {
                let now = tokio::time::Instant::now();
                let unread = std::mem::take(&mut self.marked.unread);
                let due = if std::mem::take(&mut self.marked.now) {
                    now
                } else if unread {
                    now + self.settings.retry_nap
                } else {
                    now + GATHER
                };
                // Never put off: news that comes during a longer pause is
                // told as soon as news ever is.
                tell_at = Some(tell_at.map_or(due, |at| at.min(due)));
            }
        };
        let shut_at = Some(self.parts.clock.now());
        self.end(shut).await;
        shut.then(|| AtTheDoor {
            shut_at,
            watched: std::mem::take(&mut self.watched),
            listed: self.listed.take(),
            followed: self.followed.untold(),
            turned_off: std::mem::take(&mut self.turned_off_early),
            untold: std::mem::take(&mut self.untold),
            too_late,
        })
    }

    /// Ends everything this service has going. With `hear_out`, what a person
    /// asked for a moment ago and a step that is going get to end by
    /// themselves, for a short while.
    async fn end(&mut self, hear_out: bool) {
        self.starting_by_the_clock.shutdown().await;
        self.looking.shutdown().await;
        // A driver that came up just now is one to be shut down as well.
        self.coming_up.abort_all();
        while let Some(came) = self.coming_up.join_next().await {
            if let Ok(Ok(up)) = came {
                up.driver.shutdown().await;
            }
        }
        if hear_out {
            let _ = tokio::time::timeout(COMMANDS_END, async {
                while self.jobs.join_next().await.is_some() {}
            })
            .await;
            if let Driver::Ready(driver) = &self.driver {
                driver.close(STEPS_END).await;
            }
        }
        self.in_chats.finish().await;
        self.jobs.shutdown().await;
        if let Driver::Ready(driver) = &self.driver {
            driver.shutdown().await;
        }
    }

    /// A task has ended: takes up what it asks for.
    fn done(&mut self, after: After) {
        if let (Some(run), Some(turn)) = (after.watch, after.turn)
            && self.watched.started(turn, run)
        {
            self.marked.asked.insert(Shown::Run);
        }
        // A try may have ended before it is put on the list, and its notice
        // been read already, so each is looked at once now.
        for (run, workflow) in after.trying {
            self.look_at.insert(run.clone());
            self.untold.insert(run, workflow);
        }
        // The command changed something, and its notices may have been
        // gathered already.
        if !after.nothing_changed {
            self.marked.everything = true;
            self.marked.now = true;
        }
    }

    /// Looks at the tries that may have ended, and tells the desk how those
    /// that have went. A look that is still going is not joined by another:
    /// what is marked meanwhile is looked at after it.
    fn look_at_tries(&mut self) {
        if self.look_at.is_empty() || !self.looking.is_empty() {
            return;
        }
        let Driver::Ready(driver) = &self.driver else {
            return;
        };
        let at: Vec<(RunId, WorkflowId)> = std::mem::take(&mut self.look_at)
            .into_iter()
            .filter_map(|run| self.untold.get_key_value(&run))
            .map(|(run, workflow)| (run.clone(), workflow.clone()))
            .collect();
        if at.is_empty() {
            return;
        }
        let (parts, driver, settings) = (self.parts.clone(), driver.clone(), self.settings);
        self.looking.spawn(async move {
            let mut looked = Looked::default();
            for (run, workflow) in at {
                match hear_how_it_went(&parts, &driver, &settings, &run, &workflow).await {
                    TryStands::Going => {}
                    TryStands::DealtWith => looked.dealt_with.push(run),
                    TryStands::Unread => looked.unread.push(run),
                }
            }
            if !looked.unread.is_empty() {
                tokio::time::sleep(settings.retry_nap).await;
            }
            looked
        });
    }

    /// The driver is up, or there will be none.
    fn came_up(&mut self, driver: Result<Up, &'static str>) -> Option<Notices> {
        match driver {
            Ok(Up {
                driver,
                store,
                left,
                stopped,
            }) => {
                self.store = Some(store);
                let notices = driver.subscribe();
                let early = std::mem::take(&mut self.turned_off_early);
                self.driver = Driver::Ready(driver.clone());
                // One that was off already when the driver was started has no
                // run left to stop. Another was turned off since.
                for (workflow, turned_off) in early {
                    if !stopped.contains_key(&workflow) {
                        self.stop_runs_of(workflow, turned_off);
                    }
                }
                let parts = self.parts.clone();
                self.jobs.spawn(async move {
                    After {
                        trying: settle_what_was_left(&parts, &driver, left, stopped).await,
                        ..After::default()
                    }
                });
                let (known, set_times) = watch::channel(BTreeMap::new());
                self.set_times = set_times;
                let times = SetTimes::new(
                    self.parts.desk.clone(),
                    self.parts.times.clone(),
                    self.parts.clock.clone(),
                    Arc::clone(&self.parts.held),
                    self.settings,
                    self.parts.events.clone(),
                    self.messages.clone(),
                    known,
                );
                self.starting_by_the_clock.spawn(times.keep());
                self.marked.everything = true;
                self.marked.every_workflow = true;
                Some(notices)
            }
            Err(why) => {
                self.driver = Driver::Absent(why);
                None
            }
        }
    }

    fn noticed(&mut self, notice: Notice) {
        match notice {
            Notice::Run {
                run,
                workflow,
                what,
                ..
            } => {
                // The desk is told how a try went. One that is not on the
                // list yet is looked at when it is put there.
                if what == RunChange::Ended && self.untold.contains_key(&run) {
                    self.look_at.insert(run.clone());
                }
                if self.marked.runs.len() >= MOST_MARKED {
                    self.marked.runs.clear();
                    self.marked.workflows.clear();
                    self.marked.everything = true;
                    self.marked.every_workflow = true;
                } else {
                    self.marked.runs.insert(run);
                    self.marked.workflows.insert(workflow);
                }
            }
            Notice::NotRun { workflow } => {
                self.marked.workflows.insert(workflow);
            }
            // What was missed is not guessed at: everything shown is read
            // again from the driver.
            Notice::EverythingStopped { .. } => self.marked.everything = true,
            Notice::Missed { .. } => {
                self.marked.everything = true;
                self.marked.every_workflow = true;
                // The end of a try may be among them, and would not be told
                // again.
                self.look_at.extend(self.untold.keys().cloned());
            }
        }
    }

    /// The desk turned this workflow off: its runs in progress stop.
    fn turned_off(&mut self, id: WorkflowId, turned_off: TurnedOff) {
        match &self.driver {
            Driver::Ready(_) => self.stop_runs_of(id, turned_off),
            Driver::Starting => {
                self.turned_off_early.insert(id, turned_off);
            }
            Driver::Absent(_) => {}
        }
    }

    /// Stops every run in progress of a workflow that was turned off, on a
    /// task of its own. Each run's history says that its stop came from where
    /// that was done.
    fn stop_runs_of(&mut self, workflow: WorkflowId, turned_off: TurnedOff) {
        let Driver::Ready(driver) = &self.driver else {
            return;
        };
        let (parts, driver, settings) = (self.parts.clone(), driver.clone(), self.settings);
        let place = self.on_their_way.stop(Stop {
            what: StopWhat::TurnedOff(workflow.clone()),
            by: turned_off.by.clone(),
        });
        self.jobs.spawn(async move {
            stop_turned_off(&parts, &driver, &settings, workflow, turned_off).await;
            drop(place);
            After::default()
        });
    }

    /// The set time of a workflow has come. The start has a task of its own,
    /// as a press has. What it changes is told through the driver's notices,
    /// and no screen is given its run to watch.
    fn start_due(&mut self, due: DueStart, reply: oneshot::Sender<DueWent>) {
        // Without an answer the same time is asked for again.
        let (Driver::Ready(driver), Some(store)) = (&self.driver, self.store.clone()) else {
            return;
        };
        let (parts, driver) = (self.parts.clone(), driver.clone());
        let mut place = self.on_their_way.start(&due.workflow);
        self.jobs.spawn(async move {
            let went = start_at_its_time(&parts, &driver, store.as_ref(), &mut place, &due).await;
            let _ = reply.send(went);
            After::nothing_changed()
        });
    }

    /// Answers whoever reads without a screen. What a screen watches and
    /// lists is left as it is.
    async fn read(&mut self, read: Read) {
        let driver = match &self.driver {
            Driver::Ready(driver) => driver.clone(),
            Driver::Starting => return read.refuse(RunsNotRead::Starting),
            Driver::Absent(why) => return read.refuse(RunsNotRead::Unavailable(why)),
        };
        let parts = self.parts.clone();
        match read {
            Read::Run { run, reply } => {
                self.jobs.spawn(async move {
                    let opened = watch(&parts, &Reads::new(&driver), &run)
                        .await
                        .map(|(run, made_from)| OpenedRun { run, made_from })
                        .map_err(|error| not_read(&error));
                    let _ = reply.send(opened);
                    After::nothing_changed()
                });
            }
            Read::Runs {
                workflow,
                after,
                limit,
                reply,
            } => {
                let Some(store) = self.store.clone() else {
                    let _ = reply.send(Err(RunsNotRead::Starting));
                    return;
                };
                self.jobs.spawn(async move {
                    let page = runs_page(&parts, &driver, store.as_ref(), workflow, after, limit)
                        .await
                        .map_err(|error| not_read(&error));
                    let _ = reply.send(page);
                    After::nothing_changed()
                });
            }
            Read::Questions { reply } => {
                let read = self.up_to_date().await;
                let questions =
                    self.told_questions
                        .as_ref()
                        .filter(|_| read)
                        .map(|(questions, more)| OpenQuestions {
                            questions: questions.clone(),
                            more: *more,
                        });
                let _ = reply.send(questions.ok_or_else(could_not_read));
            }
            Read::Overview { reply } => {
                let read = self.up_to_date().await;
                let overview = self
                    .told_standing
                    .as_ref()
                    .filter(|_| read)
                    .map(|standing| RunsOverview {
                        standing: standing.clone(),
                        latest: self.told_latest.values().cloned().collect(),
                        next_starts: next_starts(
                            standing,
                            &self.set_times.borrow(),
                            &self.parts.clock.zone(),
                            self.parts.clock.now(),
                        ),
                    });
                let _ = reply.send(overview.ok_or_else(could_not_read));
            }
        }
    }

    /// Takes in everything the driver has said has changed, and tells the
    /// screens of it now and not in a moment. What was told last is then how
    /// things are: whoever was just told that something is done reads it
    /// done. False when something could not be read.
    async fn up_to_date(&mut self) -> bool {
        while let Some(notice) = self.notices.as_mut().and_then(Notices::next_already_here) {
            self.noticed(notice);
        }
        if self.marked.any() {
            self.tell_what_changed().await;
        }
        !self.marked.missing()
    }

    async fn command(
        &mut self,
        command: WorkflowCommand,
        reply: Option<oneshot::Sender<WorkflowEvent>>,
    ) {
        let driver = match &self.driver {
            Driver::Ready(driver) => driver.clone(),
            Driver::Starting => {
                remember(&command, &mut self.watched, &mut self.listed);
                let refusal = command.refused(WhyNot::NotNow, STARTING_UP);
                self.parts
                    .answer(reply, WorkflowEvent::Refused(refusal))
                    .await;
                return;
            }
            Driver::Absent(why) => {
                let refusal = command.refused(WhyNot::NotNow, *why);
                self.parts
                    .answer(reply, WorkflowEvent::Refused(refusal))
                    .await;
                return;
            }
        };
        match command {
            // Reads are done with the next telling, which is now.
            WorkflowCommand::OpenRun { run } => {
                self.watched.open(run);
                self.marked.asked.insert(Shown::Run);
                self.marked.now = true;
            }
            WorkflowCommand::ListRuns { workflow } => {
                self.listed = Some(workflow);
                self.marked.asked.insert(Shown::Runs);
                self.marked.now = true;
            }
            WorkflowCommand::ListQuestions => {
                self.marked.asked.insert(Shown::Questions);
                self.marked.now = true;
            }
            // A later page is read once, for whoever asked, and is not told
            // again when something changes: only the newest page is.
            WorkflowCommand::MoreRuns { workflow, after } => {
                let Some(store) = self.store.clone() else {
                    return;
                };
                let parts = self.parts.clone();
                self.jobs.spawn(async move {
                    more_runs(&parts, &driver, store.as_ref(), workflow, after).await;
                    After::nothing_changed()
                });
            }
            // Everything that changes something has a task of its own, so a
            // start that waits never holds up a stop or an answer.
            command @ (WorkflowCommand::RunNow { .. }
            | WorkflowCommand::TryNow { .. }
            | WorkflowCommand::StopRun { .. }
            | WorkflowCommand::StopWorkflow { .. }
            | WorkflowCommand::StopEverything { .. }
            | WorkflowCommand::ResumeEverything { .. }
            | WorkflowCommand::Answer { .. }
            | WorkflowCommand::FinishWaitNow { .. }) => {
                let Some(store) = self.store.clone() else {
                    return;
                };
                let parts = self.parts.clone();
                // Its turn is taken now, and not when the start is answered:
                // the person may open another run in the meantime.
                let turn = (reply.is_none() && starts_at_the_window(&command))
                    .then(|| self.watched.start());
                let place = self.on_their_way.place(&command);
                self.jobs.spawn(async move {
                    After {
                        turn,
                        ..carry_out(&parts, &driver, store.as_ref(), command, place, reply).await
                    }
                });
            }
        }
    }

    /// Finds out, for each run that has an open question, whether it is a
    /// try and who its questions pass to. A run is read once for that, and
    /// remembered. Gives back the runs that could not be read.
    async fn who_is_asking(&mut self, reads: &Reads<'_>, open: &[OpenWait]) -> Vec<RunId> {
        let mut unread = Vec::new();
        if self.asking.len() > KINDS_KEPT {
            self.asking.clear();
        }
        for open in open.iter().take(MAX_QUESTIONS_SHOWN) {
            if self.asking.contains_key(&open.run) {
                continue;
            }
            // A run that cannot be read just now is asked about again a
            // little later. Until then its question is shown as a real one,
            // which claims nothing a try does not also keep to.
            match reads.run(&open.run).await {
                Ok(snapshot) => {
                    self.asking
                        .insert(open.run.clone(), AskingRun::of(&snapshot));
                }
                Err(_) => unread.push(open.run.clone()),
            }
        }
        unread
    }

    /// Reads what changed from the driver and tells the screens: the watched
    /// run, the listed workflow's runs, the open questions, and how things
    /// stand overall. The last two are told only when they differ from what
    /// was told before, unless a person asked.
    ///
    /// What changed and could not be read is marked again, so that a run
    /// which ended while its store was busy is not shown as going for good.
    async fn tell_what_changed(&mut self) {
        let marked = std::mem::take(&mut self.marked);
        let Driver::Ready(driver) = &self.driver else {
            return;
        };
        let driver = driver.clone();
        let mut again = Marked::default();
        let asked = |shown| marked.asked.contains(&shown);
        // A run that is opened comes with the workflow it was made from, also
        // when it can only be read later.
        if asked(Shown::Run) {
            self.told_from = None;
        }
        let open = match driver.open_questions().await {
            Ok(open) => open,
            Err(error) => {
                tracing::warn!(%error, "open workflow questions could not be read");
                if !marked.asked.is_empty() {
                    self.parts
                        .tell(WorkflowEvent::Failed {
                            message: NOT_READ.to_owned(),
                        })
                        .await;
                }
                // Whoever asked has been told, and is not told so again. What
                // they asked for is still wanted.
                if asked(Shown::Run) {
                    again.runs.extend(self.watched.run().cloned());
                }
                if asked(Shown::Runs) {
                    again.workflows.extend(self.listed.clone());
                }
                again.runs.extend(marked.runs);
                again.workflows.extend(marked.workflows);
                again.rows_without_run = marked.rows_without_run;
                again.lines = marked.lines;
                again.everything = marked.everything;
                again.every_workflow = marked.every_workflow;
                again.overall = true;
                self.read_again(again);
                return;
            }
        };

        let reads = Reads::new(&driver);
        if let Some(run) = self.watched.run().cloned()
            && (asked(Shown::Run) || marked.everything || marked.runs.contains(&run))
        {
            match watch(&self.parts, &reads, &run).await {
                Ok((watched, made_from)) => {
                    // The workflow it was made from never changes, so it is
                    // sent with the answer and not with every bit of news.
                    let first = self.told_from.as_ref() != Some(&run);
                    self.told_from = Some(run);
                    self.parts
                        .tell(WorkflowEvent::Run {
                            run: Box::new(watched),
                            made_from: first.then_some(made_from),
                        })
                        .await;
                }
                Err(error) => {
                    // A run that is not there will not be there next time
                    // either. Any other stays the one that is watched.
                    if matches!(&error, DriverError::Workflow(WorkflowError::NotFound(_))) {
                        self.watched.gone();
                    } else {
                        tracing::warn!(%error, "the watched run could not be read");
                        again.runs.insert(run.clone());
                    }
                    if asked(Shown::Run) {
                        let command = WorkflowCommand::OpenRun { run };
                        self.parts.tell(not_done(&command, &error, false)).await;
                    }
                }
            }
        }

        if let Some(workflow) = self.listed.clone()
            && let Some(store) = self.store.clone()
            && (asked(Shown::Runs) || marked.everything || marked.workflows.contains(&workflow))
        {
            match listed(&self.parts, &reads, store.as_ref(), &workflow).await {
                Ok(runs) => {
                    self.parts
                        .tell(WorkflowEvent::Runs {
                            runs: Box::new(runs),
                        })
                        .await;
                }
                Err(error) => {
                    tracing::warn!(%error, "a workflow's runs could not be read");
                    again.workflows.insert(workflow.clone());
                    if asked(Shown::Runs) {
                        let command = WorkflowCommand::ListRuns { workflow };
                        self.parts.tell(not_done(&command, &error, false)).await;
                    }
                }
            }
        }

        let followed = self.followed.among(&marked);
        if !followed.is_empty() {
            let (news, unread) = self.followed.news(&reads, followed).await;
            again.lines = unread;
            if let Some(news) = news {
                self.parts.tell(news).await;
            }
        }

        let mut of = marked.workflows;
        of.extend(marked.rows_without_run);
        if marked.every_workflow || !of.is_empty() {
            let read = (!marked.every_workflow).then_some(&of);
            match self.tell_latest(&reads, read, &open).await {
                Ok(without_run) => again.rows_without_run = without_run,
                Err(error) => {
                    tracing::warn!(%error, "how each workflow's runs stand could not be read");
                    again.workflows.extend(of);
                    again.every_workflow |= marked.every_workflow;
                }
            }
        }

        again.runs.extend(self.who_is_asking(&reads, &open).await);
        self.in_chats.follow(&open, &self.asking);
        let questions = question_rows(&self.parts, &open, &self.asking, &self.in_chats).await;
        if asked(Shown::Questions) || self.told_questions.as_ref() != Some(&questions) {
            self.told_questions = Some(questions.clone());
            self.parts
                .tell(WorkflowEvent::Questions {
                    questions: questions.0,
                    more: questions.1,
                })
                .await;
        }

        match standing(&driver, &open).await {
            Ok(standing) => {
                if self.told_standing.as_ref() != Some(&standing) {
                    self.told_standing = Some(standing.clone());
                    self.parts.tell(WorkflowEvent::Standing(standing)).await;
                }
            }
            Err(error) => {
                tracing::warn!(%error, "how workflow runs stand could not be read");
                again.overall = true;
            }
        }
        self.read_again(again);
    }

    /// Tells how the runs of `workflows` stand, or of every workflow, as far
    /// as it differs from what the screens were told before. See [`latest`]
    /// for what is read. Gives back the workflows whose newest run could not
    /// be.
    async fn tell_latest(
        &mut self,
        reads: &Reads<'_>,
        workflows: Option<&BTreeSet<WorkflowId>>,
        open: &[OpenWait],
    ) -> Result<BTreeSet<WorkflowId>, String> {
        let Some(store) = self.store.clone() else {
            return Ok(BTreeSet::new());
        };
        let of: Vec<WorkflowId> = match workflows {
            Some(some) => some.iter().cloned().collect(),
            None => every_workflow(&self.parts.desk).await?,
        };
        let (latest, without_run) = latest(reads, store.as_ref(), &of, open)
            .await
            .map_err(|error| error.to_string())?;
        let (rows, all) = if workflows.is_none() {
            self.told_latest = latest;
            (self.told_latest.values().cloned().collect(), true)
        } else {
            let changed: Vec<LatestRun> = latest
                .into_values()
                .filter(|row| self.told_latest.get(&row.workflow) != Some(row))
                .collect();
            for row in &changed {
                self.told_latest.insert(row.workflow.clone(), row.clone());
            }
            (changed, false)
        };
        if all || !rows.is_empty() {
            self.parts.tell(WorkflowEvent::Latest { rows, all }).await;
        }
        Ok(without_run)
    }

    /// Marks what could not be read, to be read again after a pause.
    fn read_again(&mut self, again: Marked) {
        if !again.any() {
            return;
        }
        self.marked.runs.extend(again.runs);
        self.marked.workflows.extend(again.workflows);
        self.marked.rows_without_run.extend(again.rows_without_run);
        self.marked.lines.extend(again.lines);
        self.marked.everything |= again.everything;
        self.marked.every_workflow |= again.every_workflow;
        self.marked.overall |= again.overall;
        self.marked.unread = true;
    }
}

/// Whether this starts a run from this computer's window. The command says
/// who gave it, so a phone's never counts, whichever way it came in.
fn starts_at_the_window(command: &WorkflowCommand) -> bool {
    match command {
        WorkflowCommand::RunNow { by, .. } | WorkflowCommand::TryNow { by, .. } => {
            *by == PersonAt::ThisComputer
        }
        WorkflowCommand::StopRun { .. }
        | WorkflowCommand::StopWorkflow { .. }
        | WorkflowCommand::StopEverything { .. }
        | WorkflowCommand::ResumeEverything { .. }
        | WorkflowCommand::Answer { .. }
        | WorkflowCommand::FinishWaitNow { .. }
        | WorkflowCommand::OpenRun { .. }
        | WorkflowCommand::ListRuns { .. }
        | WorkflowCommand::MoreRuns { .. }
        | WorkflowCommand::ListQuestions => false,
    }
}

async fn next_notice(notices: &mut Option<Notices>) -> Option<Notice> {
    match notices {
        Some(notices) => notices.next().await,
        None => std::future::pending().await,
    }
}

async fn wait_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// The runs read back while the screens are told once.
///
/// A run that is going is on several parts of a screen at once: opened, on its
/// workflow's list, in a chat's line, on its workflow's card. Reading one back
/// means its whole journal, so each is read once and every part says the same
/// of it. Whatever changes meanwhile is told the next time.
struct Reads<'a> {
    driver: &'a WorkflowDriver,
    read: Mutex<BTreeMap<RunId, Arc<RunSnapshot>>>,
}

/// How many runs [`Reads`] holds on to at once. What a run holds can be large,
/// and only a few are ever on more than one part of a screen.
const READS_HELD: usize = 8;

impl<'a> Reads<'a> {
    const fn new(driver: &'a WorkflowDriver) -> Self {
        Self {
            driver,
            read: Mutex::new(BTreeMap::new()),
        }
    }

    async fn run(&self, run: &RunId) -> Result<Arc<RunSnapshot>, DriverError> {
        if let Some(read) = self.held().get(run) {
            return Ok(Arc::clone(read));
        }
        let read = Arc::new(self.driver.run(run).await?);
        let mut held = self.held();
        if held.len() < READS_HELD {
            held.insert(run.clone(), Arc::clone(&read));
        }
        Ok(read)
    }

    fn held(&self) -> MutexGuard<'_, BTreeMap<RunId, Arc<RunSnapshot>>> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One run as a screen shows it, and the workflow it was made from.
async fn watch(
    parts: &Parts,
    reads: &Reads<'_>,
    run: &RunId,
) -> Result<(RunWatch, MadeFrom), DriverError> {
    let snapshot = reads.run(run).await?;
    let mut title = snapshot
        .definition
        .as_ref()
        .map(|definition| definition.title.clone());
    // The copy a try was run on is kept for a while only. Its title is then
    // the workflow's own, as it is now.
    if title.is_none()
        && snapshot.trial
        && let Some(workflow) = snapshot.state.workflow()
    {
        title = parts
            .desk
            .standing(workflow)
            .await
            .ok()
            .map(|standing| standing.title);
    }
    let made_from = MadeFrom::of(snapshot.definition.clone(), snapshot.trial);
    let title = title.unwrap_or_default();
    let title = match snapshot.state.workflow() {
        Some(workflow) => parts.desk.called(workflow, &title),
        None => title,
    };
    Ok((watched_as(run, &snapshot, title), made_from))
}

fn watched_as(run: &RunId, snapshot: &RunSnapshot, title: String) -> RunWatch {
    let state = &snapshot.state;
    RunWatch {
        run: run.clone(),
        workflow: state.workflow().cloned(),
        title,
        definition: state.definition_hash(),
        status: snapshot.status_words(),
        in_progress: state.is_in_progress(),
        steps: snapshot
            .view
            .as_ref()
            .map(|view| view.steps.clone())
            .unwrap_or_default(),
        entries: state.position(),
        started_by: state.started_by().cloned(),
        started_at: state.started_at(),
        ended_at: state.ended_at(),
        waiting_its_turn: snapshot.waiting_its_turn,
        damage: snapshot.damage.clone(),
        set_aside: snapshot
            .set_aside
            .as_ref()
            .map(|aside| aside.reason.clone()),
        trial: snapshot.trial,
        trial_result: snapshot.trial_result.clone(),
        trial_notes: snapshot.trial_notes.clone(),
    }
}

/// The newest page of a workflow's runs, tries included, and its starts that
/// did not happen. The store answers from what it keeps beside each run, and
/// reads no run's history for it.
async fn listed(
    parts: &Parts,
    reads: &Reads<'_>,
    store: &dyn WorkflowStore,
    workflow: &WorkflowId,
) -> Result<ListedRuns, DriverError> {
    let page = store.list_runs(workflow, MAX_RUNS_SHOWN, None).await?;
    let all = store.count_runs(workflow).await?;
    let older = all.saturating_sub(u64::try_from(page.len()).unwrap_or(u64::MAX));
    let runs = rows(reads, page).await;
    Ok(ListedRuns {
        workflow: workflow.clone(),
        runs,
        older,
        not_run: did_not_start(parts, reads.driver, workflow).await?,
    })
}

/// A workflow's starts that did not happen, the newest first: the presses the
/// driver remembers until Sovra closes, and the set times that are written
/// down.
async fn did_not_start(
    parts: &Parts,
    driver: &WorkflowDriver,
    workflow: &WorkflowId,
) -> Result<Vec<NotRunRow>, DriverError> {
    let mut rows = parts
        .times
        .not_started(workflow, &parts.clock.zone(), parts.clock.now())
        .await;
    let presses = driver.report().await?.not_run.into_iter().rev();
    rows.extend(
        presses
            .filter(|not_run| not_run.workflow == *workflow)
            .map(|not_run| NotRunRow {
                at: not_run.at,
                why: not_run.why.words_then().to_owned(),
            }),
    );
    rows.sort_by_key(|row| Reverse(row.at));
    rows.truncate(MAX_NOT_RUN_SHOWN);
    Ok(rows)
}

/// One page of a workflow's runs for whoever reads without a screen.
async fn runs_page(
    parts: &Parts,
    driver: &WorkflowDriver,
    store: &dyn WorkflowStore,
    workflow: WorkflowId,
    after: Option<RunCursor>,
    limit: usize,
) -> Result<RunsPage, DriverError> {
    // One more than was asked for says whether anything older is left.
    let mut page = store
        .list_runs(&workflow, limit + 1, after.as_ref())
        .await?;
    let more = page.len() > limit;
    page.truncate(limit);
    let next = page.last().filter(|_| more).map(RunListing::cursor);
    let older = match &next {
        Some(last) => store.count_runs_after(&workflow, last).await?,
        None => 0,
    };
    let not_run = if after.is_none() {
        did_not_start(parts, driver, &workflow).await?
    } else {
        Vec::new()
    };
    Ok(RunsPage {
        runs: rows(&Reads::new(driver), page).await,
        workflow,
        next,
        older,
        not_run,
    })
}

/// The page of a workflow's runs after `after`, told to whoever asked.
async fn more_runs(
    parts: &Parts,
    driver: &WorkflowDriver,
    store: &dyn WorkflowStore,
    workflow: WorkflowId,
    after: RunCursor,
) {
    // One more than a page is asked for, so that the page can say whether
    // anything older is left.
    let told = match store
        .list_runs(&workflow, MAX_RUNS_SHOWN + 1, Some(&after))
        .await
    {
        Ok(mut page) => {
            let last = page.len() <= MAX_RUNS_SHOWN;
            page.truncate(MAX_RUNS_SHOWN);
            WorkflowEvent::MoreRuns {
                runs: rows(&Reads::new(driver), page).await,
                workflow,
                after,
                last,
            }
        }
        Err(error) => {
            let command = WorkflowCommand::MoreRuns { workflow, after };
            not_done(&command, &DriverError::Workflow(error), false)
        }
    };
    parts.tell(told).await;
}

/// A run as a row, from what is kept beside it.
///
/// Where it stands and whether it needs a person come from the same look, as
/// they do in [`say_as_the_run`]. The open questions are read at another
/// moment, and a run that asked in between would be waiting for an answer and
/// need nobody.
fn row(listing: RunListing) -> RunRow {
    RunRow {
        needs_you: listing.summary.needs_person(),
        status: listing.summary.words(),
        started_by: listing.started_by,
        started_at: Some(listing.started_at),
        ended_at: listing.ended_at,
        in_progress: listing.in_progress,
        trial: listing.trial,
        waiting_its_turn: false,
        run: listing.run,
    }
}

/// Has `row` say what the run says of itself. It may have ended between the
/// list and this read.
fn say_as_the_run(row: &mut RunRow, run: &RunSnapshot) {
    row.status = run.status_words();
    row.waiting_its_turn = run.waiting_its_turn;
    row.in_progress = run.state.is_in_progress();
    row.needs_you = !run.state.open_waits().is_empty();
    row.ended_at = run.state.ended_at();
}

/// Runs as rows. Only a run in progress is read: whether it waits its turn
/// is known to the driver alone, and the driver's own sentence says more
/// than the list keeps.
async fn rows(reads: &Reads<'_>, page: Vec<RunListing>) -> Vec<RunRow> {
    let mut rows = Vec::with_capacity(page.len());
    for listing in page {
        let mut row = row(listing);
        if row.in_progress
            && let Ok(snapshot) = reads.run(&row.run).await
        {
            say_as_the_run(&mut row, &snapshot);
        }
        rows.push(row);
    }
    rows
}

/// The name of every workflow there is.
async fn every_workflow(desk: &DeskReader) -> Result<Vec<WorkflowId>, String> {
    match desk.list().await {
        HelperAnswer::Listed { workflows } => {
            Ok(workflows.into_iter().map(|workflow| workflow.id).collect())
        }
        HelperAnswer::Failed { message, .. } => Err(message),
        HelperAnswer::Refused(refusal) => Err(refusal.words()),
        // A list is answered by none of these.
        HelperAnswer::Opened { .. }
        | HelperAnswer::Created { .. }
        | HelperAnswer::Changed { .. }
        | HelperAnswer::WaitingForPerson { .. } => Err(NOT_READ.to_owned()),
    }
}

/// How the runs of each of `workflows` stand, for those that ever ran, and
/// the workflows whose newest run could not be read.
///
/// It is made of what is kept beside each run and what the driver knows. The
/// newest run of a workflow is read only while it is in progress and has more
/// to say of itself than that. When it cannot be read, or not soon, the row
/// goes out without it: a list never waits for one run.
async fn latest(
    reads: &Reads<'_>,
    store: &dyn WorkflowStore,
    workflows: &[WorkflowId],
    open: &[OpenWait],
) -> Result<(BTreeMap<WorkflowId, LatestRun>, BTreeSet<WorkflowId>), DriverError> {
    let newest = store.latest_runs(workflows).await?;
    let mut going: BTreeMap<WorkflowId, usize> = BTreeMap::new();
    for (_, workflow) in reads.driver.runs_in_progress().await? {
        *going.entry(workflow).or_default() += 1;
    }
    let report = reads.driver.report().await?;
    let queued: BTreeSet<RunId> = report.queued.into_iter().collect();
    let set_aside: BTreeMap<RunId, String> = report
        .set_aside
        .into_iter()
        .map(|aside| (aside.run, aside.reason))
        .collect();

    let mut rows = BTreeMap::new();
    let mut to_read = Vec::new();
    for (workflow, listing) in newest {
        let says_more = listing.summary.run_says_more();
        let mut last = row(listing);
        if last.in_progress {
            // The driver says it before the run does, and has told why.
            if let Some(reason) = set_aside.get(&last.run) {
                last.status.clone_from(reason);
            } else if queued.contains(&last.run) {
                WAITING_ITS_TURN.clone_into(&mut last.status);
                last.waiting_its_turn = true;
                to_read.push((workflow.clone(), last.run.clone()));
            } else if says_more {
                to_read.push((workflow.clone(), last.run.clone()));
            }
        }
        let row = LatestRun {
            going: going.get(&workflow).copied().unwrap_or(0),
            // The newest run is asked itself, once it has been read.
            needs_you: open
                .iter()
                .any(|open| open.workflow == workflow && open.run != last.run),
            last,
            workflow: workflow.clone(),
        };
        rows.insert(workflow, row);
    }

    let mut without_run: BTreeSet<WorkflowId> = to_read
        .iter()
        .map(|(workflow, _)| workflow.clone())
        .collect();
    let mut coming = stream::iter(to_read)
        .map(|(workflow, run)| async move { (workflow, reads.run(&run).await) })
        .buffer_unordered(READ_AT_ONCE);
    let until = tokio::time::Instant::now() + ROWS_WAIT;
    while let Ok(Some((workflow, read))) = tokio::time::timeout_at(until, coming.next()).await {
        match read {
            Ok(run) => {
                if let Some(row) = rows.get_mut(&workflow) {
                    say_as_the_run(&mut row.last, &run);
                }
                without_run.remove(&workflow);
            }
            Err(error) => {
                tracing::debug!(%workflow, %error, "the newest run could not be read for its row");
            }
        }
    }
    drop(coming);
    for row in rows.values_mut() {
        row.needs_you |= row.last.needs_you;
    }
    Ok((rows, without_run))
}

/// The open questions as rows, at most [`MAX_QUESTIONS_SHOWN`], and how many
/// more there are. A row carries what the list calls its workflow now.
async fn question_rows(
    parts: &Parts,
    open: &[OpenWait],
    asking: &BTreeMap<RunId, AskingRun>,
    in_chats: &InChats,
) -> (Vec<QuestionRow>, usize) {
    let mut titles: BTreeMap<WorkflowId, String> = BTreeMap::new();
    let mut rows = Vec::new();
    let actions = parts.catalogue.now();
    for open in open.iter().take(MAX_QUESTIONS_SHOWN) {
        if !titles.contains_key(&open.workflow) {
            let title = parts
                .desk
                .standing(&open.workflow)
                .await
                .map(|standing| standing.title)
                .unwrap_or_default();
            titles.insert(open.workflow.clone(), title);
        }
        let title = titles.get(&open.workflow).cloned().unwrap_or_default();
        let run = asking.get(&open.run);
        let trial = run.is_some_and(|run| run.trial);
        let next = run.map_or_else(Vec::new, |run| run.next_after(&open.wait.wait));
        let mut row = QuestionRow::of(open, title, trial, &actions).then_asks(next);
        if let Some(definition) = run.and_then(|run| run.definition.as_deref()) {
            row = row.asked_by(definition, &actions);
        }
        rows.push(row.asked_in(in_chats.chat_of(&open.run, &open.wait.wait)));
    }
    // The same order every time, so a list that did not change reads as the
    // same list.
    rows.sort_by(|a, b| a.run.cmp(&b.run).then(a.wait.cmp(&b.wait)));
    (rows, open.len().saturating_sub(MAX_QUESTIONS_SHOWN))
}

async fn standing(driver: &WorkflowDriver, open: &[OpenWait]) -> Result<RunsStanding, DriverError> {
    let in_progress = driver.runs_in_progress().await?.len();
    let needs_you: BTreeSet<&RunId> = open.iter().map(|open| &open.run).collect();
    Ok(RunsStanding {
        in_progress,
        needs_you: needs_you.len(),
        questions: open.len(),
        everything_stopped: driver.report().await?.everything_stopped,
    })
}

// ---------------------------------------------------------------------------
// Carrying out a command
// ---------------------------------------------------------------------------

/// Carries out one command that changes something, and tells how it went.
async fn carry_out(
    parts: &Parts,
    driver: &WorkflowDriver,
    store: &dyn WorkflowStore,
    command: WorkflowCommand,
    mut place: Place,
    reply: Option<oneshot::Sender<WorkflowEvent>>,
) -> After {
    let mut after = After::default();
    let told = match &command {
        WorkflowCommand::RunNow {
            workflow,
            seen,
            agreed,
            chat,
            press,
            by,
            scheduled_too,
        } => {
            let pressed = PressedRun {
                workflow: workflow.clone(),
                seen: *seen,
                agreed: *agreed,
                scheduled_too: *scheduled_too,
                chat: chat.clone(),
                by: by.clone(),
            };
            let told = run_now(parts, driver, &command, &mut place, pressed, press).await;
            if let WorkflowEvent::StartAnswered { answer, .. } = &told {
                after.watch = answer.run().cloned();
            }
            told
        }
        WorkflowCommand::TryNow {
            workflow,
            seen,
            press,
            by,
        } => {
            let told = try_now(
                parts,
                driver,
                store,
                &command,
                &mut place,
                workflow,
                *seen,
                press,
                at(by),
            )
            .await;
            if let WorkflowEvent::TryAnswered { answer, .. } = &told {
                after.watch = Some(answer.run().clone());
                // A press that had already started its try adds none: that
                // one is on the list, or the desk has heard how it went.
                if let TryAnswer::Started { run } = answer {
                    after.trying.push((run.clone(), workflow.clone()));
                }
            }
            told
        }
        WorkflowCommand::FinishWaitNow { run, wait } => {
            match driver.finish_wait_now(run, wait.clone()).await {
                Ok(()) => WorkflowEvent::FinishedNow {
                    run: run.clone(),
                    wait: wait.clone(),
                },
                // The core's two reasons that are about what was asked for,
                // said to a person.
                Err(DriverError::Workflow(WorkflowError::OnlyInATrial)) => {
                    WorkflowEvent::Refused(command.refused(WhyNot::Changed, ONLY_A_TRY))
                }
                Err(DriverError::Workflow(WorkflowError::UnknownTimer)) => {
                    WorkflowEvent::Refused(command.refused(WhyNot::Changed, WAITS_FOR_YOU))
                }
                Err(error) => not_done(&command, &error, false),
            }
        }
        WorkflowCommand::StopRun { run, by } => match driver.stop_run(run, Who::Me, at(by)).await {
            Ok(()) => WorkflowEvent::Stopped {
                what: StopWhat::Run(run.clone()),
                stopped: vec![run.clone()],
                not_stopped: Vec::new(),
                not_remembered: None,
            },
            Err(error) => not_done(&command, &error, false),
        },
        WorkflowCommand::StopWorkflow { workflow, by } => {
            match driver.stop_workflow(workflow, Who::Me, at(by)).await {
                Ok(runs) => stopped(StopWhat::Workflow(workflow.clone()), runs, None),
                Err(error) => not_done(&command, &error, false),
            }
        }
        WorkflowCommand::StopEverything { by } => {
            match driver.stop_everything(Who::Me, at(by)).await {
                Ok(done) => {
                    let not_remembered = done.remembered.err().map(|error| {
                        tracing::warn!(%error, "stopping everything could not be written down");
                        NOT_WRITTEN_DOWN.to_owned()
                    });
                    stopped(StopWhat::Everything, done.runs, not_remembered)
                }
                Err(error) => not_done(&command, &error, false),
            }
        }
        WorkflowCommand::ResumeEverything {
            stop,
            by,
            unreadable_too,
        } => {
            let resumed = if *unreadable_too {
                driver
                    .resume_without_the_record(stop, Who::Me, at(by))
                    .await
            } else {
                driver.resume_everything(stop, Who::Me, at(by)).await
            };
            match resumed {
                Ok(()) => WorkflowEvent::Resumed,
                Err(error) => not_done(&command, &error, false),
            }
        }
        WorkflowCommand::Answer {
            run,
            wait,
            answer,
            content,
            by,
        } => match driver
            .answer(run, wait.clone(), Who::Me, at(by), answer.clone(), *content)
            .await
        {
            Ok(()) => WorkflowEvent::Answered {
                run: run.clone(),
                wait: wait.clone(),
            },
            Err(error) => not_done(&command, &error, false),
        },
        // These are read in the loop, with everything else that is shown, or
        // on a task of their own.
        WorkflowCommand::OpenRun { .. }
        | WorkflowCommand::ListRuns { .. }
        | WorkflowCommand::MoreRuns { .. }
        | WorkflowCommand::ListQuestions => return after,
    };
    // What this stops is stopped: whatever waited for that goes on, however
    // long the screens take to hear of it.
    drop(place);
    parts.answer(reply, told).await;
    after
}

/// Where the person was, as a run's history keeps it.
fn at(by: &PersonAt) -> ActedFrom {
    match by {
        PersonAt::ThisComputer => ActedFrom::ThisComputer,
        PersonAt::Phone { device } => ActedFrom::phone(device),
    }
}

/// One press of **Run**. The desk puts what the person saw to use, or says why
/// not yet, and the driver's limits decide the rest.
async fn run_now(
    parts: &Parts,
    driver: &WorkflowDriver,
    command: &WorkflowCommand,
    place: &mut Place,
    pressed: PressedRun,
    press: &str,
) -> WorkflowEvent {
    if !press_is_sound(press) {
        return WorkflowEvent::Refused(command.refused(WhyNot::NotNow, BAD_PRESS));
    }
    let (workflow, from, chat) = (
        pressed.workflow.clone(),
        at(&pressed.by),
        pressed.chat.clone(),
    );
    let definition = pressed.seen;
    let standing = match parts.run_door.pressed(pressed).await {
        Ok(standing) => standing,
        // Nothing is listed as a start that did not happen: the person is
        // asked something, or told what to do first.
        Err(not_yet) => return WorkflowEvent::Refused(command.not_yet(not_yet)),
    };
    // Before the run can say anything there.
    if let Some(chat) = &chat {
        parts.talk.pressed_in(chat.clone());
    }
    let request = StartRequest {
        workflow: workflow.clone(),
        definition,
        trigger: StartTrigger::ByHand {
            press: press.to_owned(),
            by: Who::Me,
            from,
            chat,
        },
        input: BTreeMap::new(),
    };
    place.after_the_stops_before_it().await;
    if let Some(stop) = place.stopped(None) {
        let why = match &stop.what {
            StopWhat::Everything => NotRunWhy::EverythingStopped,
            StopWhat::TurnedOff(_) => NotRunWhy::TurnedOff,
            StopWhat::Workflow(_) | StopWhat::Run(_) => NotRunWhy::StoppedFirst,
        };
        list_as_not_started(driver, request, why).await;
        return stopped_meanwhile(driver, command, None, stop).await;
    }
    let answer = match driver.start_run(request).await {
        Ok(StartOutcome::Started { run }) => StartAnswer::Started { run },
        Ok(StartOutcome::Queued { run }) => StartAnswer::Queued { run },
        Ok(StartOutcome::AlreadyStarted { run }) => StartAnswer::AlreadyStarted { run },
        Ok(StartOutcome::Skipped) => StartAnswer::Skipped,
        Ok(StartOutcome::NotRun { why }) => StartAnswer::NotRun {
            kind: match why {
                NotRunWhy::EverythingStopped => WhyNot::Stopped,
                NotRunWhy::Limit(_) | NotRunWhy::StillGoing => WhyNot::Limit,
                NotRunWhy::TurnedOff => WhyNot::Off,
                NotRunWhy::StoppedFirst => WhyNot::Changed,
            },
            why: why.words().to_owned(),
        },
        Err(error) => return not_done(command, &error, true),
    };
    let stop = match &answer {
        StartAnswer::Started { run } | StartAnswer::Queued { run } => {
            let since = Since::Pressed(standing.turned_off.as_ref());
            stopped_on_the_way(parts, place, &workflow, run, since).await
        }
        // It began before: only a press can have stopped it since.
        StartAnswer::AlreadyStarted { run } => place.stopped(Some(run)),
        StartAnswer::Skipped => place.stopped(None),
        // What the driver itself turned away has its own reason, and that says
        // of no run that it goes on.
        StartAnswer::NotRun { .. } => None,
    };
    if let Some(stop) = stop {
        return stopped_meanwhile(driver, command, answer.run(), stop).await;
    }
    WorkflowEvent::StartAnswered {
        workflow,
        press: press.to_owned(),
        answer,
    }
}

/// Puts a press that never reached the driver's own rules on the list of
/// starts that did not happen, so that every one of them can be read there.
async fn list_as_not_started(driver: &WorkflowDriver, request: StartRequest, why: NotRunWhy) {
    let workflow = request.workflow.clone();
    if let Err(error) = driver.did_not_start(request, why).await {
        tracing::warn!(%workflow, %error, "a start that did not happen could not be listed");
    }
}

/// What was known of its workflow when a run was started.
enum Since<'a> {
    /// By hand, and it had last been turned off then, if ever.
    Pressed(Option<&'a TurnedOff>),
    /// At its time, which it only is while its workflow is on.
    ItWasOn,
}

/// What stopped `run`, which has just started, while its start was on its way:
/// a press, or its workflow being turned off. A stop stops the runs there were
/// then, and this one came after.
async fn stopped_on_the_way(
    parts: &Parts,
    place: &Place,
    workflow: &WorkflowId,
    run: &RunId,
    since: Since<'_>,
) -> Option<Stop> {
    if let Ok(standing) = on_and_in_use(parts, workflow).await
        && !standing.on
        && match since {
            Since::Pressed(before) => {
                standing.turned_off.is_some() && standing.turned_off.as_ref() != before
            }
            Since::ItWasOn => true,
        }
    {
        return Some(Stop {
            what: StopWhat::TurnedOff(workflow.clone()),
            by: turned_off_at(standing.turned_off.as_ref()),
        });
    }
    // Looked at last, with nothing to wait for from here to the answer.
    place.stopped(Some(run))
}

/// What whoever pressed a start hears when it was stopped after that and
/// before it was answered: that it is stopped, and nothing else. A run that
/// has come of it is stopped here, because the stop may have been with the
/// driver before it.
async fn stopped_meanwhile(
    driver: &WorkflowDriver,
    command: &WorkflowCommand,
    run: Option<&RunId>,
    stop: Stop,
) -> WorkflowEvent {
    let how = match run {
        Some(run) => driver.stop_run(run, Who::Me, at(&stop.by)).await,
        None => Ok(()),
    };
    let (kind, stopped, not_written_down) = match stop.what {
        StopWhat::TurnedOff(_) => (
            WhyNot::Off,
            TURNED_OFF_MEANWHILE,
            TURNED_OFF_NOT_WRITTEN_DOWN,
        ),
        StopWhat::Everything => (WhyNot::Stopped, STOPPED, STOPPED_NOT_WRITTEN_DOWN),
        StopWhat::Workflow(_) | StopWhat::Run(_) => {
            (WhyNot::Changed, STOPPED, STOPPED_NOT_WRITTEN_DOWN)
        }
    };
    // Every other answer to a stop says that the run is over, or is not this
    // Sovra's to carry on.
    let why = if how == Err(DriverError::StopNotSaved) {
        not_written_down
    } else {
        stopped
    };
    WorkflowEvent::Refused(RunRefusal {
        run: run.cloned(),
        ..command.refused(kind, why)
    })
}

/// One set time that has come: as a press of **Run**, the desk says whether
/// the workflow is on and as which version, and the driver's limits decide the
/// rest. The time names the event, so it starts one run at most, however often
/// it is asked for.
async fn start_at_its_time(
    parts: &Parts,
    driver: &WorkflowDriver,
    store: &dyn WorkflowStore,
    place: &mut Place,
    due: &DueStart,
) -> DueWent {
    let DueStart {
        workflow,
        since,
        due_at,
        held,
    } = due;
    // Only a store that is busy is asked for as long as it takes.
    let not_now = |kind: WhyNot, why: WhyNotStarted| DueWent::NotNow {
        in_the_end: (kind != WhyNot::NotNow).then_some(why),
    };
    let Ok(standing) = on_and_in_use(parts, workflow).await else {
        let kind = why_no_standing(parts, workflow).await;
        return if kind == WhyNot::Gone {
            DueWent::TurnedAgain
        } else {
            not_now(kind, WhyNotStarted::NoVersion)
        };
    };
    if !standing.on {
        return DueWent::Went(TurnWent::NotStarted(WhyNotStarted::TurnedOff));
    }
    let definition = match (standing.set_time(), &standing.in_use) {
        (Some(on), Some(version)) if on.since == *since => version.in_use.hash,
        // It was turned on again since, perhaps to start by hand.
        _ => return DueWent::TurnedAgain,
    };
    let request = StartRequest {
        workflow: workflow.clone(),
        definition,
        trigger: StartTrigger::AtATime {
            due_at: *due_at,
            held: *held,
        },
        input: BTreeMap::new(),
    };
    place.after_the_stops_before_it().await;
    let why = match driver.start_run(request).await {
        Ok(StartOutcome::Started { run } | StartOutcome::Queued { run }) => {
            // Its history says that it was stopped, and from where. It may be
            // over by now: only a stop that is not written down is a fault.
            if let Some(stop) =
                stopped_on_the_way(parts, place, workflow, &run, Since::ItWasOn).await
                && driver.stop_run(&run, Who::Me, at(&stop.by)).await
                    == Err(DriverError::StopNotSaved)
            {
                tracing::warn!(%run, "a stop of a run at its set time is not written down yet");
            }
            return DueWent::Went(TurnWent::Started);
        }
        Ok(StartOutcome::AlreadyStarted { .. }) => return DueWent::Went(TurnWent::Started),
        Ok(StartOutcome::Skipped) => WhyNotStarted::StillGoing,
        Ok(StartOutcome::NotRun { why }) => match why {
            NotRunWhy::EverythingStopped => WhyNotStarted::EverythingStopped,
            NotRunWhy::Limit(why) => why.into(),
            NotRunWhy::StillGoing => WhyNotStarted::StillGoing,
            NotRunWhy::TurnedOff => WhyNotStarted::TurnedOff,
            // Said of a press only.
            NotRunWhy::StoppedFirst => WhyNotStarted::CouldNot,
        },
        Err(error) => {
            tracing::warn!(%workflow, %error, "a workflow could not be started at its time");
            let why = if error == DriverError::UnknownWorkflow {
                WhyNotStarted::NoVersion
            } else {
                WhyNotStarted::CouldNot
            };
            return not_now(kind_of(&error), why);
        }
    };
    // The driver counts what stands in the way before the store is asked for
    // the time. Sovra may have closed after this time had its run, and the
    // run itself be what is counted now.
    match has_its_run(store, workflow, *due_at).await {
        Ok(true) => DueWent::Went(TurnWent::Started),
        Ok(false) => DueWent::Went(TurnWent::NotStarted(why)),
        Err(_) => not_now(WhyNot::NotNow, why),
    }
}

/// Whether a set time has its run already, among the newest of the workflow.
async fn has_its_run(
    store: &dyn WorkflowStore,
    workflow: &WorkflowId,
    due_at: Timestamp,
) -> Result<bool, WorkflowError> {
    let event = TriggerEventId::at_a_time(due_at);
    let newest = store.list_runs(workflow, MAX_RUNS_SHOWN, None).await?;
    Ok(newest.iter().any(|run| run.trigger == event))
}

/// One press of **Try it**: the desk hands over the workflow as it is now,
/// and the driver starts a trial run of exactly that. It needs no workflow
/// to be on, and it changes nothing.
#[expect(
    clippy::too_many_arguments,
    reason = "every part of one press of Try it"
)]
async fn try_now(
    parts: &Parts,
    driver: &WorkflowDriver,
    store: &dyn WorkflowStore,
    command: &WorkflowCommand,
    place: &mut Place,
    workflow: &WorkflowId,
    seen: sovra_core::workflows::DefinitionHash,
    press: &str,
    from: ActedFrom,
) -> WorkflowEvent {
    if !press_is_sound(press) {
        return WorkflowEvent::Refused(command.refused(WhyNot::NotNow, BAD_TRY_PRESS));
    }
    // Read quietly: trying a workflow opens nothing on a screen.
    let view = match parts.desk.read(workflow).await {
        HelperAnswer::Opened { view } => *view,
        HelperAnswer::Refused(refusal) => {
            return WorkflowEvent::Refused(command.refused(WhyNot::NotNow, refusal.words()));
        }
        HelperAnswer::Failed { kind, message } => {
            return WorkflowEvent::Refused(command.refused(kind.into(), message));
        }
        HelperAnswer::Listed { .. }
        | HelperAnswer::Created { .. }
        | HelperAnswer::Changed { .. }
        | HelperAnswer::WaitingForPerson { .. } => {
            return WorkflowEvent::Refused(command.refused(WhyNot::NotNow, NOT_OPENED));
        }
    };
    if let Err(not_yet) = may_try_now(view.hash, seen, &view.report, &view.ask_before_try) {
        return WorkflowEvent::Refused(command.refused_until(not_yet));
    }
    let _one = parts.one_try_at_a_time.lock().await;
    match tries_so_far(parts, driver, store, workflow, press).await {
        Ok(Some(so_far)) => {
            if let Err(no) = room_for_a_try(so_far) {
                return WorkflowEvent::Refused(command.refused(no.kind, no.reason));
            }
        }
        // This press has its try already, and is told which one it is.
        Ok(None) => {}
        Err(error) => return not_done(command, &error, false),
    }
    let request = TrialRequest {
        definition: Arc::new(view.definition),
        press: press.to_owned(),
        by: Who::Me,
        from,
        input: BTreeMap::new(),
    };
    place.after_the_stops_before_it().await;
    if let Some(stop) = place.stopped(None) {
        return stopped_meanwhile(driver, command, None, stop).await;
    }
    let answer = match driver.start_trial(request).await {
        Ok(TrialStarted::Started { run }) => TryAnswer::Started { run },
        Ok(TrialStarted::AlreadyStarted { run }) => TryAnswer::AlreadyStarted { run },
        Err(error) => return not_done(command, &error, false),
    };
    if let Some(stop) = place.stopped(Some(answer.run())) {
        return stopped_meanwhile(driver, command, Some(answer.run()), stop).await;
    }
    WorkflowEvent::TryAnswered {
        workflow: workflow.clone(),
        press: press.to_owned(),
        answer,
    }
}

/// How many tries of a workflow are going, and how many were started today.
/// `None` when `press` has started one of them: the same press again adds
/// none, so there is nothing to have room for.
async fn tries_so_far(
    parts: &Parts,
    driver: &WorkflowDriver,
    store: &dyn WorkflowStore,
    workflow: &WorkflowId,
    press: &str,
) -> Result<Option<TriesSoFar>, DriverError> {
    let this_press = TriggerEventId::trying(press);
    let mut so_far = TriesSoFar::default();
    // One that is going may have started days ago, so these are not looked
    // for among today's.
    for (run, of) in driver.runs_in_progress().await? {
        if of != *workflow {
            continue;
        }
        let snapshot = driver.run(&run).await?;
        // One that is set aside does nothing more and holds no room.
        if !snapshot.trial || snapshot.set_aside.is_some() {
            continue;
        }
        if snapshot.state.trigger() == Some(&this_press) {
            return Ok(None);
        }
        so_far.going += 1;
    }
    let today = parts.clock.day_start(parts.clock.now());
    let mut after: Option<RunCursor> = None;
    loop {
        let page = store
            .list_runs(workflow, MAX_RUNS_LISTED, after.as_ref())
            .await?;
        let tries = page
            .iter()
            .filter(|listing| listing.trial && listing.started_at >= today);
        for listing in tries {
            if listing.trigger == this_press {
                return Ok(None);
            }
            so_far.today += 1;
        }
        // The newest come first, so the first page that reaches back before
        // today is the last one with any of today's on it.
        match page.last() {
            Some(last) if page.len() == MAX_RUNS_LISTED && last.started_at >= today => {
                after = Some(last.cursor());
            }
            Some(_) | None => return Ok(Some(so_far)),
        }
    }
}

/// Looks at one try, and when it has ended tells the desk whether it worked:
/// turning a workflow on waits for that.
///
/// The desk is told of a try that ended by itself, worked or not. It is told
/// nothing of one Sovra ended after a restart because its copy of the
/// workflow was gone, or of one whose history cannot be trusted: neither
/// says anything about the workflow, and neither can count as one that
/// worked.
async fn hear_how_it_went(
    parts: &Parts,
    driver: &WorkflowDriver,
    settings: &DriverSettings,
    run: &RunId,
    workflow: &WorkflowId,
) -> TryStands {
    let snapshot = match driver.run(run).await {
        Ok(snapshot) => snapshot,
        Err(DriverError::Workflow(WorkflowError::NotFound(_))) => return TryStands::DealtWith,
        Err(error) => {
            tracing::warn!(%workflow, %run, %error, "a try could not be read; it is looked at again");
            return TryStands::Unread;
        }
    };
    if !snapshot.trial || snapshot.damage.is_some() {
        return TryStands::DealtWith;
    }
    let Some(outcome) = snapshot.state.outcome() else {
        return TryStands::Going;
    };
    if *outcome.without_trial() == Outcome::WorkflowGone {
        return TryStands::DealtWith;
    }
    let result = match snapshot.trial_result {
        Some(result) => Some(result),
        // The driver keeps the copies of only the last few tries. The desk
        // has this one too when it is still the workflow as it is now, and
        // when it is not the try says nothing about that workflow.
        None => match parts.desk.read(workflow).await {
            HelperAnswer::Opened { view } => trial_result(&snapshot.state, &view.definition),
            HelperAnswer::Listed { .. }
            | HelperAnswer::Created { .. }
            | HelperAnswer::Changed { .. }
            | HelperAnswer::WaitingForPerson { .. }
            | HelperAnswer::Refused(_)
            | HelperAnswer::Failed { .. } => None,
        },
    };
    let Some(result) = result else {
        return TryStands::DealtWith;
    };
    let at = snapshot.state.ended_at().unwrap_or_else(crate::now);
    let tried = Tried::of(&result, at);
    tracing::info!(%workflow, %run, worked = tried.worked, "a try of a workflow ended");
    tell_the_desk(parts, settings, run, workflow, tried).await;
    TryStands::DealtWith
}

/// Tells the desk how a try went. A desk that cannot save it is told again a
/// few times. When it still cannot, the person hears where the try can be seen.
async fn tell_the_desk(
    parts: &Parts,
    settings: &DriverSettings,
    run: &RunId,
    workflow: &WorkflowId,
    tried: Tried,
) {
    for left in (0..=settings.save_tries).rev() {
        let Err(why) = parts.desk.tried(workflow, tried.clone()).await else {
            return;
        };
        tracing::warn!(%workflow, %run, %why, left, "how a try went could not be noted");
        if left > 0 {
            tokio::time::sleep(settings.save_pause).await;
        }
    }
    parts
        .tell(WorkflowEvent::Failed {
            message: TRY_NOT_NOTED.to_owned(),
        })
        .await;
}

async fn on_and_in_use(parts: &Parts, workflow: &WorkflowId) -> Result<WorkflowStanding, String> {
    parts.desk.standing(workflow).await
}

/// Whether a workflow whose standing the desk did not give is gone, or the
/// desk could not read it just now.
async fn why_no_standing(parts: &Parts, workflow: &WorkflowId) -> WhyNot {
    match parts.desk.read(workflow).await {
        HelperAnswer::Failed { kind, .. } => kind.into(),
        HelperAnswer::Opened { .. }
        | HelperAnswer::Listed { .. }
        | HelperAnswer::Created { .. }
        | HelperAnswer::Changed { .. }
        | HelperAnswer::WaitingForPerson { .. }
        | HelperAnswer::Refused(_) => WhyNot::NotNow,
    }
}

fn stopped(what: StopWhat, runs: Stopped, not_remembered: Option<String>) -> WorkflowEvent {
    let mut stopped = Vec::new();
    let mut not_stopped = Vec::new();
    for (run, how) in runs {
        match how {
            Ok(()) => stopped.push(run),
            Err(error) => not_stopped.push((run, words_of(&error, false).0)),
        }
    }
    WorkflowEvent::Stopped {
        what,
        stopped,
        not_stopped,
        not_remembered,
    }
}

/// Whether a run that could not be stopped has nothing left to stop: it is
/// over, or the driver does nothing more with it.
fn nothing_to_stop(error: &DriverError) -> bool {
    match error {
        DriverError::SetAside { .. }
        | DriverError::Workflow(WorkflowError::RunFinished | WorkflowError::NotFound(_)) => true,
        DriverError::Workflow(_)
        | DriverError::UnknownWorkflow
        | DriverError::EverythingStopped
        | DriverError::AnotherStop
        | DriverError::StopNotReadable
        | DriverError::LiftedOnlyHere
        | DriverError::StopNotSaved
        | DriverError::Busy
        | DriverError::Closed => false,
    }
}

/// The desk turned a workflow off: its runs in progress stop. The screens are
/// told only when there was something to stop.
///
/// A start by hand that is pressed after this waits until the driver has taken
/// the stop up ([`on_their_way`]), so none of those is stopped by it.
///
/// The driver holds each stop from the moment it is asked for, so a run it
/// was given starts nothing more, whether or not the store took the stop, and
/// the driver goes on writing it down. What is left to do here is when the
/// driver cannot say which runs there are: then nothing was asked of it, and
/// it is asked again for as long as the workflow is off, and only about runs
/// that began before it was turned off. Should Sovra close
/// before a stop is written down, the run is stopped before the next driver
/// takes it up ([`stop_what_is_off`]).
async fn stop_turned_off(
    parts: &Parts,
    driver: &WorkflowDriver,
    settings: &DriverSettings,
    workflow: WorkflowId,
    turned_off: TurnedOff,
) {
    let from = at(&turned_off.by);
    let mut told = false;
    loop {
        let stop = if told {
            driver
                .stop_runs_begun_by(&workflow, turned_off.at, Who::Me, from.clone())
                .await
        } else {
            driver.stop_workflow(&workflow, Who::Me, from.clone()).await
        };
        match stop {
            Ok(mut runs) => {
                runs.retain(|(_, how)| !how.as_ref().is_err_and(nothing_to_stop));
                if !runs.is_empty() {
                    tracing::info!(%workflow, runs = runs.len(), "a workflow was turned off; its runs stop");
                    parts
                        .tell(stopped(StopWhat::TurnedOff(workflow), runs, None))
                        .await;
                }
                return;
            }
            Err(DriverError::Closed) => return,
            Err(error) => {
                tracing::warn!(%workflow, %error, "the runs of a workflow that was turned off could not be found; trying again");
                if !std::mem::replace(&mut told, true) {
                    parts
                        .tell(WorkflowEvent::Failed {
                            message: RUNS_STILL_STOPPING.to_owned(),
                        })
                        .await;
                }
                tokio::time::sleep(settings.retry_nap).await;
                // Turned on again meanwhile: its runs are wanted.
                if on_and_in_use(parts, &workflow)
                    .await
                    .is_ok_and(|standing| standing.on)
                {
                    return;
                }
            }
        }
    }
}

/// Once the driver is up: tells which runs were stopped before it was,
/// because their workflow is off (`stopped`), and gives back the tries among
/// the runs an earlier Sovra left (`left`), ended ones too, so that the desk
/// is told how each went.
async fn settle_what_was_left(
    parts: &Parts,
    driver: &WorkflowDriver,
    left: Vec<(RunId, WorkflowId)>,
    stopped: BTreeMap<WorkflowId, Vec<RunId>>,
) -> Vec<(RunId, WorkflowId)> {
    let mut real: BTreeSet<RunId> = BTreeSet::new();
    for (workflow, runs) in stopped {
        real.extend(runs.iter().cloned());
        parts
            .tell(WorkflowEvent::Stopped {
                what: StopWhat::TurnedOff(workflow),
                stopped: runs,
                not_stopped: Vec::new(),
                not_remembered: None,
            })
            .await;
    }
    let mut tries = Vec::new();
    if driver.recovered().await.is_err() {
        return tries;
    }
    for (run, workflow) in left {
        // One that cannot be read is looked at again with the tries: it is
        // found to be none, or how it went is told.
        let may_be_a_try = !real.contains(&run)
            && driver
                .run(&run)
                .await
                .map_or(true, |snapshot| snapshot.trial);
        if may_be_a_try {
            tries.push((run, workflow));
        }
    }
    tries
}

// ---------------------------------------------------------------------------
// Saying why not
// ---------------------------------------------------------------------------

/// The event for a command the driver did not carry out. A press of **Run**
/// is always told by its name that it started nothing, whatever the reason:
/// more than one place may wait to hear of it.
fn not_done(command: &WorkflowCommand, error: &DriverError, starting: bool) -> WorkflowEvent {
    let (words, refused) = words_of(error, starting);
    if !refused {
        tracing::warn!(%error, asked = ?command.asked(), "a workflow command could not be carried out");
    }
    if refused || starting {
        WorkflowEvent::Refused(command.refused(kind_of(error), words))
    } else {
        WorkflowEvent::Failed { message: words }
    }
}

/// Why nothing was read, for whoever reads without a screen.
fn not_read(error: &DriverError) -> RunsNotRead {
    let (words, _) = words_of(error, false);
    match kind_of(error) {
        WhyNot::Gone => RunsNotRead::Gone(words),
        WhyNot::Changed
        | WhyNot::NotReady
        | WhyNot::NotTried
        | WhyNot::SuggestionWaiting
        | WhyNot::Off
        | WhyNot::AlreadyOn
        | WhyNot::Confirm
        | WhyNot::Stopped
        | WhyNot::Limit
        | WhyNot::NotYours
        | WhyNot::NotFitting
        | WhyNot::PressUsed
        | WhyNot::NotNow => {
            tracing::warn!(%error, "workflow runs could not be read");
            RunsNotRead::Failed(words)
        }
    }
}

fn could_not_read() -> RunsNotRead {
    RunsNotRead::Failed(NOT_READ.to_owned())
}

/// The kind of a driver's refusal, for a screen or a phone to act on.
fn kind_of(error: &DriverError) -> WhyNot {
    let refusal = match error {
        DriverError::Busy | DriverError::Closed | DriverError::StopNotSaved => {
            return WhyNot::NotNow;
        }
        // From a phone there is nothing to press: it stays stopped.
        DriverError::EverythingStopped | DriverError::LiftedOnlyHere => return WhyNot::Stopped,
        DriverError::AnotherStop => return WhyNot::Changed,
        DriverError::StopNotReadable => return WhyNot::Confirm,
        // Sovra does nothing more with the run, whoever asks again.
        DriverError::UnknownWorkflow | DriverError::SetAside { .. } => return WhyNot::Gone,
        DriverError::Workflow(refusal) => refusal,
    };
    if is_over(refusal) {
        WhyNot::Gone
    } else if matches!(refusal, WorkflowError::ContentChanged) {
        WhyNot::Changed
    } else if matches!(refusal, WorkflowError::AnswerDoesNotFit) {
        WhyNot::NotFitting
    } else if matches!(refusal, WorkflowError::NotAllowedToAnswer) {
        WhyNot::NotYours
    } else if matches!(
        refusal,
        WorkflowError::NotReady(_) | WorkflowError::Unreadable(_)
    ) {
        WhyNot::NotReady
    } else {
        // Everything else is a store that failed or an order of entries a
        // person has no part in: pressing again is all there is to do.
        WhyNot::NotNow
    }
}

/// Whether what was asked about is not there, or is over.
fn is_over(refusal: &WorkflowError) -> bool {
    matches!(
        refusal,
        WorkflowError::NotFound(_)
            | WorkflowError::NotStarted
            | WorkflowError::RunFinished
            | WorkflowError::Stopped
            | WorkflowError::AlreadyStopping
            | WorkflowError::UnknownStep
            | WorkflowError::UnknownWait
            | WorkflowError::AlreadyAnswered
            | WorkflowError::QuestionExpired
            | WorkflowError::NoLongerAsked
            | WorkflowError::PersonDecided
    )
}

/// What a person is told about a driver's refusal, and whether it is a
/// refusal (an answer: no) or a failure (something could not be read or
/// written). `starting` says the command was a start, from which "busy"
/// always means the driver is still reading back what was left.
fn words_of(error: &DriverError, starting: bool) -> (String, bool) {
    match error {
        DriverError::Busy if starting => (STARTING_UP.to_owned(), true),
        DriverError::Busy => (TRY_AGAIN.to_owned(), true),
        DriverError::Closed => (SHUT_DOWN.to_owned(), false),
        DriverError::UnknownWorkflow
        | DriverError::SetAside { .. }
        | DriverError::EverythingStopped
        | DriverError::AnotherStop
        | DriverError::StopNotReadable
        | DriverError::LiftedOnlyHere => (as_sentence(&error.to_string()), true),
        DriverError::StopNotSaved => (as_sentence(&error.to_string()), false),
        DriverError::Workflow(
            WorkflowError::Unavailable(_)
            | WorkflowError::Backend(_)
            | WorkflowError::Conflict { .. },
        ) => (NOT_SAVED.to_owned(), false),
        DriverError::Workflow(WorkflowError::NotFound(_)) => {
            ("That run is no longer here.".to_owned(), true)
        }
        DriverError::Workflow(refusal) => (as_sentence(&refusal.to_string()), true),
    }
}

/// `words` as a sentence: a capital first, a full stop last.
fn as_sentence(words: &str) -> String {
    let words = words.trim();
    let mut letters = words.chars();
    let mut sentence: String = letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default();
    if !sentence.ends_with(['.', '!', '?']) {
        sentence.push('.');
    }
    sentence
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::WorkflowError;

    use super::*;

    #[test]
    fn a_drivers_no_is_said_in_a_sentence_a_person_can_read() {
        let said = |error: DriverError, starting: bool| words_of(&error, starting);
        assert_eq!(
            said(DriverError::Busy, true),
            (
                "Sovra is still starting up. Try again in a moment.".to_owned(),
                true
            )
        );
        assert_eq!(
            said(DriverError::Busy, false),
            (
                "Sovra cannot take this just now. Try again in a moment.".to_owned(),
                true
            )
        );
        assert_eq!(
            said(DriverError::UnknownWorkflow, true),
            (
                "Sovra does not have that version of the workflow.".to_owned(),
                true
            )
        );
        assert_eq!(
            said(DriverError::Workflow(WorkflowError::QuestionExpired), false),
            ("This question has run out of time.".to_owned(), true)
        );
        assert_eq!(
            said(
                DriverError::Workflow(WorkflowError::NotFound("r1".into())),
                false
            ),
            ("That run is no longer here.".to_owned(), true)
        );
        // What a database said is never shown: it is a failure, in plain words.
        let (words, refused) = said(
            DriverError::Workflow(WorkflowError::Backend("IO error: table locked".into())),
            false,
        );
        assert!(!refused);
        assert_eq!(
            words,
            "Sovra could not read or save this run just now. Try again."
        );
        assert!(!said(DriverError::Closed, false).1);
    }

    #[test]
    fn a_sentence_starts_with_a_capital_and_ends_with_a_full_stop() {
        assert_eq!(
            as_sentence("this run has not started"),
            "This run has not started."
        );
        assert_eq!(as_sentence("Already one."), "Already one.");
        assert_eq!(as_sentence("  why? "), "Why?");
        assert_eq!(as_sentence(""), ".");
    }
}
