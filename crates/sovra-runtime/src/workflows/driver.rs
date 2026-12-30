//! The driver's handle and the one task behind it.
//!
//! Every change goes through one task, the supervisor, so that deciding
//! whether a run may start, giving a waiting run its turn and handing a stop
//! or an answer to the right task are never raced. The supervisor carries no
//! run itself and never waits for an action: it starts a task for a run that
//! has something to do ([`super::run`]) and hears back when that task ends.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sovra_core::Timestamp;
use sovra_core::group::ContentHash;
use sovra_core::workflows::{
    self, ActedFrom, Answer, DefinitionHash, OpenWait, RunId, RunIndex, RunState, StartClaim,
    StartDecision, StartLoad, StartedBy, TriggerEventId, WaitId, Who, WorkflowError, WorkflowId,
    may_start, run_view, trial_notes, trial_result,
};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

use super::control::{Damaged, EveryStop};
use super::copies::TrialCopies;
use super::history::{HistoryNote, keep_history};
use super::read_back::ReadBack;
use super::run::{RunEnd, RunExit, RunFacts, Seed, Shared, Turn, carry, sentence};
use super::signals::{AnswerAsk, Mailbox, Pending, Said, StoppedBy};
use super::timers::{TimerBell, keep_time};
use super::{
    DriverError, DriverPorts, DriverReport, NotRun, NotRunWhy, Notice, RunChange, RunSnapshot,
    SetAside, SetAsideWhy, StartOutcome, StartRequest, StartTrigger, TrialRequest, TrialStarted,
    control,
};

/// How one stop went, for each run it reached.
pub type Stopped = Vec<(RunId, Result<(), DriverError>)>;

/// What came of stopping everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedEverything {
    /// Whether the stop is written down and so holds after a restart. When it
    /// is not, everything is still stopped for as long as this Sovra is open,
    /// and the driver keeps trying to write it down.
    pub remembered: Result<(), WorkflowError>,
    /// Each run that was told to stop, and how that went. One whose stop
    /// could not be written down yet says [`DriverError::StopNotSaved`]: it
    /// starts nothing more all the same.
    pub runs: Stopped,
}

type Waiting = Vec<(RunId, oneshot::Receiver<Result<(), DriverError>>)>;

enum Request {
    Start {
        request: StartRequest,
        reply: oneshot::Sender<Result<StartOutcome, DriverError>>,
    },
    /// A start that was refused before it came to the driver.
    NotStarted {
        request: StartRequest,
        why: NotRunWhy,
        reply: oneshot::Sender<()>,
    },
    /// One press of **Try it**.
    Trial {
        request: TrialRequest,
        reply: oneshot::Sender<Result<TrialStarted, DriverError>>,
    },
    /// Something for one run, such as an answer. Its caller hears back
    /// through it.
    Signal {
        run: RunId,
        pending: Pending,
    },
    /// The run comes first in what is given back, and after it whatever was
    /// stopped with it.
    StopRun {
        run: RunId,
        by: StoppedBy,
        reply: oneshot::Sender<Waiting>,
    },
    StopWorkflow {
        workflow: WorkflowId,
        /// Leaves the runs alone that began after this moment.
        begun_by: Option<Timestamp>,
        by: StoppedBy,
        reply: oneshot::Sender<Result<Waiting, DriverError>>,
    },
    StopEverything {
        by: StoppedBy,
        reply: oneshot::Sender<(Result<(), WorkflowError>, Waiting)>,
    },
    ResumeEverything {
        stop: RunId,
        by: StoppedBy,
        damaged: Damaged,
        reply: oneshot::Sender<Result<(), DriverError>>,
    },
    Recovered {
        reply: oneshot::Sender<()>,
    },
    Report {
        reply: oneshot::Sender<DriverReport>,
    },
    /// What only the driver knows about one run.
    Standing {
        run: RunId,
        reply: oneshot::Sender<Standing>,
    },
    LookAtTimers,
    /// Nothing new is begun; what is going has this long to end.
    Close {
        hear_out: Duration,
        reply: oneshot::Sender<()>,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}

/// The tasks one driver owns. They end when the last handle is dropped.
struct Owned {
    supervisor: JoinHandle<()>,
    timer: JoinHandle<()>,
    history: JoinHandle<()>,
}

impl Drop for Owned {
    fn drop(&mut self) {
        // The supervisor owns every run's task, so they end with it. A step
        // in flight is found unfinished by the next driver, as after a crash.
        self.supervisor.abort();
        self.timer.abort();
        self.history.abort();
    }
}

struct Inner {
    shared: Arc<Shared>,
    requests: mpsc::Sender<Request>,
    /// The runs that are being shown, as far as they were read.
    read: ReadBack,
    _owned: Owned,
}

/// The workflow driver. Cheap to clone; every clone reaches the same driver,
/// and the driver stops when the last one is dropped.
#[derive(Clone)]
pub struct WorkflowDriver {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for WorkflowDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowDriver")
            .field("owner", &self.inner.shared.owner)
            .finish_non_exhaustive()
    }
}

/// Notices of what changed, in order. Bounded: a subscriber that falls behind
/// is told how many it missed and reads again.
#[derive(Debug)]
pub struct Notices {
    inner: broadcast::Receiver<Notice>,
}

impl Notices {
    /// The next notice. `None` once the driver has gone.
    pub async fn next(&mut self) -> Option<Notice> {
        match self.inner.recv().await {
            Ok(notice) => Some(notice),
            Err(broadcast::error::RecvError::Lagged(count)) => Some(Notice::Missed { count }),
            Err(broadcast::error::RecvError::Closed) => None,
        }
    }

    /// The next notice when there is one already. It never waits.
    pub(crate) fn next_already_here(&mut self) -> Option<Notice> {
        match self.inner.try_recv() {
            Ok(notice) => Some(notice),
            Err(broadcast::error::TryRecvError::Lagged(count)) => Some(Notice::Missed { count }),
            Err(broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed) => {
                None
            }
        }
    }
}

impl WorkflowDriver {
    /// Starts a driver on the async runtime this is called from.
    ///
    /// It takes a fresh owner number from the store, and from then on every
    /// run an earlier driver left unfinished is read back and taken over.
    /// Refused when the store cannot be reached: nothing is started then.
    pub async fn start(ports: DriverPorts) -> Result<Self, DriverError> {
        Self::start_on(ports, &tokio::runtime::Handle::current()).await
    }

    /// [`Self::start`], with the runtime that owns the driver's tasks.
    pub(crate) async fn start_on(
        ports: DriverPorts,
        handle: &tokio::runtime::Handle,
    ) -> Result<Self, DriverError> {
        let owner = ports.store.next_owner().await?;
        let in_progress = ports.store.runs_in_progress().await?;
        let stopped = control::stop_in_force(ports.store.as_ref(), &in_progress).await;
        let unfinished: Vec<(RunId, WorkflowId)> = in_progress
            .into_iter()
            .filter(|(_, workflow)| !control::is_marker(workflow))
            .collect();
        tracing::info!(
            owner,
            unfinished = unfinished.len(),
            everything_stopped = stopped.is_some(),
            "workflow driver started"
        );
        let (notices, _) = broadcast::channel(ports.settings.notices_kept.max(1));
        let bell = Arc::new(TimerBell::default());
        let shared = Arc::new(Shared {
            offered: ports.runner.actions().into_iter().collect(),
            owner,
            bell: Arc::clone(&bell),
            notices,
            copies: TrialCopies::default(),
            closing: AtomicBool::new(false),
            ports,
        });
        let (requests, inbox) = mpsc::channel(64);
        let (due_tx, due) = mpsc::channel(4);
        let timer = handle.spawn(keep_time(
            Arc::clone(&shared.ports.store),
            shared.ports.clock.clone(),
            shared.ports.settings,
            bell,
            due_tx,
        ));
        let (note_tx, notes) = mpsc::channel(16);
        // Listening before any run can end.
        let ends = shared.notices.subscribe();
        let supervisor = Supervisor::new(Arc::clone(&shared), unfinished, stopped);
        let supervisor = handle.spawn(supervisor.run(inbox, due, notes));
        let history = handle.spawn(keep_history(Arc::clone(&shared), ends, note_tx));
        Ok(Self {
            inner: Arc::new(Inner {
                shared,
                requests,
                read: ReadBack::default(),
                _owned: Owned {
                    supervisor,
                    timer,
                    history,
                },
            }),
        })
    }

