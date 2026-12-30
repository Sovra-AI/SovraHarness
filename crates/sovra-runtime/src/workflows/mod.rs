//! The workflow driver: the service that carries workflow runs forward.
//!
//! The pure core (`sovra_core::workflows`) says what a run must do next. This
//! module does it, and writes every outcome into the run's journal through the
//! [`WorkflowStore`](sovra_core::workflows::WorkflowStore) port. It owns:
//!
//! - one task for each run that is doing something right now ([`run`]), and
//!   none for a run that waits for a person or a time;
//! - one timer for the whole driver ([`timers`]), which sleeps until the
//!   earliest moment any run must be looked at again;
//! - taking over the runs an earlier Sovra left unfinished;
//! - stopping one run, every run of one workflow, or everything;
//! - asking the gate right before each call, with the list of actions as it is
//!   then ([`gate`], [`live`]);
//! - letting go of runs that are over ([`history`]): the oldest of a workflow
//!   that has more than are kept, and all of one that was deleted.
//!
//! Everything it needs arrives through [`DriverPorts`]. It names no database,
//! carries out no action itself, and reads no clock but the one it is given.
//!
//! It is a service with a Rust API. `crate::workflow_runs` starts it, owns it
//! and puts `Command::Workflow` and `Event::Workflow` in front of it.

mod control;
mod copies;
mod driver;
mod gate;
mod history;
mod live;
mod read_back;
mod run;
mod signals;
mod timers;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use sovra_core::workflow_runs::{EverythingStopped, WAITS_FOR_A_STOPPED_RUN};
use sovra_core::workflows::{
    ActedFrom, ActionRunner, CLOCK_SETTLES, Definition, DefinitionHash, EVERYTHING_WAS_STOPPED,
    HeldUp, MAX_RUNS_KEPT, NotRunReason, RunId, RunState, RunView, TRIAL_COPY_GONE, TrialNote,
    TrialResult, TriggerEventId, Value, Who, WorkflowError, WorkflowId, WorkflowStore,
};
use sovra_core::{LocalZone, Timestamp};
use tokio::sync::Notify;

pub use driver::{Notices, Stopped, StoppedEverything, WorkflowDriver};
pub(crate) use live::ActionsKeeper;
pub use live::LiveActions;

/// Where a driver finds the exact version of a workflow a run keeps to.
///
/// A run names its workflow and the hash it started with, and finishes on that
/// version whatever is edited later. The real source is the workflow desk's
/// (`crate::workflow_desk::DeskDefinitions`); [`MemoryDefinitions`] is enough
/// for tests.
#[async_trait]
pub trait DefinitionSource: Send + Sync {
    /// The version `hash` of `workflow`, or `None` when Sovra no longer has it.
    async fn definition(
        &self,
        workflow: &WorkflowId,
        hash: DefinitionHash,
    ) -> Result<Option<Arc<Definition>>, WorkflowError>;

    /// Which of `workflows` a person deleted.
    ///
    /// Everything kept of the runs of a workflow named here is removed for
    /// good. So only one that is known to have been deleted is named: one
    /// that cannot be read, or that was never heard of, is left out, and a
    /// source that cannot tell just now says so with an error.
    async fn deleted_among(
        &self,
        workflows: BTreeSet<WorkflowId>,
    ) -> Result<BTreeSet<WorkflowId>, WorkflowError>;

    /// Returns once a workflow was deleted since this last returned. Dropping
    /// it before then misses nothing. Only the driver listens here.
    async fn one_was_deleted(&self);
}

/// Workflow versions kept in memory.
#[derive(Debug, Default)]
pub struct MemoryDefinitions {
    kept: Mutex<BTreeMap<(WorkflowId, DefinitionHash), Arc<Definition>>>,
    deleted: Mutex<BTreeSet<WorkflowId>>,
    one_was_deleted: Notify,
}

impl MemoryDefinitions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps this version, and gives back the hash a start names it by.
    pub fn keep(&self, definition: Definition) -> DefinitionHash {
        let hash = definition.hash();
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((definition.id.clone(), hash), Arc::new(definition));
        hash
    }

    /// Forgets every version of this workflow and says that it was deleted.
    pub fn delete(&self, workflow: &WorkflowId) {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _), _| id != workflow);
        self.deleted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(workflow.clone());
        self.one_was_deleted.notify_one();
    }
}

