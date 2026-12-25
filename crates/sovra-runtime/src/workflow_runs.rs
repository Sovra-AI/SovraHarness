//! Runs workflows for the app: owns the driver, and turns a person's commands
//! into what the driver does and the driver's notices into events.
//!
//! - **The driver starts in the background.** The store it needs arrives once
//!   the database is open, and the runs an earlier Sovra left are read back
//!   after that. Nothing here holds the app up while that happens, and a
//!   command that arrives first is told "Sovra is still starting up. Try again
//!   in a moment."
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
//! - **A try is a run that changes nothing.** **Try it** starts a trial run
//!   of the workflow as the person has it open, read from the desk at that
//!   moment. It is watched, answered and stopped like any run. When one ends,
//!   the desk is told whether it worked, because a workflow is turned on only
//!   after a try of it that did.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use sovra_core::Event;
use sovra_core::workflow_desk::{HelperAnswer, Tried, WorkflowStanding};
use sovra_core::workflow_files::WorkflowFiles;
use sovra_core::workflow_runs::{
    MAX_NOT_RUN_SHOWN, MAX_QUESTIONS_SHOWN, MAX_RUNS_SHOWN, NotRunRow, QuestionRow, RunRow,
    RunWatch, RunsStanding, STARTING_UP, StartAnswer, StopWhat, TryAnswer, WorkflowCommand,
    WorkflowEvent, WorkflowRuns as ListedRuns, may_run_now, may_try_now, press_is_sound,
};
use sovra_core::workflows::{
    ActionCatalogue, ActionRunner, OpenWait, RunCursor, RunId, RunListing, RunProgress, RunSummary,
    Who, WorkflowError, WorkflowId, WorkflowStore, builtin_actions, runner_gaps,
};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::workflow_desk::{DeskDefinitions, DeskReader};
use crate::workflows::{
    DefinitionSource, DriverError, DriverPorts, DriverSettings, Notice, Notices, RunChange,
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
/// How long stopping waits for a command that is being carried out.
const STOP_WAIT: Duration = Duration::from_secs(5);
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
    "Sovra could not tell this press of Try it from another. Press Try it again.";
const NOT_OPENED: &str = "Sovra could not read this workflow just now. Try again.";
const ONLY_A_TRY: &str = "This is a real run, and a real run gives every question its full \
                          time. Only a try can be moved on.";
const WAITS_FOR_YOU: &str = "This one waits for you however long it takes, so there is nothing \
                             to move on. Choose one of its answers.";
const TURNED_OFF_MEANWHILE: &str =
    "This workflow was turned off as the run started, so the run was stopped.";
const NOT_WRITTEN_DOWN: &str = "Sovra could not write this down, so everything stays stopped \
                                only until Sovra is closed.";

// ---------------------------------------------------------------------------
// What the composition root hands over
// ---------------------------------------------------------------------------

/// The giving end of [`workflow_store_handoff`].
#[derive(Debug, Clone)]
pub struct WorkflowStoreGiver(Sender<Arc<dyn WorkflowStore>>);

/// The store runs are kept in, once whoever opens the database has it.
#[derive(Debug)]
pub struct WorkflowStoreTaker(Receiver<Arc<dyn WorkflowStore>>);

/// A way to hand the runtime the store workflow runs are kept in, later.
///
/// The database is opened by the runtime, inside the memory factory, and one
/// opening serves both memory and workflow runs: a folder has one owner at a
/// time. So the composition root cannot have the store when it describes the
/// services. It puts the taker in [`WorkflowServices`] and the giver inside
/// its memory factory, which gives a clone of the opened store. Dropping the
/// giver without giving tells the runtime there is none.
pub fn workflow_store_handoff() -> (WorkflowStoreGiver, WorkflowStoreTaker) {
    let (giver, taker) = async_channel::bounded(1);
    (WorkflowStoreGiver(giver), WorkflowStoreTaker(taker))
}

impl WorkflowStoreGiver {
    /// Hands the store over. The first one given is the one used.
    pub fn give(&self, store: Arc<dyn WorkflowStore>) {
        let _ = self.0.try_send(store);
    }
}

impl WorkflowStoreTaker {
    /// A store that is there already.
    pub fn ready(store: Arc<dyn WorkflowStore>) -> Self {
        let (giver, taker) = workflow_store_handoff();
        giver.give(store);
        taker
    }

    /// The store, or `None` when whoever was to give one has gone.
    async fn take(self) -> Option<Arc<dyn WorkflowStore>> {
        self.0.recv().await.ok()
    }
}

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
}