    async fn ask<T>(
        &self,
        request: impl FnOnce(oneshot::Sender<T>) -> Request,
    ) -> Result<T, DriverError> {
        let (reply, answer) = oneshot::channel();
        self.inner
            .requests
            .send(request(reply))
            .await
            .map_err(|_| DriverError::Closed)?;
        answer.await.map_err(|_| DriverError::Closed)
    }

    /// Starts a run of one exact version of a workflow, for one event.
    ///
    /// The same event starts at most one run, however often and however
    /// closely together it is delivered. The workflow's own limits decide
    /// whether the run starts, waits its turn, is skipped, or goes on the
    /// not-run list. Waits until unfinished runs from an earlier Sovra have
    /// been read back, so those are counted.
    pub async fn start_run(&self, request: StartRequest) -> Result<StartOutcome, DriverError> {
        self.ask(|reply| Request::Start { request, reply }).await?
    }

    /// Puts a start that was refused before it came to the driver on the
    /// not-run list, beside those the driver did not start itself.
    pub async fn did_not_start(
        &self,
        request: StartRequest,
        why: NotRunWhy,
    ) -> Result<(), DriverError> {
        self.ask(|reply| Request::NotStarted {
            request,
            why,
            reply,
        })
        .await
    }

    /// Answers an open question: who answered, where they were, what, and
    /// the hash of the question they were shown. Who they are decides
    /// whether they may; where they were is only written down. Refused, with
    /// nothing written and nothing run, when the core refuses it: another
    /// question's hash, a person who may not answer, a late answer, a second
    /// answer.
    pub async fn answer(
        &self,
        run: &RunId,
        wait: WaitId,
        by: Who,
        from: ActedFrom,
        answer: Answer,
        content: ContentHash,
    ) -> Result<(), DriverError> {
        let (reply, done) = oneshot::channel();
        let pending = Pending::answer(AnswerAsk {
            wait,
            said: Said::Answer {
                by,
                from,
                answer,
                content,
            },
            reply,
        });
        self.signal(run, pending).await?;
        done.await.map_err(|_| DriverError::Closed)?
    }

    /// Stops one run. Returns once the stop is in the run's journal: from
    /// then on the run starts nothing more. An action already running is
    /// heard out, or given up on at its deadline, and the run then ends as
    /// stopped. Needs no runner and no AI. `from` says where the person was.
    ///
    /// When the store does not take the stop, this says
    /// [`DriverError::StopNotSaved`], and the stop holds all the same: the
    /// driver keeps it, the run starts nothing, and it is written down as
    /// soon as the store works again.
    ///
    /// Stopping a run that was stopped already takes away the start by hand
    /// that waits for it to be over: whoever pressed **Stop**, **Run** and
    /// **Stop** wants nothing to run.
    pub async fn stop_run(&self, run: &RunId, by: Who, from: ActedFrom) -> Result<(), DriverError> {
        let by = StoppedBy { who: by, from };
        let waiting = self
            .ask(|reply| Request::StopRun {
                run: run.clone(),
                by,
                reply,
            })
            .await?;
        let mut heard = heard(waiting).await.into_iter().map(|(_, how)| how);
        let this_run = heard.next().unwrap_or(Err(DriverError::Closed));
        heard.fold(this_run, |so_far, next| match so_far {
            // The run being over by now is no fault when there was a start
            // behind it to stop: that is then what the stop was for.
            Ok(()) | Err(DriverError::Workflow(WorkflowError::RunFinished)) => next,
            Err(fault) => Err(fault),
        })
    }

    /// Tries a workflow: starts a trial run of the copy in `request`.
    ///
    /// A trial changes nothing and sends nothing. Only a step that reads and
    /// stays on this computer is carried out; every other step is written
    /// down as what it would do. It is no run of its workflow: it is not put
    /// to the workflow's limits, never waits its turn, and is counted by
    /// nothing that counts runs, so it starts whatever else is going and
    /// does not wait for unfinished runs to be read back.
    ///
    /// Refused while everything is stopped, and when the checker would not
    /// let the copy be turned on.
    pub async fn start_trial(&self, request: TrialRequest) -> Result<TrialStarted, DriverError> {
        self.ask(|reply| Request::Trial { request, reply }).await?
    }

    /// Treats an open question of a trial run as unanswered now, without
    /// waiting out its time, so a person sees what silence does. What
    /// follows is what the workflow says follows a question nobody answered.
    ///
    /// Refused for a real run, where every question gets its full time, and
    /// for a question that is not open or that waits for a person however
    /// long it takes.
    pub async fn finish_wait_now(&self, run: &RunId, wait: WaitId) -> Result<(), DriverError> {
        let (reply, done) = oneshot::channel();
        let pending = Pending::answer(AnswerAsk {
            wait,
            said: Said::FinishNow,
            reply,
        });
        self.signal(run, pending).await?;
        done.await.map_err(|_| DriverError::Closed)?
    }

    async fn signal(&self, run: &RunId, pending: Pending) -> Result<(), DriverError> {
        self.inner
            .requests
            .send(Request::Signal {
                run: run.clone(),
                pending,
            })
            .await
            .map_err(|_| DriverError::Closed)
    }

    /// Stops every run of one workflow that is in progress, waiting ones
    /// included. It does not keep the workflow from starting again.
    pub async fn stop_workflow(
        &self,
        workflow: &WorkflowId,
        by: Who,
        from: ActedFrom,
    ) -> Result<Stopped, DriverError> {
        let by = StoppedBy { who: by, from };
        let waiting = self
            .ask(|reply| Request::StopWorkflow {
                workflow: workflow.clone(),
                begun_by: None,
                by,
                reply,
            })
            .await??;
        Ok(heard(waiting).await)
    }

    /// Stops the runs of one workflow that are in progress and began at `at`
    /// or before.
    pub(crate) async fn stop_runs_begun_by(
        &self,
        workflow: &WorkflowId,
        at: Timestamp,
        by: Who,
        from: ActedFrom,
    ) -> Result<Stopped, DriverError> {
        let by = StoppedBy { who: by, from };
        let waiting = self
            .ask(|reply| Request::StopWorkflow {
                workflow: workflow.clone(),
                begun_by: Some(at),
                by,
                reply,
            })
            .await??;
        Ok(heard(waiting).await)
    }