#[async_trait]
impl DefinitionSource for MemoryDefinitions {
    async fn definition(
        &self,
        workflow: &WorkflowId,
        hash: DefinitionHash,
    ) -> Result<Option<Arc<Definition>>, WorkflowError> {
        Ok(self
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(workflow.clone(), hash))
            .cloned())
    }

    async fn deleted_among(
        &self,
        workflows: BTreeSet<WorkflowId>,
    ) -> Result<BTreeSet<WorkflowId>, WorkflowError> {
        let deleted = self.deleted.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(workflows.intersection(&deleted).cloned().collect())
    }

    async fn one_was_deleted(&self) {
        self.one_was_deleted.notified().await;
    }
}

/// The time, read once where it is needed and passed down. The core never
/// reads a clock, and the driver reads only this one, so a test moves time by
/// hand.
#[derive(Clone)]
pub struct WorkflowClock {
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    day_start: Arc<dyn Fn(Timestamp) -> Timestamp + Send + Sync>,
    zone: Arc<dyn Fn() -> LocalZone + Send + Sync>,
}

const DAY_MS: i64 = 86_400_000;

impl WorkflowClock {
    /// `now` says what time it is. `day_start` gives the first instant of the
    /// person's own day that holds an instant: what "runs per day" counts from.
    /// Moments are said in UTC until [`Self::in_zone`] says otherwise.
    pub fn new(
        now: impl Fn() -> Timestamp + Send + Sync + 'static,
        day_start: impl Fn(Timestamp) -> Timestamp + Send + Sync + 'static,
    ) -> Self {
        Self {
            now: Arc::new(now),
            day_start: Arc::new(day_start),
            zone: Arc::new(LocalZone::utc),
        }
    }

    /// The same clock, read out to a person in the zone `zone` gives. It is
    /// asked each time, so a change of zone is seen while Sovra stays open.
    #[must_use]
    pub fn in_zone(self, zone: impl Fn() -> LocalZone + Send + Sync + 'static) -> Self {
        Self {
            zone: Arc::new(zone),
            ..self
        }
    }

    /// This computer's clock, with a day that starts at midnight in the zone
    /// `zone` finds, or at midnight UTC while it finds none.
    pub fn system(zone: impl Fn() -> Option<LocalZone> + Send + Sync + 'static) -> Self {
        let zone = Arc::new(move || zone().unwrap_or_else(|| LocalZone::unknown(0)));
        let here = Arc::clone(&zone);
        let day_start = move |at: Timestamp| {
            // Minutes east of UTC at that moment. A day on which the clocks
            // change is an hour out at one end, which a daily count can bear.
            let east = i64::from(here().offset_minutes_at(at)) * 60_000;
            let local = at.0.saturating_add(east);
            Timestamp(local.saturating_sub(local.rem_euclid(DAY_MS)) - east)
        };
        Self::new(crate::schedules::now, day_start).in_zone(move || zone())
    }

    pub(crate) fn now(&self) -> Timestamp {
        (self.now)()
    }

    pub(crate) fn day_start(&self, at: Timestamp) -> Timestamp {
        (self.day_start)(at)
    }

    /// The person's time zone as it is now.
    pub(crate) fn zone(&self) -> LocalZone {
        (self.zone)()
    }
}

impl std::fmt::Debug for WorkflowClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowClock").finish_non_exhaustive()
    }
}

/// How long the driver, and what starts workflows at their set time, wait for
/// things that are not a step's own deadline. The defaults suit a running
/// Sovra; a test shortens them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverSettings {
    /// The longest the timer sleeps before it looks at the store again. The
    /// computer may have slept, or its clock may have been set, in between.
    pub longest_nap: Duration,
    /// How soon the timer looks again while something that is due has not
    /// moved: its store could not be reached, or its run cannot go on.
    pub retry_nap: Duration,
    /// How long a runner is given to say whether a lost call already
    /// happened, before a person is asked instead.
    pub settle_wait: Duration,
    /// How many times an entry that could not be saved is tried again.
    pub save_tries: u32,
    /// The pause before each of those tries.
    pub save_pause: Duration,
    /// How many unfinished runs are read back at once when Sovra starts or
    /// when many fall due together.
    pub loads_at_once: usize,
    /// How long a start waits while unfinished runs from an earlier Sovra
    /// are still being read back. No start is decided before they are, so
    /// after this long the caller is told `Busy` and nothing is started.
    pub start_wait: Duration,
    /// The most starts that did not happen the driver remembers. The oldest
    /// is forgotten first.
    pub not_run_kept: usize,
    /// The most runs the driver lists as set aside.
    pub set_aside_kept: usize,
    /// How many notices a subscriber may fall behind before it is told it
    /// missed some.
    pub notices_kept: usize,
    /// The most runs of one workflow that are kept, tries included. The ones
    /// that started first go when it has more, and none that started today
    /// ([`runs_to_forget`](sovra_core::workflows::runs_to_forget)).
    pub runs_kept: u64,
    /// How long the clock must have gone evenly before a workflow starts by
    /// it.
    pub clock_settles: Duration,
    /// How many workflows are started together when many are due, and the
    /// pause before the next ones.
    pub starts_at_once: usize,
    pub between_starts: Duration,
}