impl WorkflowServices {
    pub fn new(store: WorkflowStoreTaker, actions: WorkflowActions) -> Self {
        Self {
            store,
            actions,
            settings: DriverSettings::default(),
        }
    }
}

/// What the service is started with, once the runtime has built the runner.
pub(crate) struct BringUp {
    pub(crate) store: WorkflowStoreTaker,
    pub(crate) runner: Arc<dyn ActionRunner>,
    pub(crate) settings: DriverSettings,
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
    messages: Sender<WorkflowCommand>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
}

impl WorkflowRuns {
    /// Starts the service. It answers commands at once, and the driver comes
    /// up behind it. `turned_off` names each workflow the desk turns off.
    pub(crate) fn start(
        services: Option<BringUp>,
        desk: DeskReader,
        turned_off: Receiver<WorkflowId>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (messages, inbox) = async_channel::bounded(QUEUE);
        let definitions = Arc::new(DeskDefinitions::new(desk.clone()));
        let (ready, started) = oneshot::channel();
        let driver = match services {
            Some(services) => {
                handle.spawn(bring_up(services, Arc::clone(&definitions), ready));
                Driver::Starting
            }
            None => Driver::Absent(NOT_SET_UP),
        };
        let service = Service {
            driver,
            parts: Parts {
                desk,
                definitions,
                events: events.clone(),
                catalogue: Arc::new(builtin_actions()),
            },
            watched: None,
            listed: None,
            marked: Marked::default(),
            told_questions: None,
            told_standing: None,
            turned_off_early: BTreeSet::new(),
            store: None,
            tries: BTreeMap::new(),
            jobs: JoinSet::new(),
        };
        let task = handle.spawn(service.run(inbox, turned_off, started));
        Self {
            messages,
            events,
            task,
        }
    }