    /// Stops every run and refuses every new start until
    /// [`Self::resume_everything`]. Remembered across a restart, with who
    /// stopped it and where they were.
    pub async fn stop_everything(
        &self,
        by: Who,
        from: ActedFrom,
    ) -> Result<StoppedEverything, DriverError> {
        let by = StoppedBy { who: by, from };
        let (remembered, waiting) = self
            .ask(|reply| Request::StopEverything { by, reply })
            .await?;
        Ok(StoppedEverything {
            remembered,
            runs: heard(waiting).await,
        })
    }

    /// Lets workflows start again after [`Self::stop_everything`]. Runs that
    /// were stopped stay stopped.
    ///
    /// `stop` is the stop being lifted ([`DriverReport::everything_stopped`]).
    /// Refused with [`DriverError::AnotherStop`], and nothing starts, when it
    /// is not the one in force. Nothing being stopped is no fault. `by` and
    /// `from` say who lets them run, and where they were.
    ///
    /// Refused with [`DriverError::StopNotReadable`] when what was kept of a
    /// stop cannot be read any more: see [`Self::resume_without_the_record`].
    pub async fn resume_everything(
        &self,
        stop: &RunId,
        by: Who,
        from: ActedFrom,
    ) -> Result<(), DriverError> {
        self.lift(stop, StoppedBy { who: by, from }, Damaged::Say)
            .await
    }

    /// [`Self::resume_everything`] for a person who was told that what was
    /// kept of a stop cannot be read, and chose to go on without it. The
    /// damaged record stays in the store as it is and counts no more.
    ///
    /// Refused with [`DriverError::LiftedOnlyHere`] from anywhere but the
    /// computer Sovra runs on.
    pub async fn resume_without_the_record(
        &self,
        stop: &RunId,
        by: Who,
        from: ActedFrom,
    ) -> Result<(), DriverError> {
        self.lift(stop, StoppedBy { who: by, from }, Damaged::PutAside)
            .await
    }

    async fn lift(&self, stop: &RunId, by: StoppedBy, damaged: Damaged) -> Result<(), DriverError> {
        let stop = stop.clone();
        self.ask(|reply| Request::ResumeEverything {
            stop,
            by,
            damaged,
            reply,
        })
        .await?
    }

    /// One run, read back from its journal: its state, and step by step.
    pub async fn run(&self, run: &RunId) -> Result<RunSnapshot, DriverError> {
        let ports = &self.inner.shared.ports;
        let (state, damage) = self.inner.read.run(ports.store.as_ref(), run).await?;
        let damage = damage.map(|damage| sentence(&damage.to_string()));
        // The version the run keeps to: for a trial, the copy it was handed.
        let definition = match (state.workflow(), state.definition_hash()) {
            (Some(workflow), Some(hash)) => self.inner.shared.definition_of(workflow, hash).await?,
            (Some(_) | None, Some(_) | None) => None,
        };
        let zone = ports.clock.zone();
        let view = definition
            .as_ref()
            .map(|definition| run_view(&state, definition, &zone));
        // What a trial worked out, once it has ended, so that whoever shows
        // it needs nothing more. Both give nothing for a real run.
        let (trial_result, trial_notes) = match &definition {
            Some(definition) if state.outcome().is_some() => (
                trial_result(&state, definition),
                trial_notes(&state, definition),
            ),
            Some(_) | None => (None, Vec::new()),
        };
        // Whether it waits its turn or is set aside is not in the journal.
        let standing = self
            .ask(|reply| Request::Standing {
                run: run.clone(),
                reply,
            })
            .await?;
        Ok(RunSnapshot {
            trial: state.is_trial(),
            state,
            view,
            definition,
            damage,
            waiting_its_turn: standing.waiting_its_turn,
            after_a_stopped_run: standing.after_a_stopped_run,
            set_aside: standing.set_aside,
            trial_result,
            trial_notes,
        })
    }

    /// Runs that have started and not ended, waiting ones included.
    pub async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, DriverError> {
        let mut runs = self.inner.shared.ports.store.runs_in_progress().await?;
        runs.retain(|(_, workflow)| !control::is_marker(workflow));
        Ok(runs)
    }

    /// Every question waiting for an answer, in any run.
    pub async fn open_questions(&self) -> Result<Vec<OpenWait>, DriverError> {
        Ok(self.inner.shared.ports.store.open_waits().await?)
    }

    /// Notices of every change from now on.
    pub fn subscribe(&self) -> Notices {
        Notices {
            inner: self.inner.shared.notices.subscribe(),
        }
    }

    /// Where the driver stands: its tasks, what it set aside, what did not run.
    pub async fn report(&self) -> Result<DriverReport, DriverError> {
        self.ask(|reply| Request::Report { reply }).await
    }

    /// Returns once every run an earlier Sovra left unfinished has been read
    /// back and taken over, or set aside.
    pub async fn recovered(&self) -> Result<(), DriverError> {
        self.ask(|reply| Request::Recovered { reply }).await
    }

    /// Has the timer look at what is due now. It looks by itself when a time
    /// comes; this is for a clock that was moved.
    pub async fn look_at_timers(&self) -> Result<(), DriverError> {
        self.inner
            .requests
            .send(Request::LookAtTimers)
            .await
            .map_err(|_| DriverError::Closed)
    }

    /// Stops the driver as [`Self::shutdown`] does, but begins no further step
    /// and gives one that is going `hear_out` to end and be written down
    /// first: a step whose end is written is never asked about later.
    pub async fn close(&self, hear_out: Duration) {
        let _ = self.ask(|reply| Request::Close { hear_out, reply }).await;
    }

    /// Stops the driver and waits until its tasks have gone. Nothing is
    /// written: a step in flight is found unfinished at the next start.
    pub async fn shutdown(&self) {
        let _ = self.ask(|reply| Request::Shutdown { reply }).await;
    }
}

async fn heard(waiting: Waiting) -> Stopped {
    let mut stopped = Vec::with_capacity(waiting.len());
    for (run, done) in waiting {
        let how = done.await.unwrap_or(Err(DriverError::Closed));
        stopped.push((run, how));
    }
    stopped
}

/// The small entry the driver keeps for each run in progress.
struct Known {
    workflow: WorkflowId,
    trigger: Option<TriggerEventId>,
    started_at: Timestamp,
    deadline: Timestamp,
    /// It waits behind another run of its workflow and has started nothing.
    queued: bool,
    /// Its journal says it was stopped, and it is not over yet: its last step
    /// is still going, or is still to be given up on.
    stopped: bool,
    /// It was asked for by hand after the run it waits for was stopped.
    /// Stopping that run again takes it away. It is not kept over a restart,
    /// which ends every stopped run before anything can wait for it.
    after_a_stop: bool,
    /// For a trial run, the copy of the workflow it is run on. A trial is
    /// no run of its workflow: nothing that counts runs counts it, and it
    /// never waits its turn or holds one up.
    trial: Option<DefinitionHash>,
}

impl Known {
    /// Whether this is a real run of `workflow`: what overlap, the queue
    /// and turns are about.
    fn is_a_run_of(&self, workflow: &WorkflowId) -> bool {
        self.trial.is_none() && self.workflow == *workflow
    }
}

/// What the journal of a run cannot say and the driver can.
struct Standing {
    waiting_its_turn: bool,
    after_a_stopped_run: bool,
    set_aside: Option<SetAside>,
}

/// A start that arrived while unfinished runs were still being read back.
struct WaitingStart {
    request: StartRequest,
    reply: oneshot::Sender<Result<StartOutcome, DriverError>>,
    /// When its caller is told to try again instead.
    give_up_at: tokio::time::Instant,
}