impl Default for DriverSettings {
    fn default() -> Self {
        Self {
            longest_nap: Duration::from_secs(60),
            retry_nap: Duration::from_secs(5),
            settle_wait: Duration::from_secs(10),
            save_tries: 3,
            save_pause: Duration::from_millis(500),
            loads_at_once: 16,
            start_wait: Duration::from_secs(5),
            not_run_kept: 200,
            set_aside_kept: 500,
            notices_kept: 256,
            runs_kept: MAX_RUNS_KEPT,
            clock_settles: CLOCK_SETTLES,
            starts_at_once: 4,
            between_starts: Duration::from_secs(1),
        }
    }
}

/// Everything a driver is given when it starts.
#[derive(Clone)]
pub struct DriverPorts {
    pub store: Arc<dyn WorkflowStore>,
    pub runner: Arc<dyn ActionRunner>,
    /// What a workflow may use, read at the moment it matters: a run that
    /// started an hour ago is held to what is so now.
    pub catalogue: LiveActions,
    pub definitions: Arc<dyn DefinitionSource>,
    pub clock: WorkflowClock,
    pub settings: DriverSettings,
}

impl std::fmt::Debug for DriverPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverPorts")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

/// What starts a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartTrigger {
    /// One press of **Run**. `press` is minted once, where the button is
    /// pressed, and carried unchanged through every hop: the same press
    /// delivered twice is then still one run.
    ByHand {
        press: String,
        by: Who,
        /// Where they pressed it.
        from: ActedFrom,
        /// The chat they pressed it from, which is where the run talks.
        chat: Option<String>,
    },
    /// The moment a scheduled run was due, and what kept Sovra from starting
    /// it then.
    AtATime {
        due_at: Timestamp,
        held: Option<HeldUp>,
    },
}

impl StartTrigger {
    pub(crate) fn event(&self) -> TriggerEventId {
        match self {
            Self::ByHand { press, .. } => TriggerEventId::by_hand(press),
            Self::AtATime { due_at, .. } => TriggerEventId::at_a_time(*due_at),
        }
    }
}

/// A request to start one run of one exact version of a workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRequest {
    pub workflow: WorkflowId,
    pub definition: DefinitionHash,
    pub trigger: StartTrigger,
    pub input: BTreeMap<String, Value>,
}

/// What came of asking for a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartOutcome {
    /// The run has started.
    Started { run: RunId },
    /// The run is recorded and waits its turn behind the one that is going.
    Queued { run: RunId },
    /// This event already started a run. Nothing new was started.
    AlreadyStarted { run: RunId },
    /// The workflow skips a run while one is going. Nothing was started, and
    /// a press is on the not-run list.
    Skipped,
    /// It did not start. A press is on the not-run list.
    NotRun { why: NotRunWhy },
}

/// A request to try a workflow: one press of **Try it**.
///
/// A trial runs the copy of the workflow the person is looking at, which
/// need not be a kept version. So the copy itself is handed over, and the
/// driver keeps it for as long as the trial goes. The workflow and the hash
/// the trial keeps to are the copy's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialRequest {
    pub definition: Arc<Definition>,
    /// Minted once, where the button is pressed, as for a run by hand. The
    /// same press delivered twice is one trial. A trial and a real run from
    /// one press id are two things: each claims a name of its own.
    pub press: String,
    pub by: Who,
    /// Where they pressed it.
    pub from: ActedFrom,
    pub input: BTreeMap<String, Value>,
}

/// What came of asking for a trial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialStarted {
    /// The trial has started.
    Started { run: RunId },
    /// This press already started a trial. Nothing new was started.
    AlreadyStarted { run: RunId },
}

/// Why a run that was asked for did not start and was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRunWhy {
    /// One of the workflow's own limits.
    Limit(NotRunReason),
    /// Everything is stopped until a person lets workflows run again.
    EverythingStopped,
    /// The run before it had not ended, and the workflow skips one then.
    StillGoing,
    /// The workflow was turned off since the person looked.
    TurnedOff,
    /// The workflow was stopped after the press and before a run came of it.
    StoppedFirst,
}