    pub(crate) fn send(&self, command: WorkflowCommand) {
        if let Err(full) = self.messages.try_send(command) {
            let refusal = full.into_inner().refused(BUSY);
            let _ = self
                .events
                .try_send(Event::Workflow(WorkflowEvent::Refused(refusal)));
        }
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

/// Starts the driver once its store is there. A store that cannot be reached
/// is tried again, so a database that is slow to open does not leave Sovra
/// without workflows until it is restarted.
async fn bring_up(
    services: BringUp,
    definitions: Arc<DeskDefinitions>,
    ready: oneshot::Sender<Result<Up, &'static str>>,
) {
    let BringUp {
        store,
        runner,
        settings,
    } = services;
    let Some(store) = store.take().await else {
        tracing::warn!("no store for workflow runs was handed over; workflows cannot run");
        let _ = ready.send(Err(NO_STORE));
        return;
    };
    let catalogue = Arc::new(builtin_actions());
    let gaps = runner_gaps(&catalogue, runner.as_ref());
    if !gaps.is_empty() {
        tracing::warn!(
            gaps = gaps.len(),
            "the actions workflows may use and the actions that can be carried out differ"
        );
    }
    let ports = DriverPorts {
        store: Arc::clone(&store),
        runner,
        catalogue,
        definitions,
        clock: WorkflowClock::system(crate::local_zone),
        settings,
    };
    loop {
        match WorkflowDriver::start(ports.clone()).await {
            Ok(driver) => {
                let _ = ready.send(Ok((driver, store)));
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "the workflow driver could not start; trying again");
                tokio::time::sleep(settings.retry_nap).await;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------

/// The driver once it is up, and the store it runs on. The store is asked
/// for the list of a workflow's runs, which the driver does not keep.
type Up = (WorkflowDriver, Arc<dyn WorkflowStore>);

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
    definitions: Arc<DeskDefinitions>,
    events: Sender<Event>,
    catalogue: Arc<ActionCatalogue>,
}

impl Parts {
    async fn tell(&self, event: WorkflowEvent) {
        let _ = self.events.send(Event::Workflow(event)).await;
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

/// What changed since the screens were last told.
#[derive(Default)]
struct Marked {
    runs: BTreeSet<RunId>,
    workflows: BTreeSet<WorkflowId>,
    /// Everything that is shown is read again: notices were missed, or a
    /// command was carried out.
    everything: bool,
    /// What a person asked to be shown, so it is told even when nothing
    /// changed.
    asked: BTreeSet<Shown>,
    /// Something was asked for, so the screens are told now, not in a moment.
    now: bool,
}

impl Marked {
    fn any(&self) -> bool {
        self.everything
            || !self.asked.is_empty()
            || !self.runs.is_empty()
            || !self.workflows.is_empty()
    }
}

/// What a finished task asks of the loop.
#[derive(Default)]
struct After {
    /// Watch this run from now on.
    watch: Option<RunId>,
    /// The task only read, or only told the desk: nothing a screen shows has
    /// to be read again because of it.
    nothing_changed: bool,
}

impl After {
    fn nothing_changed() -> Self {
        Self {
            watch: None,
            nothing_changed: true,
        }
    }
}

struct Service {
    driver: Driver,
    parts: Parts,
    /// The run a screen is watching.
    watched: Option<RunId>,
    /// The workflow whose runs a screen lists.
    listed: Option<WorkflowId>,
    marked: Marked,
    /// The questions and the standing as the screens were last told, so they
    /// are told again only when these change.
    told_questions: Option<(Vec<QuestionRow>, usize)>,
    told_standing: Option<RunsStanding>,
    /// Workflows turned off before the driver was up. Their runs are stopped
    /// once it is.
    turned_off_early: BTreeSet<WorkflowId>,
    /// Where runs are kept, once the driver is up.
    store: Option<Arc<dyn WorkflowStore>>,
    /// Which runs are tries, as far as it has been read. A run is one or
    /// the other from its first entry and never changes.
    tries: BTreeMap<RunId, bool>,
    jobs: JoinSet<After>,
}

impl Service {
    async fn run(
        mut self,
        inbox: Receiver<WorkflowCommand>,
        turned_off: Receiver<WorkflowId>,
        mut started: oneshot::Receiver<Result<Up, &'static str>>,
    ) {
        let mut notices: Option<Notices> = None;
        let mut tell_at: Option<tokio::time::Instant> = None;
        let mut desk_open = true;
        loop {
            tokio::select! {
                command = inbox.recv() => {
                    let Ok(command) = command else { break };
                    self.command(command).await;
                }
                id = turned_off.recv(), if desk_open => match id {
                    Ok(id) => self.turned_off(id),
                    Err(_) => desk_open = false,
                },
                driver = &mut started, if matches!(self.driver, Driver::Starting) => {
                    notices = self.came_up(driver.unwrap_or(Err(SHUT_DOWN)));
                }
                notice = next_notice(&mut notices) => match notice {
                    Some(notice) => self.noticed(notice),
                    None => notices = None,
                },
                () = wait_until(tell_at), if tell_at.is_some() => {
                    tell_at = None;
                    self.tell_what_changed().await;
                }
                Some(done) = self.jobs.join_next(), if !self.jobs.is_empty() => {
                    if let Ok(after) = done {
                        if let Some(run) = after.watch {
                            self.watched = Some(run);
                            self.marked.asked.insert(Shown::Run);
                        }
                        // The command changed something, and its notices may
                        // have been gathered already.
                        if !after.nothing_changed {
                            self.marked.everything = true;
                            self.marked.now = true;
                        }
                    }
                }
            }
            if self.marked.any() {
                let now = tokio::time::Instant::now();
                if std::mem::take(&mut self.marked.now) {
                    tell_at = Some(now);
                } else if tell_at.is_none() {
                    tell_at = Some(now + GATHER);
                }
            }
        }
        self.jobs.shutdown().await;
        if let Driver::Ready(driver) = &self.driver {
            driver.shutdown().await;
        }
    }

    /// The driver is up, or there will be none.
    fn came_up(&mut self, driver: Result<Up, &'static str>) -> Option<Notices> {
        match driver {
            Ok((driver, store)) => {
                self.store = Some(store);
                let notices = driver.subscribe();
                let early = std::mem::take(&mut self.turned_off_early);
                let parts = self.parts.clone();
                let settle = driver.clone();
                self.jobs.spawn(async move {
                    settle_what_was_turned_off(&parts, &settle, early).await;
                    After::default()
                });
                self.driver = Driver::Ready(driver);
                self.marked.everything = true;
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
                // A run that ended may be a try, and the desk is told how a
                // try went. It is read on a task of its own.
                if what == RunChange::Ended
                    && let Driver::Ready(driver) = &self.driver
                {
                    let (parts, driver) = (self.parts.clone(), driver.clone());
                    let (run, workflow) = (run.clone(), workflow.clone());
                    self.jobs.spawn(async move {
                        tell_the_desk_of_a_try(&parts, &driver, &run, &workflow).await;
                        After::nothing_changed()
                    });
                }
                if self.marked.runs.len() >= MOST_MARKED {
                    self.marked.runs.clear();
                    self.marked.workflows.clear();
                    self.marked.everything = true;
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
            Notice::EverythingStopped { .. } | Notice::Missed { .. } => {
                self.marked.everything = true;
            }
        }
    }

    /// The desk turned this workflow off: its runs in progress stop.
    fn turned_off(&mut self, id: WorkflowId) {
        match &self.driver {
            Driver::Ready(driver) => {
                let (parts, driver) = (self.parts.clone(), driver.clone());
                self.jobs.spawn(async move {
                    stop_turned_off(&parts, &driver, id).await;
                    After::default()
                });
            }
            Driver::Starting => {
                self.turned_off_early.insert(id);
            }
            Driver::Absent(_) => {}
        }
    }

    async fn command(&mut self, command: WorkflowCommand) {
        let driver = match &self.driver {
            Driver::Ready(driver) => driver.clone(),
            Driver::Starting => {
                // What a screen asked to be shown is remembered, and shown
                // once the driver is up without being asked for again. A
                // change is not remembered: a person presses again.
                match &command {
                    WorkflowCommand::OpenRun { run } => self.watched = Some(run.clone()),
                    WorkflowCommand::ListRuns { workflow } => {
                        self.listed = Some(workflow.clone());
                    }
                    WorkflowCommand::RunNow { .. }
                    | WorkflowCommand::TryNow { .. }
                    | WorkflowCommand::StopRun { .. }
                    | WorkflowCommand::StopWorkflow { .. }
                    | WorkflowCommand::StopEverything { .. }
                    | WorkflowCommand::ResumeEverything
                    | WorkflowCommand::Answer { .. }
                    | WorkflowCommand::FinishWaitNow { .. }
                    | WorkflowCommand::MoreRuns { .. }
                    | WorkflowCommand::ListQuestions => {}
                }
                self.parts
                    .tell(WorkflowEvent::Refused(command.refused(STARTING_UP)))
                    .await;
                return;
            }
            Driver::Absent(why) => {
                self.parts
                    .tell(WorkflowEvent::Refused(command.refused(*why)))
                    .await;
                return;
            }
        };
        match command {
            // Reads are done with the next telling, which is now.
            WorkflowCommand::OpenRun { run } => {
                self.watched = Some(run);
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
            | WorkflowCommand::ResumeEverything
            | WorkflowCommand::Answer { .. }
            | WorkflowCommand::FinishWaitNow { .. }) => {
                let parts = self.parts.clone();
                self.jobs
                    .spawn(async move { carry_out(&parts, &driver, command).await });
            }
        }
    }

    /// Whether each run that has an open question is a try. A run is read
    /// once to find out, and remembered.
    async fn which_are_tries(&mut self, driver: &WorkflowDriver, open: &[OpenWait]) {
        if self.tries.len() > KINDS_KEPT {
            self.tries.clear();
        }
        for open in open.iter().take(MAX_QUESTIONS_SHOWN) {
            if self.tries.contains_key(&open.run) {
                continue;
            }
            // A run that cannot be read just now is asked about again with
            // the next telling. Until then its question is shown as a real
            // one, which claims nothing a try does not also keep to.
            if let Ok(snapshot) = driver.run(&open.run).await {
                self.tries.insert(open.run.clone(), snapshot.trial);
            }
        }
    }

    /// Reads what changed from the driver and tells the screens: the watched
    /// run, the listed workflow's runs, the open questions, and how things
    /// stand overall. The last two are told only when they differ from what
    /// was told before, unless a person asked.
    async fn tell_what_changed(&mut self) {
        let marked = std::mem::take(&mut self.marked);
        let Driver::Ready(driver) = &self.driver else {
            return;
        };
        let driver = driver.clone();
        let asked = |shown| marked.asked.contains(&shown);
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
                return;
            }
        };
        let needs_you: BTreeSet<&RunId> = open.iter().map(|open| &open.run).collect();

        if let Some(run) = self.watched.clone()
            && (asked(Shown::Run) || marked.everything || marked.runs.contains(&run))
        {
            match watch(&self.parts, &driver, &run).await {
                Ok(watched) => {
                    self.parts
                        .tell(WorkflowEvent::Run {
                            run: Box::new(watched),
                        })
                        .await;
                }
                Err(error) if asked(Shown::Run) => {
                    self.watched = None;
                    let command = WorkflowCommand::OpenRun { run };
                    self.parts.tell(not_done(&command, &error, false)).await;
                }
                // Nobody is waiting to hear, and a run that is not there
                // will not be there next time either.
                Err(DriverError::Workflow(WorkflowError::NotFound(_))) => self.watched = None,
                Err(error) => tracing::warn!(%error, "the watched run could not be read"),
            }
        }

        if let Some(workflow) = self.listed.clone()
            && let Some(store) = self.store.clone()
            && (asked(Shown::Runs) || marked.everything || marked.workflows.contains(&workflow))
        {
            match listed(&driver, store.as_ref(), &workflow, &needs_you).await {
                Ok(runs) => {
                    self.parts
                        .tell(WorkflowEvent::Runs {
                            runs: Box::new(runs),
                        })
                        .await;
                }
                Err(error) if asked(Shown::Runs) => {
                    let command = WorkflowCommand::ListRuns { workflow };
                    self.parts.tell(not_done(&command, &error, false)).await;
                }
                Err(error) => tracing::warn!(%error, "a workflow's runs could not be read"),
            }
        }

        self.which_are_tries(&driver, &open).await;
        let questions = question_rows(&self.parts, &open, &self.tries).await;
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
            Err(error) => tracing::warn!(%error, "how workflow runs stand could not be read"),
        }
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

/// One run as a screen shows it.
async fn watch(
    parts: &Parts,
    driver: &WorkflowDriver,
    run: &RunId,
) -> Result<RunWatch, DriverError> {
    let snapshot = driver.run(run).await?;
    let mut title = match (snapshot.state.workflow(), snapshot.state.definition_hash()) {
        (Some(workflow), Some(hash)) => parts
            .definitions
            .definition(workflow, hash)
            .await
            .ok()
            .flatten()
            .map(|definition| definition.title.clone()),
        (Some(_) | None, Some(_) | None) => None,
    };
    // A try runs the workflow as it was open, which need not be a kept
    // version. Its title is then the workflow's own, as it is now.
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
    Ok(watched_as(run, &snapshot, title.unwrap_or_default()))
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
        started_at: state.started_at(),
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
    driver: &WorkflowDriver,
    store: &dyn WorkflowStore,
    workflow: &WorkflowId,
    needs_you: &BTreeSet<&RunId>,
) -> Result<ListedRuns, DriverError> {
    let page = store.list_runs(workflow, MAX_RUNS_SHOWN, None).await?;
    let all = store.count_runs(workflow).await?;
    let older = all.saturating_sub(u64::try_from(page.len()).unwrap_or(u64::MAX));
    let runs = rows(driver, page, needs_you).await;
    let not_run = driver
        .report()
        .await?
        .not_run
        .into_iter()
        .rev()
        .filter(|not_run| not_run.workflow == *workflow)
        .take(MAX_NOT_RUN_SHOWN)
        .map(|not_run| NotRunRow {
            at: not_run.at,
            why: not_run.why.words().to_owned(),
        })
        .collect();
    Ok(ListedRuns {
        workflow: workflow.clone(),
        runs,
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
            let open = driver.open_questions().await.unwrap_or_default();
            let needs_you: BTreeSet<&RunId> = open.iter().map(|open| &open.run).collect();
            WorkflowEvent::MoreRuns {
                runs: rows(driver, page, &needs_you).await,
                workflow,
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

/// Runs as rows. Only a run in progress is read: whether it waits its turn
/// is known to the driver alone, and the driver's own sentence says more
/// than the list keeps.
async fn rows(
    driver: &WorkflowDriver,
    page: Vec<RunListing>,
    needs_you: &BTreeSet<&RunId>,
) -> Vec<RunRow> {
    let mut rows = Vec::with_capacity(page.len());
    for listing in page {
        let mut row = RunRow {
            status: summary_words(&listing.summary),
            started_at: Some(listing.started_at),
            ended_at: listing.ended_at,
            in_progress: listing.in_progress,
            trial: listing.trial,
            waiting_its_turn: false,
            needs_you: needs_you.contains(&listing.run),
            run: listing.run,
        };
        if row.in_progress
            && let Ok(snapshot) = driver.run(&row.run).await
        {
            row.status = snapshot.status_words();
            row.waiting_its_turn = snapshot.waiting_its_turn;
            // It may have ended between the list and this read.
            row.in_progress = snapshot.state.is_in_progress();
            row.ended_at = snapshot.state.ended_at();
        }
        rows.push(row);
    }
    rows
}

/// What the list of runs keeps about one run, as a sentence.
fn summary_words(summary: &RunSummary) -> String {
    match summary {
        RunSummary::NotStarted => "Not started yet.".to_owned(),
        RunSummary::InProgress { status } => match status {
            RunProgress::Running => "Running.",
            RunProgress::WaitingForAnswer => "Waiting for an answer.",
            RunProgress::WaitingForTime => "Waiting for its time.",
            RunProgress::NeedsPerson => "Needs you: a step did not work.",
            RunProgress::Stopping => "Stopping.",
        }
        .to_owned(),
        RunSummary::Ended { words, .. } => words.clone(),
        RunSummary::Damaged => "Part of this run's history is missing or was changed. Sovra \
                                does nothing more with it."
            .to_owned(),
    }
}

/// The open questions as rows, at most [`MAX_QUESTIONS_SHOWN`], and how many
/// more there are. A row carries its workflow's title as it is now.
async fn question_rows(
    parts: &Parts,
    open: &[OpenWait],
    tries: &BTreeMap<RunId, bool>,
) -> (Vec<QuestionRow>, usize) {
    let mut titles: BTreeMap<WorkflowId, String> = BTreeMap::new();
    let mut rows = Vec::new();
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
        let trial = tries.get(&open.run).copied().unwrap_or(false);
        rows.push(QuestionRow::of(open, title, trial, &parts.catalogue));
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
async fn carry_out(parts: &Parts, driver: &WorkflowDriver, command: WorkflowCommand) -> After {
    let mut after = After::default();
    let told = match &command {
        WorkflowCommand::RunNow {
            workflow,
            seen,
            press,
            scheduled_too,
            by: _,
        } => {
            let told = run_now(
                parts,
                driver,
                &command,
                workflow,
                *seen,
                press,
                *scheduled_too,
            )
            .await;
            if let WorkflowEvent::StartAnswered { answer, .. } = &told {
                after.watch = answer.run().cloned();
            }
            told
        }
        WorkflowCommand::TryNow {
            workflow,
            seen,
            press,
            by: _,
        } => {
            let told = try_now(parts, driver, &command, workflow, *seen, press).await;
            if let WorkflowEvent::TryAnswered { answer, .. } = &told {
                after.watch = Some(answer.run().clone());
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
                    WorkflowEvent::Refused(command.refused(ONLY_A_TRY))
                }
                Err(DriverError::Workflow(WorkflowError::UnknownTimer)) => {
                    WorkflowEvent::Refused(command.refused(WAITS_FOR_YOU))
                }
                Err(error) => not_done(&command, &error, false),
            }
        }
        WorkflowCommand::StopRun { run, by: _ } => match driver.stop_run(run, Who::Me).await {
            Ok(()) => WorkflowEvent::Stopped {
                what: StopWhat::Run(run.clone()),
                stopped: vec![run.clone()],
                not_stopped: Vec::new(),
                not_remembered: None,
            },
            Err(error) => not_done(&command, &error, false),
        },
        WorkflowCommand::StopWorkflow { workflow, by: _ } => {
            match driver.stop_workflow(workflow, Who::Me).await {
                Ok(runs) => stopped(StopWhat::Workflow(workflow.clone()), runs, None),
                Err(error) => not_done(&command, &error, false),
            }
        }
        WorkflowCommand::StopEverything { by: _ } => match driver.stop_everything(Who::Me).await {
            Ok(done) => {
                let not_remembered = done.remembered.err().map(|error| {
                    tracing::warn!(%error, "stopping everything could not be written down");
                    NOT_WRITTEN_DOWN.to_owned()
                });
                stopped(StopWhat::Everything, done.runs, not_remembered)
            }
            Err(error) => not_done(&command, &error, false),
        },
        WorkflowCommand::ResumeEverything => match driver.resume_everything().await {
            Ok(()) => WorkflowEvent::Resumed,
            Err(error) => not_done(&command, &error, false),
        },
        WorkflowCommand::Answer {
            run,
            wait,
            answer,
            content,
            by: _,
        } => match driver
            .answer(run, wait.clone(), Who::Me, answer.clone(), *content)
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
    parts.tell(told).await;
    after
}

/// One press of **Run**: the desk says whether the workflow may be run and as
/// which version, and the driver's limits decide the rest.
async fn run_now(
    parts: &Parts,
    driver: &WorkflowDriver,
    command: &WorkflowCommand,
    workflow: &WorkflowId,
    seen: sovra_core::workflows::DefinitionHash,
    press: &str,
    scheduled_too: bool,
) -> WorkflowEvent {
    if !press_is_sound(press) {
        return WorkflowEvent::Refused(command.refused(BAD_PRESS));
    }
    let definition = match on_and_in_use(parts, workflow).await {
        Ok(standing) => match may_run_now(&standing, seen, scheduled_too) {
            Ok(definition) => definition,
            Err(reason) => return WorkflowEvent::Refused(command.refused(reason)),
        },
        Err(reason) => return WorkflowEvent::Refused(command.refused(reason)),
    };
    let request = StartRequest {
        workflow: workflow.clone(),
        definition,
        trigger: StartTrigger::ByHand {
            press: press.to_owned(),
            by: Who::Me,
        },
        input: BTreeMap::new(),
    };
    let answer = match driver.start_run(request).await {
        Ok(StartOutcome::Started { run }) => StartAnswer::Started { run },
        Ok(StartOutcome::Queued { run }) => StartAnswer::Queued { run },
        Ok(StartOutcome::AlreadyStarted { run }) => StartAnswer::AlreadyStarted { run },
        Ok(StartOutcome::Skipped) => StartAnswer::Skipped,
        Ok(StartOutcome::NotRun { why }) => StartAnswer::NotRun {
            why: why.words().to_owned(),
        },
        Err(error) => return not_done(command, &error, true),
    };
    // The workflow may have been turned off while this start was on its way.
    // Turning off stops the runs there were then; this one came after.
    if let StartAnswer::Started { run } | StartAnswer::Queued { run } = &answer
        && on_and_in_use(parts, workflow)
            .await
            .is_ok_and(|standing| !standing.on)
    {
        if let Err(error) = driver.stop_run(run, Who::Me).await {
            tracing::warn!(%run, %error, "a run of a workflow that was turned off could not be stopped");
        }
        return WorkflowEvent::Refused(command.refused(TURNED_OFF_MEANWHILE));
    }
    WorkflowEvent::StartAnswered {
        workflow: workflow.clone(),
        press: press.to_owned(),
        answer,
    }
}

/// One press of **Try it**: the desk hands over the workflow as it is now,
/// and the driver starts a trial run of exactly that. It needs no workflow
/// to be on, and it changes nothing.
async fn try_now(
    parts: &Parts,
    driver: &WorkflowDriver,
    command: &WorkflowCommand,
    workflow: &WorkflowId,
    seen: sovra_core::workflows::DefinitionHash,
    press: &str,
) -> WorkflowEvent {
    if !press_is_sound(press) {
        return WorkflowEvent::Refused(command.refused(BAD_TRY_PRESS));
    }
    // Read quietly: trying a workflow opens nothing on a screen.
    let view = match parts.desk.read(workflow).await {
        HelperAnswer::Opened { view } => *view,
        HelperAnswer::Refused(refusal) => {
            return WorkflowEvent::Refused(command.refused(refusal.words()));
        }
        HelperAnswer::Failed { message } => {
            return WorkflowEvent::Refused(command.refused(message));
        }
        HelperAnswer::Listed { .. }
        | HelperAnswer::Created { .. }
        | HelperAnswer::Changed { .. }
        | HelperAnswer::WaitingForPerson { .. } => {
            return WorkflowEvent::Refused(command.refused(NOT_OPENED));
        }
    };
    if let Err(not_yet) = may_try_now(view.hash, seen, &view.report) {
        return WorkflowEvent::Refused(command.refused_until(not_yet));
    }
    let request = TrialRequest {
        definition: Arc::new(view.definition),
        press: press.to_owned(),
        by: Who::Me,
        input: BTreeMap::new(),
    };
    let answer = match driver.start_trial(request).await {
        Ok(TrialStarted::Started { run }) => TryAnswer::Started { run },
        Ok(TrialStarted::AlreadyStarted { run }) => TryAnswer::AlreadyStarted { run },
        Err(error) => return not_done(command, &error, false),
    };
    WorkflowEvent::TryAnswered {
        workflow: workflow.clone(),
        press: press.to_owned(),
        answer,
    }
}

/// A run ended. When it was a try whose result can be told, the desk hears
/// which workflow was tried and whether the try worked: turning a workflow
/// on waits for that. A real run, and a try that ended without a result
/// because its copy of the workflow was gone, tell the desk nothing.
async fn tell_the_desk_of_a_try(
    parts: &Parts,
    driver: &WorkflowDriver,
    run: &RunId,
    workflow: &WorkflowId,
) {
    let Ok(snapshot) = driver.run(run).await else {
        return;
    };
    if !snapshot.trial {
        return;
    }
    let Some(result) = snapshot.trial_result else {
        return;
    };
    let at = snapshot.state.ended_at().unwrap_or_else(crate::now);
    let tried = Tried::new(
        result.definition,
        at,
        result.worked,
        result.problems.first().map(String::as_str),
    );
    tracing::info!(%workflow, %run, worked = tried.worked, "a try of a workflow ended");
    parts.desk.tried(workflow, tried).await;
}

async fn on_and_in_use(parts: &Parts, workflow: &WorkflowId) -> Result<WorkflowStanding, String> {
    parts.desk.standing(workflow).await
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

/// The desk turned a workflow off: its runs in progress stop. The screens are
/// told only when there was something to stop.
async fn stop_turned_off(parts: &Parts, driver: &WorkflowDriver, workflow: WorkflowId) {
    match driver.stop_workflow(&workflow, Who::Me).await {
        Ok(runs) if runs.is_empty() => {}
        Ok(runs) => {
            tracing::info!(%workflow, runs = runs.len(), "a workflow was turned off; its runs stop");
            parts
                .tell(stopped(StopWhat::TurnedOff(workflow), runs, None))
                .await;
        }
        Err(error) => {
            tracing::warn!(%workflow, %error, "the runs of a workflow that was turned off could not be stopped");
        }
    }
}

/// Once the driver has read back what an earlier Sovra left: stops the runs
/// of every workflow that was turned off before the driver was up, or that is
/// off although it still has real runs. The second happens when Sovra closed
/// between a workflow being turned off and its runs being stopped. A try is
/// no such run: a workflow that is off may be tried.
async fn settle_what_was_turned_off(
    parts: &Parts,
    driver: &WorkflowDriver,
    early: BTreeSet<WorkflowId>,
) {
    if driver.recovered().await.is_err() {
        return;
    }
    let mut off = early;
    if let Ok(runs) = driver.runs_in_progress().await {
        let mut with_runs: BTreeSet<WorkflowId> = BTreeSet::new();
        for (run, of) in runs {
            // A try needs no workflow to be on, so a try of a workflow that
            // is off is no sign that a stop was cut short. A run that cannot
            // be read is taken for a real one.
            if with_runs.contains(&of)
                || driver.run(&run).await.is_ok_and(|snapshot| snapshot.trial)
            {
                continue;
            }
            with_runs.insert(of);
        }
        for workflow in with_runs {
            if parts
                .desk
                .standing(&workflow)
                .await
                .is_ok_and(|standing| !standing.on)
            {
                off.insert(workflow);
            }
        }
    }
    for workflow in off {
        stop_turned_off(parts, driver, workflow).await;
    }
}

// ---------------------------------------------------------------------------
// Saying why not
// ---------------------------------------------------------------------------

/// The event for a command the driver did not carry out.
fn not_done(command: &WorkflowCommand, error: &DriverError, starting: bool) -> WorkflowEvent {
    let (words, refused) = words_of(error, starting);
    if refused {
        WorkflowEvent::Refused(command.refused(words))
    } else {
        tracing::warn!(%error, asked = ?command.asked(), "a workflow command could not be carried out");
        WorkflowEvent::Failed { message: words }
    }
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
        | DriverError::EverythingStopped => (as_sentence(&error.to_string()), true),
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