/// Starts that wait for recovery, at most. More than this are told to try
/// again.
const STARTS_DEFERRED: usize = 256;

struct Supervisor {
    shared: Arc<Shared>,
    tasks: JoinSet<RunExit>,
    task_runs: HashMap<tokio::task::Id, RunId>,
    /// Runs with a task right now.
    active: BTreeMap<RunId, Arc<Mailbox>>,
    /// What arrived for a run whose task was already on its way out.
    limbo: BTreeMap<RunId, Pending>,
    known: BTreeMap<RunId, Known>,
    set_aside: BTreeMap<RunId, SetAside>,
    /// Runs nothing is kept of any more, whose task has not ended yet.
    forgotten: BTreeSet<RunId>,
    not_run: VecDeque<NotRun>,
    /// The stop that is in force, while everything is stopped.
    stopped: Option<EveryStop>,
    /// It is not written down yet: when to try again.
    unwritten: Option<tokio::time::Instant>,
    /// Stops that were asked for and are not known to be in their run's
    /// journal. Each goes with every task its run is given until one ends
    /// with the stop written down, so a run whose stop the store did not
    /// take never goes on without it.
    stops: BTreeMap<RunId, StoppedBy>,
    /// Unfinished runs from an earlier Sovra that have not been read yet,
    /// each with the workflow the store says it is a run of.
    recovering: BTreeMap<RunId, WorkflowId>,
    /// Runs to read back when a task slot is free, in order, each once.
    backlog: VecDeque<RunId>,
    backlogged: BTreeSet<RunId>,
    /// Starts that wait for recovery, oldest first. Each waits a bounded
    /// time: no start is decided before recovery is done, and none hangs.
    waiting_starts: VecDeque<WaitingStart>,
    /// Callers that asked to be told when recovery is done.
    waiting_recovered: Vec<oneshot::Sender<()>>,
    /// Runs whose task could not reach the store, and when to try again.
    faulted: VecDeque<(tokio::time::Instant, RunId)>,
    /// Among those, runs with an entry the store may have kept although it
    /// called it a fault: the number of that entry. The run's next task finds
    /// out, and tells of it.
    untold: BTreeMap<RunId, u64>,
}

impl Supervisor {
    fn new(
        shared: Arc<Shared>,
        unfinished: Vec<(RunId, WorkflowId)>,
        stopped: Option<EveryStop>,
    ) -> Self {
        let runs = || unfinished.iter().map(|(run, _)| run.clone());
        Self {
            shared,
            tasks: JoinSet::new(),
            task_runs: HashMap::new(),
            active: BTreeMap::new(),
            limbo: BTreeMap::new(),
            known: BTreeMap::new(),
            set_aside: BTreeMap::new(),
            forgotten: BTreeSet::new(),
            not_run: VecDeque::new(),
            stopped,
            unwritten: None,
            stops: BTreeMap::new(),
            backlogged: runs().collect(),
            backlog: runs().collect(),
            recovering: unfinished.into_iter().collect(),
            waiting_starts: VecDeque::new(),
            waiting_recovered: Vec::new(),
            faulted: VecDeque::new(),
            untold: BTreeMap::new(),
        }
    }