impl NotRunWhy {
    /// As it is said at that moment, to whoever pressed.
    pub fn words(self) -> &'static str {
        match self {
            Self::Limit(limit) => limit.words(),
            Self::EverythingStopped => "Every workflow is stopped until you let them run again.",
            Self::StillGoing | Self::TurnedOff | Self::StoppedFirst => self.words_then(),
        }
    }

    /// As the list of starts that did not happen says it: what was so then.
    /// Where a set time can have the same reason, it has the same words.
    pub const fn words_then(self) -> &'static str {
        match self {
            Self::Limit(limit) => limit.words_then(),
            Self::EverythingStopped => EVERYTHING_WAS_STOPPED,
            Self::StillGoing => "The run before it was still going, so this one was skipped.",
            Self::TurnedOff => "The workflow was off then.",
            Self::StoppedFirst => "It was stopped before it began.",
        }
    }
}

/// A press that started no run. Kept so a person can see it and run it by
/// hand; it claimed nothing, so the same event may still start a run later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRun {
    pub workflow: WorkflowId,
    pub definition: DefinitionHash,
    pub trigger: TriggerEventId,
    pub at: Timestamp,
    pub why: NotRunWhy,
}

/// Why the driver does nothing more with a run for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetAsideWhy {
    /// Its history has a gap, a changed entry or a cut-short end.
    Damaged,
    /// Sovra no longer has the version of the workflow the run keeps to.
    NoDefinition,
    /// Another copy of Sovra has taken the run over.
    TakenOver,
}

/// A run in progress the driver is not carrying forward, and why, in words a
/// person can read. The run is left exactly as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAside {
    pub run: RunId,
    pub workflow: WorkflowId,
    pub why: SetAsideWhy,
    pub reason: String,
}

/// What changed about a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunChange {
    Started,
    /// Recorded, and waiting its turn.
    Queued,
    /// The journal has a new entry.
    Entry,
    /// A question was opened: the run now waits for a person.
    NeedsYou,
    Ended,
    SetAside,
    /// Nothing is kept of the run any more: its workflow was deleted, or has
    /// had so many runs since that this one went.
    Forgotten,
}

/// A small note that something changed. It never holds what an entry holds:
/// whoever wants the details asks for the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Run {
        run: RunId,
        workflow: WorkflowId,
        /// How many entries the run's journal now holds.
        entries: u64,
        what: RunChange,
    },
    /// A start that did not happen was put on the not-run list.
    NotRun { workflow: WorkflowId },
    /// Everything was stopped, or let run again.
    EverythingStopped { stopped: bool },
    /// The subscriber fell behind and this many notices were dropped. It
    /// should read what it shows again.
    Missed { count: u64 },
}

/// One run, read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSnapshot {
    /// What the journal adds up to. For a damaged journal, as far as it can
    /// be read.
    pub state: Arc<RunState>,
    /// The run step by step. `None` when Sovra no longer has the version of
    /// the workflow the run keeps to.
    pub view: Option<RunView>,
    /// The version of the workflow the run keeps to, or for a trial the copy
    /// it is run on. `None` when Sovra no longer has it.
    pub definition: Option<Arc<Definition>>,
    /// Why the journal cannot be trusted, when it cannot, as a sentence.
    pub damage: Option<String>,
    /// The run is recorded and waits behind another run of its workflow. It
    /// has started nothing. Its journal alone cannot say so: it reads like a
    /// run that has just started.
    pub waiting_its_turn: bool,
    /// It waits its turn, and everything it waits for was stopped: it starts
    /// as soon as the last step of that is over.
    pub after_a_stopped_run: bool,
    /// The driver is not carrying this run forward, and why.
    pub set_aside: Option<SetAside>,
    /// A trial run: the run behind **Try it**. A screen heads the whole of
    /// it **Simulated**. It changed nothing and sent nothing.
    pub trial: bool,
    /// For a trial that has ended: whether it was shown to its end with
    /// nothing a real run could not do, and why not. `None` for a real run,
    /// a trial still going, and a trial whose copy of the workflow is gone.
    pub trial_result: Option<TrialResult>,
    /// For a trial that has ended: what it did and did not check, one
    /// sentence each, in the order a screen shows them. Empty otherwise.
    pub trial_notes: Vec<TrialNote>,
}