    async fn run(
        mut self,
        mut inbox: mpsc::Receiver<Request>,
        mut due: mpsc::Receiver<Vec<RunId>>,
        mut notes: mpsc::Receiver<HistoryNote>,
    ) {
        loop {
            self.fill_slots();
            let retry_at = self.faulted.front().map(|(at, _)| *at);
            let give_up_at = self.waiting_starts.front().map(|start| start.give_up_at);
            let write_at = self.unwritten;
            tokio::select! {
                request = inbox.recv() => {
                    let Some(request) = request else { break };
                    if self.handle(request).await {
                        break;
                    }
                }
                Some(runs) = due.recv() => self.due(runs),
                Some(note) = notes.recv() => self.heed(note).await,
                Some(joined) = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                    self.joined(joined).await;
                }
                () = sleep_until(retry_at), if retry_at.is_some() => self.retry_faulted(),
                () = sleep_until(give_up_at), if give_up_at.is_some() => self.give_up_on_starts(),
                () = sleep_until(write_at), if write_at.is_some() => {
                    // Its fault is logged, and it is tried again.
                    let _ = self.write_down_the_stop().await;
                }
            }
        }
        // Dropping the set ends every run's task at its next wait.
        self.tasks.shutdown().await;
    }

    /// True when the driver is to stop.
    async fn handle(&mut self, request: Request) -> bool {
        match request {
            Request::NotStarted {
                request,
                why,
                reply,
            } => {
                self.did_not_run(&request, request.trigger.event(), self.shared.now(), why);
                let _ = reply.send(());
            }
            Request::Start { request, reply } => {
                if self.recovering.is_empty() {
                    let outcome = self.start(request).await;
                    let _ = reply.send(outcome);
                } else if self.waiting_starts.len() < STARTS_DEFERRED {
                    // Until every unfinished run is read back, the driver
                    // does not know what is already going, so it decides
                    // nothing. The start waits a short while for that, and
                    // no longer.
                    let give_up_at =
                        tokio::time::Instant::now() + self.shared.ports.settings.start_wait;
                    self.waiting_starts.push_back(WaitingStart {
                        request,
                        reply,
                        give_up_at,
                    });
                } else {
                    let _ = reply.send(Err(DriverError::Busy));
                }
            }
            Request::Trial { request, reply } => {
                let outcome = self.try_it(request).await;
                let _ = reply.send(outcome);
            }
            Request::Signal { run, pending } => self.signal(run, pending),
            Request::StopRun { run, by, reply } => {
                let _ = reply.send(self.stop_one(run, &by));
            }
            Request::StopWorkflow {
                workflow,
                begun_by,
                by,
                reply,
            } => {
                let stopped = self.stop_runs(Some(&workflow), begun_by, &by).await;
                let _ = reply.send(stopped.map_err(DriverError::Workflow));
            }
            Request::StopEverything { by, reply } => {
                let _ = reply.send(self.stop_everything(by).await);
            }
            Request::ResumeEverything {
                stop,
                by,
                damaged,
                reply,
            } => {
                let _ = reply.send(self.resume_everything(&stop, &by, damaged).await);
            }
            Request::Recovered { reply } => {
                if self.recovering.is_empty() {
                    let _ = reply.send(());
                } else {
                    self.waiting_recovered.push(reply);
                }
            }
            Request::Report { reply } => {
                let _ = reply.send(self.report());
            }
            Request::Standing { run, reply } => {
                let _ = reply.send(Standing {
                    waiting_its_turn: self.known.get(&run).is_some_and(|known| known.queued),
                    after_a_stopped_run: self.waits_only_for_stopped_runs(&run),
                    set_aside: self.set_aside.get(&run).cloned(),
                });
            }
            Request::LookAtTimers => self.shared.bell.look_now(),
            Request::Close { hear_out, reply } => {
                self.shared.closing.store(true, Ordering::SeqCst);
                let _ = tokio::time::timeout(hear_out, async {
                    while self.tasks.join_next().await.is_some() {}
                })
                .await;
                self.tasks.shutdown().await;
                let _ = reply.send(());
                return true;
            }
            Request::Shutdown { reply } => {
                self.tasks.shutdown().await;
                let _ = reply.send(());
                return true;
            }
        }
        false
    }

    fn report(&self) -> DriverReport {
        let mut queued: Vec<(&RunId, &Known)> = self
            .known
            .iter()
            .filter(|(_, known)| known.queued)
            .collect();
        queued.sort_by_key(|(run, known)| (known.started_at, *run));
        DriverReport {
            owner: self.shared.owner,
            everything_stopped: self.stopped.as_ref().map(EveryStop::told),
            stops_not_saved: self.stops.keys().cloned().collect(),
            run_tasks: self.active.len(),
            runs_known: self.known.len(),
            queued: queued.into_iter().map(|(run, _)| run.clone()).collect(),
            recovering: self.recovering.len(),
            not_run: self.not_run.iter().cloned().collect(),
            set_aside: self.set_aside.values().cloned().collect(),
        }
    }

    // ---- starting ----

    async fn start(&mut self, request: StartRequest) -> Result<StartOutcome, DriverError> {
        let shared = Arc::clone(&self.shared);
        let ports = &shared.ports;
        let now = shared.now();
        let trigger = request.trigger.event();
        if self.stopped.is_some() {
            return Ok(self.did_not_run(&request, trigger, now, NotRunWhy::EverythingStopped));
        }
        // The same event while its run is still going: say which run, before
        // any limit is counted against it.
        let same = self.known.iter().find(|(_, known)| {
            known.workflow == request.workflow && known.trigger.as_ref() == Some(&trigger)
        });
        if let Some((run, _)) = same {
            return Ok(StartOutcome::AlreadyStarted { run: run.clone() });
        }
        let definition = ports
            .definitions
            .definition(&request.workflow, request.definition)
            .await?
            .ok_or(DriverError::UnknownWorkflow)?;
        let started_by = match &request.trigger {
            StartTrigger::ByHand { by, from, chat, .. } => StartedBy::ByHand {
                by: by.clone(),
                from: from.clone(),
                chat: chat.clone(),
            },
            StartTrigger::AtATime { due_at, held } => StartedBy::AtATime {
                due_at: *due_at,
                held: *held,
            },
        };
        let by_hand = match &started_by {
            StartedBy::ByHand { .. } => true,
            StartedBy::AtATime { .. } => false,
        };
        let mut load = StartLoad {
            started_today: ports
                .store
                .runs_started_since(&request.workflow, ports.clock.day_start(now))
                .await?,
            ..StartLoad::default()
        };
        // Whether the run that is going was stopped.
        let mut after_a_stop = false;
        for (run, known) in &self.known {
            // A trial of the workflow is not a run of it, and is left out.
            if !known.is_a_run_of(&request.workflow) {
                continue;
            }
            let stopped = self.is_stopping(run);
            if known.queued {
                load.queued = load.queued.saturating_add(1);
            } else {
                load.in_progress = load.in_progress.saturating_add(1);
                after_a_stop |= stopped;
            }
            if stopped {
                load.stopped = load.stopped.saturating_add(1);
            }
        }
        let queued = match may_start(&definition.limits, load, &started_by) {
            StartDecision::Skip => {
                self.did_not_run(&request, trigger, now, NotRunWhy::StillGoing);
                return Ok(StartOutcome::Skipped);
            }
            StartDecision::NotRun { why } => {
                return Ok(self.did_not_run(&request, trigger, now, NotRunWhy::Limit(why)));
            }
            StartDecision::Start => false,
            StartDecision::Queue => true,
        };
        let run = mint_run_id()?;
        let StartRequest {
            workflow, input, ..
        } = request;
        let started = workflows::start(
            &definition,
            &ports.catalogue.now(),
            run.clone(),
            trigger.clone(),
            input,
            started_by,
        )?;
        let mut state = RunState::default();
        let first = state.entry(shared.owner, now, started);
        state.apply(&first)?;
        // The store claims the event and writes the first entry together, so
        // the same event never starts two runs, whatever the timing. A run
        // that waits its turn is claimed now too: it holds after a restart.
        let claim = ports
            .store
            .start_run(&workflow, &trigger, &run, first, RunIndex::of(&state))
            .await?;
        match claim {
            StartClaim::AlreadyUsed { run } => return Ok(StartOutcome::AlreadyStarted { run }),
            StartClaim::Started => {}
        }
        let deadline = state.deadline().unwrap_or(now);
        self.known.insert(
            run.clone(),
            Known {
                workflow: workflow.clone(),
                trigger: Some(trigger),
                started_at: now,
                deadline,
                queued,
                stopped: false,
                after_a_stop: queued && by_hand && after_a_stop,
                trial: None,
            },
        );
        shared.bell.waits_for(deadline);
        tracing::info!(run = %run, workflow = %workflow, queued, "workflow run started");
        shared.tell(Notice::Run {
            run: run.clone(),
            workflow,
            entries: 1,
            what: if queued {
                RunChange::Queued
            } else {
                RunChange::Started
            },
        });
        if queued {
            return Ok(StartOutcome::Queued { run });
        }
        self.spawn(
            run.clone(),
            Seed::Fresh(Box::new(state)),
            Turn::Go,
            Pending::default(),
        );
        Ok(StartOutcome::Started { run })
    }

    /// Starts a trial run of the copy in `request`.
    ///
    /// A trial is no run of its workflow, so nothing here asks `may_start`
    /// or counts anything, and it need not wait for unfinished runs to be
    /// read back. It claims a name of its own (`try:<press>`), which no real
    /// run can have.
    async fn try_it(&mut self, request: TrialRequest) -> Result<TrialStarted, DriverError> {
        // "Stop everything" means Sovra does nothing until told otherwise.
        // A trial changes nothing, but it still reads and still asks, so it
        // is refused too, in words, and can be tried again afterwards.
        if self.stopped.is_some() {
            return Err(DriverError::EverythingStopped);
        }
        let shared = Arc::clone(&self.shared);
        let ports = &shared.ports;
        let now = shared.now();
        let TrialRequest {
            definition,
            press,
            by,
            from,
            input,
        } = request;
        let workflow = definition.id.clone();
        let copy = definition.hash();
        let run = mint_run_id()?;
        let started = workflows::start_trial(
            &definition,
            &ports.catalogue.now(),
            run.clone(),
            &press,
            input,
            by,
            from,
        )?;
        let mut state = RunState::default();
        let first = state.entry(shared.owner, now, started);
        state.apply(&first)?;
        let trigger = TriggerEventId::trying(&press);
        // The copy is kept before the claim, so the trial's task never looks
        // for it in vain.
        shared.copies.keep(&run, &definition);
        let claim = ports
            .store
            .start_run(&workflow, &trigger, &run, first, RunIndex::of(&state))
            .await;
        match claim {
            Ok(StartClaim::Started) => {}
            Ok(StartClaim::AlreadyUsed { run: earlier }) => {
                shared.copies.ended(&run, &workflow, copy);
                return Ok(TrialStarted::AlreadyStarted { run: earlier });
            }
            Err(error) => {
                shared.copies.ended(&run, &workflow, copy);
                return Err(error.into());
            }
        }
        let deadline = state.deadline().unwrap_or(now);
        self.known.insert(
            run.clone(),
            Known {
                workflow: workflow.clone(),
                trigger: Some(trigger),
                started_at: now,
                deadline,
                queued: false,
                stopped: false,
                after_a_stop: false,
                trial: Some(copy),
            },
        );
        shared.bell.waits_for(deadline);
        tracing::info!(run = %run, workflow = %workflow, "workflow trial started");
        shared.tell(Notice::Run {
            run: run.clone(),
            workflow,
            entries: 1,
            what: RunChange::Started,
        });
        self.spawn(
            run.clone(),
            Seed::Fresh(Box::new(state)),
            Turn::Go,
            Pending::default(),
        );
        Ok(TrialStarted::Started { run })
    }

    /// Puts a press that started no run on the list a person can read. The
    /// oldest is forgotten first, so the list never grows without end.
    ///
    /// A set time is not put here: whoever asked for it writes it down with
    /// the workflow's other set times, and one that comes every few minutes
    /// would push the presses out.
    fn did_not_run(
        &mut self,
        request: &StartRequest,
        trigger: TriggerEventId,
        at: Timestamp,
        why: NotRunWhy,
    ) -> StartOutcome {
        if trigger.is_a_time() {
            tracing::info!(workflow = %request.workflow, "workflow run did not start at its time");
            return StartOutcome::NotRun { why };
        }
        let kept = self.shared.ports.settings.not_run_kept.max(1);
        while self.not_run.len() >= kept {
            self.not_run.pop_front();
        }
        self.not_run.push_back(NotRun {
            workflow: request.workflow.clone(),
            definition: request.definition,
            trigger,
            at,
            why,
        });
        tracing::info!(workflow = %request.workflow, kept = self.not_run.len(), "workflow run did not start");
        self.shared.tell(Notice::NotRun {
            workflow: request.workflow.clone(),
        });
        StartOutcome::NotRun { why }
    }

    // ---- tasks ----

    fn spawn(&mut self, run: RunId, seed: Seed, turn: Turn, mut first: Pending) {
        // While everything is stopped no run goes on, whatever it is looked
        // at for.
        if let Some(stop) = &self.stopped {
            self.stops
                .entry(run.clone())
                .or_insert_with(|| stop.by.clone());
        }
        self.keep_stop(&run, &first);
        if let Some(by) = self.stops.get(&run) {
            first.merge(Pending::stop(by.clone(), None));
        }
        let mail = Arc::new(Mailbox::new(first));
        self.active.insert(run.clone(), Arc::clone(&mail));
        let untold = self.untold.remove(&run);
        let task = self.tasks.spawn(carry(
            Arc::clone(&self.shared),
            run.clone(),
            seed,
            turn,
            mail,
            untold,
        ));
        self.task_runs.insert(task.id(), run);
    }

    /// Whether a run that is not being recovered may start steps.
    fn turn_of(&self, run: &RunId) -> Turn {
        if self.recovering.contains_key(run) {
            Turn::Recover
        } else if self.known.get(run).is_some_and(|known| known.queued) {
            Turn::Held
        } else {
            Turn::Go
        }
    }

    /// Keeps the stop in `pending`, when it holds one, until a task of the
    /// run has written it down.
    fn keep_stop(&mut self, run: &RunId, pending: &Pending) {
        if let Some(stop) = &pending.stop {
            self.stops
                .entry(run.clone())
                .or_insert_with(|| stop.by.clone());
        }
    }

    /// Has the run looked at again a little later.
    fn try_again_later(&mut self, run: RunId) {
        if !self.faulted.iter().any(|(_, again)| *again == run) {
            let at = tokio::time::Instant::now() + self.shared.ports.settings.retry_nap;
            self.faulted.push_back((at, run));
        }
    }

    /// Hands a stop, an answer or a nudge to the run's task, starting one
    /// when the run has none.
    fn signal(&mut self, run: RunId, pending: Pending) {
        self.keep_stop(&run, &pending);
        if let Some(mail) = self.active.get(&run) {
            if let Err(back) = mail.put(pending) {
                // The task is on its way out. It is started again with this
                // as soon as it has gone.
                self.limbo.entry(run).or_default().merge(back);
            }
            return;
        }
        let turn = self.turn_of(&run);
        self.spawn(run, Seed::Load, turn, pending);
    }

    /// Starts tasks for runs that wait to be read back, a bounded number at
    /// a time, so a thousand unfinished runs do not all load at once.
    fn fill_slots(&mut self) {
        let slots = self.shared.ports.settings.loads_at_once.max(1);
        while self.active.len() < slots {
            let Some(run) = self.backlog.pop_front() else {
                break;
            };
            if !self.backlogged.remove(&run) || self.active.contains_key(&run) {
                continue;
            }
            // While everything is stopped, a run an earlier Sovra left is
            // stopped as it is taken over, as any run that is looked at is: a
            // stop that was cut short by a restart is finished here.
            let turn = self.turn_of(&run);
            self.spawn(run, Seed::Load, turn, Pending::default());
        }
    }

    /// The timer named these runs: a time each was waiting for has come.
    fn due(&mut self, runs: Vec<RunId>) {
        let now = self.shared.now();
        for run in runs {
            if let Some(mail) = self.active.get(&run) {
                if let Err(back) = mail.put(Pending::wake()) {
                    self.limbo.entry(run).or_default().merge(back);
                }
                continue;
            }
            // A run that is set aside is left exactly as it is.
            if self.set_aside.contains_key(&run) {
                continue;
            }
            // A run that waits its turn is only looked at once its own time
            // is over, to end it.
            let waits_its_turn = self
                .known
                .get(&run)
                .is_some_and(|known| known.queued && now < known.deadline);
            if waits_its_turn {
                continue;
            }
            if self.backlogged.insert(run.clone()) {
                self.backlog.push_back(run);
            }
        }
    }

    fn retry_faulted(&mut self) {
        let now = tokio::time::Instant::now();
        while let Some((at, _)) = self.faulted.front() {
            if *at > now {
                break;
            }
            if let Some((_, run)) = self.faulted.pop_front()
                && self.backlogged.insert(run.clone())
            {
                self.backlog.push_back(run);
            }
        }
    }

    async fn joined(&mut self, joined: Result<(tokio::task::Id, RunExit), tokio::task::JoinError>) {
        match joined {
            Ok((id, exit)) => {
                self.task_runs.remove(&id);
                self.ended(exit).await;
            }
            Err(error) => {
                // A task that panicked wrote nothing more. Its run is as the
                // store has it, and the timer brings it back when it is due.
                let Some(run) = self.task_runs.remove(&error.id()) else {
                    return;
                };
                tracing::error!(run = %run, panicked = error.is_panic(), "workflow run task ended without an answer");
                self.active.remove(&run);
                self.forgotten.remove(&run);
                if let Some(waiting) = self.limbo.remove(&run) {
                    waiting.refuse(&DriverError::Closed);
                }
                // It is not known whether a stop was written down. The next
                // task finds out, and writes it if it was not.
                if self.stops.contains_key(&run) {
                    self.try_again_later(run.clone());
                }
                if self.recovering.remove(&run).is_some() {
                    self.backlogged.remove(&run);
                    self.recovery_may_be_done().await;
                }
            }
        }
    }

    /// A run's task has ended: note where the run stands, and deal with what
    /// arrived for it too late.
    async fn ended(&mut self, exit: RunExit) {
        let RunExit {
            run,
            end,
            facts,
            held,
            left: mut waiting,
            untold,
        } = exit;
        self.active.remove(&run);
        let forgotten = self.forgotten.remove(&run);
        if let Some(more) = self.limbo.remove(&run) {
            waiting.merge(more);
        }
        // A run the store could not hand over has not been read back yet. It
        // stays among those being recovered, so no start is decided without it.
        let unread = match &end {
            RunEnd::Faulted(error) => !matches!(error, WorkflowError::NotFound(_)),
            RunEnd::Waiting | RunEnd::Ended | RunEnd::SetAside { .. } => false,
        };
        if let Some(entry) = untold.filter(|_| unread) {
            self.untold.insert(run.clone(), entry);
        }
        let recovered = if unread {
            None
        } else {
            self.recovering.remove(&run)
        };
        let was_recovering = recovered.is_some();
        if was_recovering {
            self.backlogged.remove(&run);
        }
        // The task ended with the stop in the journal, or the run is over or
        // is not this driver's to stop. A stop that came too late for it is
        // in `waiting`, and is kept again with the next task.
        if !unread {
            self.stops.remove(&run);
        }
        let not_stopped = end.why_not_stopped();
        match end {
            RunEnd::Waiting => {
                self.set_aside.remove(&run);
                let promoted = self.note(&run, facts, held);
                if !waiting.is_empty() || promoted {
                    let turn = self.turn_of(&run);
                    self.spawn(run, Seed::Load, turn, waiting);
                }
            }
            RunEnd::Ended => {
                waiting.refuse(&DriverError::Workflow(WorkflowError::RunFinished));
                self.set_aside.remove(&run);
                let known = self
                    .known
                    .remove(&run)
                    .map(|known| (known.workflow, known.trial))
                    .or(facts.map(|facts| (facts.workflow, facts.trial)));
                if let Some((workflow, trial)) = known {
                    if let Some(copy) = trial {
                        // Its copy of the workflow is kept a while longer,
                        // for reading the trial back.
                        self.shared.copies.ended(&run, &workflow, copy);
                    }
                    self.give_the_next_its_turn(&workflow);
                }
            }
            RunEnd::SetAside { why, reason } => {
                waiting.refuse(&DriverError::SetAside {
                    why,
                    reason: reason.clone(),
                });
                // It no longer counts as going on: a run that cannot be
                // carried on must not hold up its workflow for good. Its
                // workflow is named by whatever still can: the driver's own
                // entry, the journal's first line, or the store's row.
                let workflow = self
                    .known
                    .remove(&run)
                    .map(|known| known.workflow)
                    .or(facts.map(|facts| facts.workflow))
                    .or(recovered)
                    .or_else(|| self.set_aside.get(&run).map(|aside| aside.workflow.clone()));
                if let Some(workflow) = workflow {
                    if !forgotten {
                        self.set_run_aside(run, workflow.clone(), why, reason);
                    }
                    self.give_the_next_its_turn(&workflow);
                }
            }
            RunEnd::Faulted(error) => {
                tracing::warn!(run = %run, %error, "workflow run could not be carried on just now");
                waiting.refuse_each(&not_stopped, &DriverError::Workflow(error));
                self.note(&run, facts, held);
                // A run nobody has heard of is not tried again.
                if unread {
                    self.try_again_later(run);
                }
            }
        }
        if was_recovering {
            self.recovery_may_be_done().await;
        }
    }

    /// Keeps the small entry for a run in progress. True when the run was
    /// given its turn while its task still held it back, so it must go again.
    fn note(&mut self, run: &RunId, facts: Option<RunFacts>, held: bool) -> bool {
        let Some(facts) = facts else {
            return false;
        };
        if let Some(known) = self.known.get_mut(run) {
            known.deadline = facts.deadline;
            // Nothing takes a stop back.
            known.stopped |= facts.stopped;
            if !held {
                // Its task was let go on, so it is not waiting its turn,
                // whatever an earlier look at it could not find out.
                known.queued = false;
            }
            return held && !known.queued;
        }
        self.known.insert(
            run.clone(),
            Known {
                workflow: facts.workflow,
                trigger: facts.trigger,
                started_at: facts.started_at,
                deadline: facts.deadline,
                queued: held && facts.trial.is_none(),
                stopped: facts.stopped,
                after_a_stop: false,
                trial: facts.trial,
            },
        );
        false
    }

    fn set_run_aside(
        &mut self,
        run: RunId,
        workflow: WorkflowId,
        why: SetAsideWhy,
        reason: String,
    ) {
        tracing::warn!(run = %run, workflow = %workflow, ?why, "workflow run set aside");
        self.shared.tell(Notice::Run {
            run: run.clone(),
            workflow: workflow.clone(),
            entries: 0,
            what: RunChange::SetAside,
        });
        if self.set_aside.len() >= self.shared.ports.settings.set_aside_kept.max(1)
            && !self.set_aside.contains_key(&run)
        {
            return;
        }
        self.set_aside.insert(
            run.clone(),
            SetAside {
                run,
                workflow,
                why,
                reason,
            },
        );
    }

    /// A workflow runs one at a time. When none of its runs is going, the one
    /// that has waited longest goes.
    fn give_the_next_its_turn(&mut self, workflow: &WorkflowId) {
        let of_workflow = || {
            self.known
                .iter()
                .filter(|(_, known)| known.is_a_run_of(workflow))
        };
        if of_workflow().any(|(_, known)| !known.queued) {
            return;
        }
        let next = of_workflow()
            .min_by_key(|(run, known)| (known.started_at, (*run).clone()))
            .map(|(run, _)| run.clone());
        let Some(run) = next else {
            return;
        };
        if let Some(known) = self.known.get_mut(&run) {
            known.queued = false;
        }
        tracing::info!(run = %run, workflow = %workflow, "workflow run given its turn");
        // A task that is still looking at it ends first, and `ended` starts
        // it again.
        if !self.active.contains_key(&run) {
            self.spawn(run, Seed::Load, Turn::Go, Pending::default());
        }
    }

    /// Once every unfinished run has been read back: runs that had not begun
    /// are given their turns, and what waited for recovery is dealt with.
    async fn recovery_may_be_done(&mut self) {
        if !self.recovering.is_empty() {
            return;
        }
        let waiting: BTreeSet<WorkflowId> = self
            .known
            .values()
            .filter(|known| known.queued)
            .map(|known| known.workflow.clone())
            .collect();
        for workflow in waiting {
            self.give_the_next_its_turn(&workflow);
        }
        tracing::info!(
            runs = self.known.len(),
            set_aside = self.set_aside.len(),
            "workflow driver has read back every unfinished run"
        );
        for reply in std::mem::take(&mut self.waiting_recovered) {
            let _ = reply.send(());
        }
        for start in std::mem::take(&mut self.waiting_starts) {
            // A caller that has gone is not started a run it will never
            // hear of.
            if start.reply.is_closed() {
                continue;
            }
            let outcome = self.start(start.request).await;
            let _ = start.reply.send(outcome);
        }
    }

    /// Starts that have waited their short while for recovery are told to
    /// try again. Nothing was decided for them and nothing was started.
    fn give_up_on_starts(&mut self) {
        let now = tokio::time::Instant::now();
        while self
            .waiting_starts
            .front()
            .is_some_and(|start| start.give_up_at <= now)
        {
            if let Some(start) = self.waiting_starts.pop_front() {
                tracing::info!(
                    workflow = %start.request.workflow,
                    recovering = self.recovering.len(),
                    "workflow start turned away while unfinished runs are still being read back"
                );
                let _ = start.reply.send(Err(DriverError::Busy));
            }
        }
    }

    // ---- stopping ----

    /// Whether this run starts nothing more: its journal says it was stopped,
    /// or the driver was asked to stop it and holds that until the journal
    /// does. Either way it is over once its last step is.
    fn is_stopping(&self, run: &RunId) -> bool {
        self.stops.contains_key(run) || self.known.get(run).is_some_and(|known| known.stopped)
    }

    /// Whether this run waits its turn, and everything it waits for was
    /// stopped.
    fn waits_only_for_stopped_runs(&self, run: &RunId) -> bool {
        let Some(waiting) = self.known.get(run).filter(|known| known.queued) else {
            return false;
        };
        let mut before = self
            .known
            .iter()
            .filter(|(other, known)| {
                *other != run
                    && known.is_a_run_of(&waiting.workflow)
                    && (!known.queued || (known.started_at, *other) < (waiting.started_at, run))
            })
            .peekable();
        before.peek().is_some() && before.all(|(other, _)| self.is_stopping(other))
    }

    /// Sends a stop to one run. When it was stopped already, the starts by
    /// hand that came after that stop and wait for it are stopped with it.
    fn stop_one(&mut self, run: RunId, by: &StoppedBy) -> Waiting {
        let again = self.is_stopping(&run);
        let goes = self
            .known
            .get(&run)
            .filter(|known| again && !known.queued && known.trial.is_none());
        let behind: Vec<RunId> = goes.map_or_else(Vec::new, |stopped| {
            self.known
                .iter()
                .filter(|(_, known)| {
                    known.queued && known.after_a_stop && known.is_a_run_of(&stopped.workflow)
                })
                .map(|(waits, _)| waits.clone())
                .collect()
        });
        std::iter::once(run)
            .chain(behind)
            .map(|run| {
                let (reply, done) = oneshot::channel();
                self.signal(run.clone(), Pending::stop(by.clone(), Some(reply)));
                (run, done)
            })
            .collect()
    }

    /// Sends a stop to every run in progress, or to those of one workflow:
    /// the runs this driver carries, and the ones the store lists beside
    /// them. A store that cannot list them does not keep the driver from
    /// stopping what it carries. Refused only when it can name no run at all.
    ///
    /// `begun_by` leaves out the runs this driver started after that moment.
    /// One it did not start was there before it.
    async fn stop_runs(
        &mut self,
        workflow: Option<&WorkflowId>,
        begun_by: Option<Timestamp>,
        by: &StoppedBy,
    ) -> Result<Waiting, WorkflowError> {
        let listed = self.shared.ports.store.runs_in_progress().await;
        let mut runs: BTreeMap<RunId, WorkflowId> = self.recovering.clone();
        runs.extend(
            self.known
                .iter()
                .map(|(run, known)| (run.clone(), known.workflow.clone())),
        );
        let fault = match listed {
            Ok(listed) => {
                runs.extend(listed);
                None
            }
            Err(error) => {
                tracing::warn!(%error, carried = runs.len(), "runs in progress could not be listed for a stop; the ones this Sovra carries are stopped");
                Some(error)
            }
        };
        let began_later = |run: &RunId| {
            begun_by.is_some_and(|at| {
                self.known
                    .get(run)
                    .is_some_and(|known| known.started_at > at)
            })
        };
        runs.retain(|run, of| {
            !control::is_marker(of)
                && workflow.is_none_or(|wanted| wanted == of)
                && !began_later(run)
        });
        if let Some(error) = fault.filter(|_| runs.is_empty()) {
            return Err(error);
        }
        let mut waiting = Vec::new();
        for (run, _) in runs {
            let (reply, done) = oneshot::channel();
            self.signal(run.clone(), Pending::stop(by.clone(), Some(reply)));
            waiting.push((run, done));
        }
        Ok(waiting)
    }

    /// What became of the history, as far as it concerns runs in progress.
    async fn heed(&mut self, note: HistoryNote) {
        match note {
            HistoryNote::Deleted(workflow) => {
                // Whoever deleted it stopped its runs with it. Where they were
                // is in the workflow's own record, and what these runs are
                // told goes with them as soon as they are over.
                let by = StoppedBy {
                    who: Who::Me,
                    from: ActedFrom::ThisComputer,
                };
                match self.stop_runs(Some(&workflow), None, &by).await {
                    // Each stop is kept until its run's journal has it.
                    Ok(stopped) => {
                        tracing::info!(%workflow, runs = stopped.len(), "the runs of a deleted workflow are stopped");
                    }
                    // Then this driver carries no run of it either.
                    Err(error) => {
                        tracing::warn!(%workflow, %error, "the runs of a deleted workflow could not be listed");
                    }
                }
            }
            HistoryNote::Forgotten(run) => {
                self.set_aside.remove(&run);
                // Its task may have read it before it went, and would now set
                // it aside.
                if self.active.contains_key(&run) {
                    self.forgotten.insert(run);
                }
            }
        }
    }

    async fn stop_everything(&mut self, by: StoppedBy) -> (Result<(), WorkflowError>, Waiting) {
        // In force at once, whatever the store says next. Its name is new
        // each time, so whoever lifts a stop lifts the one they were shown.
        let stop = mint_run_id().unwrap_or_else(|_| {
            // No other driver has this owner number, and no two stops of one
            // driver are made in the same millisecond by a person.
            RunId::new(format!(
                "stop-{}-{}",
                self.shared.owner,
                self.shared.now().0
            ))
        });
        self.stopped = Some(EveryStop {
            stop,
            by: by.clone(),
            readable: true,
        });
        self.shared
            .tell(Notice::EverythingStopped { stopped: true });
        tracing::warn!("every workflow stopped");
        // Written down before any run is stopped, so that a restart in the
        // middle of this finishes the job.
        let remembered = self.write_down_the_stop().await;
        // With no list and no run of its own the driver has nothing to stop,
        // and nothing it could start: everything stays stopped.
        let waiting = self.stop_runs(None, None, &by).await.unwrap_or_default();
        (remembered, waiting)
    }

    /// Writes down that everything is stopped. When the store does not take
    /// it, it is tried again later, under the same name, for as long as
    /// everything is stopped.
    async fn write_down_the_stop(&mut self) -> Result<(), WorkflowError> {
        self.unwritten = None;
        let Some(EveryStop { stop, by, .. }) = self.stopped.clone() else {
            return Ok(());
        };
        let store = Arc::clone(&self.shared.ports.store);
        let written = control::remember_stop(
            store.as_ref(),
            stop,
            self.shared.owner,
            self.shared.now(),
            by,
        )
        .await;
        if let Err(error) = &written {
            tracing::warn!(%error, "that everything is stopped could not be written down; trying again");
            let at = tokio::time::Instant::now() + self.shared.ports.settings.retry_nap;
            self.unwritten = Some(at);
        }
        written
    }

    async fn resume_everything(
        &mut self,
        stop: &RunId,
        by: &StoppedBy,
        damaged: Damaged,
    ) -> Result<(), DriverError> {
        let Some(in_force) = &self.stopped else {
            return Ok(());
        };
        if in_force.stop != *stop {
            return Err(DriverError::AnotherStop);
        }
        control::forget_stop(
            self.shared.ports.store.as_ref(),
            self.shared.owner,
            self.shared.now(),
            by,
            damaged,
        )
        .await?;
        self.stopped = None;
        self.unwritten = None;
        self.shared
            .tell(Notice::EverythingStopped { stopped: false });
        tracing::info!("workflows may run again");
        Ok(())
    }
}

/// Sleeps until `at`, or for ever when there is nothing to wait for.
pub(super) async fn sleep_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// A name for a new run that has never been used: 128 random bits.
fn mint_run_id() -> Result<RunId, WorkflowError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| {
        WorkflowError::Unavailable("this computer could not make a name for the run".to_owned())
    })?;
    Ok(RunId::new(format!(
        "run-{:032x}",
        u128::from_be_bytes(bytes)
    )))
}