impl RunSnapshot {
    /// Where the run stands, in the sentence a screen should show.
    ///
    /// It is the core's own sentence for the run, with the things only the
    /// driver knows said first: a run that is set aside says why, a journal
    /// that cannot be trusted says so, and a run that waits behind another
    /// says "Waiting for its turn.", or what it waits for when that was
    /// stopped.
    ///
    /// For a trial run every sentence this gives reads rightly under the
    /// word "Simulated": the core words a trial's ending so ("Finished.
    /// Nothing was changed."), and none of the driver's own sentences says
    /// that a step was done.
    pub fn status_words(&self) -> String {
        if let Some(aside) = &self.set_aside {
            return aside.reason.clone();
        }
        if let Some(damage) = &self.damage {
            return damage.clone();
        }
        if self.waiting_its_turn {
            return if self.after_a_stopped_run {
                WAITS_FOR_A_STOPPED_RUN.to_owned()
            } else {
                WAITING_ITS_TURN.to_owned()
            };
        }
        if let Some(view) = &self.view {
            return view.status.clone();
        }
        // With no version of the workflow to set the run against, how it
        // ended is still in its journal.
        match self.state.ending_words() {
            Some(words) => words,
            // About to be ended for that.
            None if self.trial => TRIAL_COPY_GONE.to_owned(),
            None => run::NO_DEFINITION.to_owned(),
        }
    }
}

/// What a screen shows for a run that waits behind another of its workflow.
pub const WAITING_ITS_TURN: &str = "Waiting for its turn.";

/// Where the driver stands, from its own accounting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverReport {
    /// The owner number this driver writes into every entry.
    pub owner: u64,
    /// The stop that is in force, while everything is stopped: its name, who
    /// did it and from where.
    pub everything_stopped: Option<EverythingStopped>,
    /// Runs that were told to stop and whose journal is not known to say so
    /// yet, as when the store does not take it. None of them goes on.
    pub stops_not_saved: Vec<RunId>,
    /// Tasks carrying a run right now. A waiting run has none.
    pub run_tasks: usize,
    /// Runs in progress the driver knows of, waiting ones included. Each
    /// costs one small entry and no task.
    pub runs_known: usize,
    /// Runs recorded and waiting their turn, the one that has waited longest
    /// first. Read back, such a run looks like one that has just started:
    /// only this list says it is waiting.
    pub queued: Vec<RunId>,
    /// Unfinished runs from an earlier Sovra that are still being read back.
    pub recovering: usize,
    /// Starts that did not happen, oldest first.
    pub not_run: Vec<NotRun>,
    /// Runs in progress the driver is not carrying forward.
    pub set_aside: Vec<SetAside>,
}

/// What the driver refuses or cannot do. Written for a person to read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DriverError {
    /// The core or the store said no, in its own words.
    #[error(transparent)]
    Workflow(#[from] WorkflowError),
    #[error("Sovra does not have that version of the workflow")]
    UnknownWorkflow,
    /// A workflow cannot be tried while everything is stopped: a trial still
    /// reads, and "stop everything" means Sovra does nothing at all.
    #[error(
        "every workflow is stopped until you let them run again, so Sovra did not try this one"
    )]
    EverythingStopped,
    /// The stop that was to be lifted is not the one in force. Everything was
    /// stopped again since, and stays stopped.
    #[error(
        "Everything was stopped again since you last looked, so workflows stay stopped. Look at \
         that stop, then let them run again"
    )]
    AnotherStop,
    /// What was kept of a stop of everything is damaged. A person at this
    /// computer may choose to go on without it
    /// ([`WorkflowDriver::resume_without_the_record`]).
    #[error(
        "Sovra can no longer read what it kept of this stop, so it cannot tell who stopped every \
         workflow, or from where. Everything stays stopped until you choose otherwise. If you let \
         workflows run again, runs that were stopped stay stopped, and what Sovra kept is put \
         aside and not deleted"
    )]
    StopNotReadable,
    /// The same, asked from a phone, where that choice is not offered.
    #[error(
        "Sovra can no longer read what it kept of this stop, so workflows can be let run again \
         only at the computer Sovra runs on. Until then everything stays stopped"
    )]
    LiftedOnlyHere,
    #[error("Sovra is doing nothing more with this run. {reason}")]
    SetAside { why: SetAsideWhy, reason: String },
    /// The store did not take the stop. It is in force all the same: the
    /// driver keeps it and tries again until the run's journal has it, and
    /// the run starts nothing meanwhile. Only a Sovra that closes before then
    /// forgets it.
    #[error(
        "Sovra could not write this stop down yet. The run starts nothing more while Sovra is \
         open, and Sovra keeps trying to write it down"
    )]
    StopNotSaved,
    /// Try again in a moment. From a start, it means Sovra is still reading
    /// back the runs an earlier Sovra left, and has started nothing. From an
    /// answer or a stop, too much is already waiting for that run.
    #[error("Sovra cannot take this just now; try again in a moment")]
    Busy,
    #[error("the part of Sovra that runs workflows has shut down")]
    Closed,
}
