//! The task that carries one run forward.
//!
//! It asks the core what the run must do next, writes the entry that starts
//! each thing **before** it does it, and writes how it ended. It keeps the
//! run's state by applying each entry it writes, and never reads the journal
//! again unless the store says another writer got there first.
//!
//! The task lives only while the run has something to do. A run that waits for
//! a person, a time or its turn has no task: the task ends, and the journal and
//! its index in the store are all that is left.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sovra_core::Timestamp;
use sovra_core::workflows::{
    ActionCall, ActionName, ActionOutcome, Attempt, AttemptOutcome, Covered, Definition,
    DefinitionHash, Effect, FilesSeen, JournalEntry, KnownVersion, Outcome, RunEvent, RunId,
    RunIndex, RunState, StepId, StepPlanned, TriggerEventId, WaitOpened, WorkflowError, WorkflowId,
    next_in,
};
use tokio::sync::broadcast;

use super::copies::TrialCopies;
use super::gate::{never_made, refused_now};
use super::signals::{AnswerAsk, Mailbox, Pending, Said, StopAsk};
use super::timers::TimerBell;
use super::{DriverError, DriverPorts, Notice, RunChange, SetAsideWhy};

/// What every task of one driver shares.
pub(super) struct Shared {
    pub(super) ports: DriverPorts,
    /// This driver's owner number, written into every entry.
    pub(super) owner: u64,
    /// The actions the runner lists, read once.
    pub(super) offered: BTreeSet<ActionName>,
    pub(super) bell: Arc<TimerBell>,
    pub(super) notices: broadcast::Sender<Notice>,
    /// The working copies trial runs are run on.
    pub(super) copies: TrialCopies,
    /// The driver is about to stop: nothing further is begun, and a run goes
    /// on under the next driver from what it wrote down.
    pub(super) closing: AtomicBool,
}

impl Shared {
    pub(super) fn now(&self) -> Timestamp {
        self.ports.clock.now()
    }

    /// The version of `workflow` a run keeps to: the working copy a trial
    /// was handed, or a kept version.
    pub(super) async fn definition_of(
        &self,
        workflow: &WorkflowId,
        hash: DefinitionHash,
    ) -> Result<Option<Arc<Definition>>, WorkflowError> {
        if let Some(copy) = self.copies.get(workflow, hash) {
            return Ok(Some(copy));
        }
        self.ports.definitions.definition(workflow, hash).await
    }

    /// Tells whoever listens. Nobody listening is not a fault.
    pub(super) fn tell(&self, notice: Notice) {
        let _ = self.notices.send(notice);
    }
}

/// Where a task gets the run's state from.
pub(super) enum Seed {
    /// The run was started a moment ago and this is its state.
    Fresh(Box<RunState>),
    /// Read the journal from the store.
    Load,
}

/// Whether the run may start steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Turn {
    Go,
    /// It waits behind another run of its workflow: it may be stopped, and it
    /// may end because its time ran out, and nothing else.
    Held,
    /// An earlier Sovra left it. It goes on if it had already begun, and
    /// otherwise waits to be given its turn.
    Recover,
}

/// What the driver keeps about a run in progress: a few words, never a journal.
#[derive(Debug, Clone)]
pub(super) struct RunFacts {
    pub(super) workflow: WorkflowId,
    pub(super) trigger: Option<TriggerEventId>,
    pub(super) started_at: Timestamp,
    /// When the run's own time is over.
    pub(super) deadline: Timestamp,
    /// It was stopped, by a person or by a limit.
    pub(super) stopped: bool,
    /// For a trial run, the copy of the workflow it is run on. A trial is
    /// never counted as a run of its workflow and never waits its turn.
    pub(super) trial: Option<DefinitionHash>,
}

/// How a task ended.
pub(super) enum RunEnd {
    /// Nothing to do until a person answers, a time comes or its turn does.
    Waiting,
    /// The run is over.
    Ended,
    /// The run is left exactly as it is.
    SetAside { why: SetAsideWhy, reason: String },
    /// The store or the workflow could not be reached. The run is as the
    /// store has it, and is looked at again later.
    Faulted(WorkflowError),
}

impl RunEnd {
    /// What whoever asked for a stop is told when a task ended so and had
    /// not written the stop down.
    pub(super) fn why_not_stopped(&self) -> DriverError {
        match self {
            Self::Ended => DriverError::Workflow(WorkflowError::RunFinished),
            Self::SetAside { why, reason } => DriverError::SetAside {
                why: *why,
                reason: reason.clone(),
            },
            // There is no such run, so there is nothing to keep a stop for.
            Self::Faulted(error @ WorkflowError::NotFound(_)) => {
                DriverError::Workflow(error.clone())
            }
            // The driver has it, and gives it to the run's next task.
            Self::Faulted(_) | Self::Waiting => DriverError::StopNotSaved,
        }
    }
}

pub(super) struct RunExit {
    pub(super) run: RunId,
    pub(super) end: RunEnd,
    pub(super) facts: Option<RunFacts>,
    /// The run has not been given its turn, and started nothing.
    pub(super) held: bool,
    /// What arrived too late for this task to look at.
    pub(super) left: Pending,
    /// See [`Carrier::untold`].
    pub(super) untold: Option<u64>,
}

/// Why the task stops what it is doing.
enum Halt {
    /// The store says another writer wrote first, or a newer driver owns the
    /// run. Stop at once and read the run back.
    Contended,
    End(RunEnd),
}

impl Halt {
    fn fault(error: WorkflowError) -> Self {
        Self::End(RunEnd::Faulted(error))
    }

    /// What a caller waiting on this task is told.
    fn for_caller(&self) -> DriverError {
        match self {
            Self::Contended => DriverError::Workflow(WorkflowError::StaleOwner),
            Self::End(RunEnd::Faulted(error)) => DriverError::Workflow(error.clone()),
            Self::End(RunEnd::SetAside { why, reason }) => DriverError::SetAside {
                why: *why,
                reason: reason.clone(),
            },
            Self::End(RunEnd::Ended) => DriverError::Workflow(WorkflowError::RunFinished),
            Self::End(RunEnd::Waiting) => DriverError::Busy,
        }
    }
}

/// How many times a task reads the run back after the store turned an entry
/// away, before it leaves the run for later.
const TAKE_OVER_TRIES: u32 = 8;

const TAKEN_OVER: &str = "Another copy of Sovra has taken over this run.";
const STOPPED_BEFORE_THE_CALL: &str = "The run was stopped before this step was started.";
pub(super) const NO_DEFINITION: &str =
    "Sovra no longer has the version of the workflow this run started with.";

/// Carries `run` forward until it has nothing to do, and says how that ended.
pub(super) async fn carry(
    shared: Arc<Shared>,
    run: RunId,
    seed: Seed,
    turn: Turn,
    mail: Arc<Mailbox>,
    untold: Option<u64>,
) -> RunExit {
    let mut carrier = Carrier {
        shared,
        run: run.clone(),
        mail: Arc::clone(&mail),
        state: RunState::default(),
        definition: None,
        held: turn != Turn::Go,
        asked_runner: BTreeSet::new(),
        looked: None,
        facts: None,
        stop: None,
        untold,
    };
    let end = carrier.work(seed, turn).await;
    if let Some(stop) = carrier.stop.take() {
        stop.tell(&Err(end.why_not_stopped()));
    }
    let facts = carrier.facts();
    RunExit {
        run,
        end,
        facts,
        held: carrier.held,
        left: mail.close(),
        untold: carrier.untold,
    }
}

/// What came of having the files of a step looked at.
enum Look {
    Found(FilesSeen),
    /// The step is held to no file.
    NoFile,
    /// The run was stopped meanwhile.
    Stopped,
}

/// A look at the files of one step, for the question about it.
struct Looked {
    covers: Covered,
    files: FilesSeen,
}

struct Carrier {
    shared: Arc<Shared>,
    run: RunId,
    mail: Arc<Mailbox>,
    state: RunState,
    definition: Option<KnownVersion>,
    held: bool,
    /// Tries the runner was already asked about in this task, so that it is
    /// asked once and not in a loop.
    asked_runner: BTreeSet<(StepId, u32)>,
    /// What was found in the files of the step a question is about to be
    /// asked about, until that question is written.
    looked: Option<Looked>,
    /// What a journal that could not be folded still shows.
    facts: Option<RunFacts>,
    /// A stop that was asked for and is not in the journal yet. It is tried
    /// before anything else the run does, and again each time the run is
    /// read back, until the journal has it.
    stop: Option<StopAsk>,
    /// The number of an entry the store may have kept although it called it a
    /// fault, and that nobody has been told of. Once the run can be read
    /// again it is told, if it is there.
    untold: Option<u64>,
}

impl Carrier {
    fn facts(&self) -> Option<RunFacts> {
        let state = &self.state;
        match (state.workflow(), state.started_at(), state.deadline()) {
            (Some(workflow), Some(started_at), Some(deadline)) => Some(RunFacts {
                workflow: workflow.clone(),
                trigger: state.trigger().cloned(),
                started_at,
                deadline,
                stopped: state.stopped().is_some(),
                trial: state.definition_hash().filter(|_| state.is_trial()),
            }),
            _ => self.facts.clone(),
        }
    }

    async fn work(&mut self, seed: Seed, turn: Turn) -> RunEnd {
        let mut seed = Some(seed);
        for _ in 0..TAKE_OVER_TRIES {
            let seed = seed.take().unwrap_or(Seed::Load);
            let gone = match self.open(seed, turn).await {
                Ok(()) => self.drive().await,
                Err(halt) => Err(halt),
            };
            match gone {
                Ok(end) | Err(Halt::End(end)) => return end,
                // Read the run back and see who owns it now.
                Err(Halt::Contended) => {
                    tracing::info!(run = %self.run, owner = self.shared.owner, "workflow run was written by another driver; reading it back");
                }
            }
        }
        RunEnd::Faulted(WorkflowError::Unavailable(
            "this run kept being written by another copy of Sovra".to_owned(),
        ))
    }

    /// Gets the run's state, takes the run over when an earlier driver left
    /// it, and finds its workflow.
    async fn open(&mut self, seed: Seed, turn: Turn) -> Result<(), Halt> {
        let begun = match seed {
            Seed::Fresh(state) => {
                self.state = *state;
                false
            }
            Seed::Load => {
                let stored = self
                    .shared
                    .ports
                    .store
                    .load(&self.run)
                    .await
                    .map_err(Halt::fault)?;
                // Whatever the journal still shows, for the list of runs set
                // aside, should it not fold.
                self.facts = stored.entries.first().and_then(|first| match &first.event {
                    RunEvent::Started {
                        workflow,
                        trigger,
                        definition,
                        trial,
                        ..
                    } => Some(RunFacts {
                        workflow: workflow.clone(),
                        trigger: Some(trigger.clone()),
                        started_at: first.at,
                        deadline: Timestamp(i64::MAX),
                        stopped: false,
                        trial: trial.as_ref().map(|_| *definition),
                    }),
                    RunEvent::Resumed
                    | RunEvent::Would(_)
                    | RunEvent::WaitCutShort { .. }
                    | RunEvent::StepPlanned(_)
                    | RunEvent::StepFinished { .. }
                    | RunEvent::StepFailed { .. }
                    | RunEvent::OutcomeUnknown { .. }
                    | RunEvent::RefusedByGate { .. }
                    | RunEvent::WaitOpened(_)
                    | RunEvent::WaitAnswered { .. }
                    | RunEvent::WaitExpired { .. }
                    | RunEvent::TimerSet(_)
                    | RunEvent::TimerFired { .. }
                    | RunEvent::UndoStarted(_)
                    | RunEvent::UndoFinished { .. }
                    | RunEvent::UndoFailed { .. }
                    | RunEvent::LimitReached { .. }
                    | RunEvent::Stopped { .. }
                    | RunEvent::Finished { .. } => None,
                });
                let begun = stored.entries.iter().any(|entry| has_begun(&entry.event));
                // A journal with a gap, a changed entry or a cut-short end is
                // never carried on, and never written to.
                self.state = stored.state().map_err(|damage| {
                    tracing::warn!(run = %self.run, entries = stored.entries.len(), "workflow run has a damaged journal and is set aside");
                    Halt::End(RunEnd::SetAside {
                        why: SetAsideWhy::Damaged,
                        reason: sentence(&damage.to_string()),
                    })
                })?;
                if self
                    .untold
                    .take()
                    .is_some_and(|seq| seq < self.state.position())
                {
                    self.tell(self.stands());
                }
                begun
            }
        };
        self.held = match turn {
            Turn::Go => false,
            Turn::Held => true,
            Turn::Recover => !begun,
        };
        // A trial is no run of its workflow: it never waits behind one.
        if self.state.is_trial() {
            self.held = false;
        }
        if !self.state.is_in_progress() {
            return Err(Halt::End(RunEnd::Ended));
        }
        match self.state.owner().cmp(&self.shared.owner) {
            std::cmp::Ordering::Less => {
                // Every try the earlier driver left open is now known to be
                // interrupted, and that driver can no longer write.
                self.write(RunEvent::Resumed).await?;
            }
            std::cmp::Ordering::Equal => {}
            std::cmp::Ordering::Greater => {
                return Err(Halt::End(RunEnd::SetAside {
                    why: SetAsideWhy::TakenOver,
                    reason: TAKEN_OVER.to_owned(),
                }));
            }
        }
        let (Some(workflow), Some(hash)) = (self.state.workflow(), self.state.definition_hash())
        else {
            return Err(Halt::fault(WorkflowError::NotStarted));
        };
        self.definition = self
            .shared
            .definition_of(workflow, hash)
            .await
            .map_err(Halt::fault)?
            .map(KnownVersion::of);
        Ok(())
    }

    /// The loop: what arrived for the run, then what the core says is next.
    async fn drive(&mut self) -> Result<RunEnd, Halt> {
        // What could not be cleared away before may be now. A try nobody can
        // vouch for is asked about first, below: that clears up as well, and
        // says what was there.
        self.clear_away(|attempt| matches!(attempt.outcome, Some(AttemptOutcome::Failed { .. })))
            .await;
        loop {
            self.take_mail().await?;
            if !self.state.is_in_progress() {
                return Ok(RunEnd::Ended);
            }
            if self.shared.closing.load(Ordering::SeqCst) {
                return Ok(RunEnd::Waiting);
            }
            let now = self.shared.now();
            let stopped = self.state.stopped().is_some();
            let over = self
                .state
                .deadline()
                .is_some_and(|deadline| now >= deadline);
            if self.held && !stopped && !over {
                return Ok(RunEnd::Waiting);
            }
            let Some(version) = self.definition.clone() else {
                return self.without_its_workflow().await;
            };
            if self.settle_a_lost_try().await? {
                continue;
            }
            let effects = next_in(&self.state, &version, now).map_err(Halt::fault)?;
            if effects.is_empty() {
                if self.mail.has_any() {
                    continue;
                }
                return Ok(RunEnd::Waiting);
            }
            // A run that has not been given its turn only ever ends.
            if self.held && effects.iter().any(starts_something) {
                return Ok(RunEnd::Waiting);
            }
            for effect in effects {
                // A stop or an answer that has arrived comes before the next
                // thing the run starts.
                if self.mail.has_any() || self.shared.closing.load(Ordering::SeqCst) {
                    break;
                }
                self.perform(effect).await?;
            }
        }
    }

    /// A run whose version of the workflow is gone can still be stopped. A
    /// real run can do nothing else, and is set aside. A trial is ended: it
    /// was run on a copy only this Sovra held, it changed nothing, and it can
    /// be tried again.
    async fn without_its_workflow(&mut self) -> Result<RunEnd, Halt> {
        let outcome = match self.state.stopped().cloned() {
            // What the core says for a stopped run with nothing running.
            Some(why) => Outcome::Stopped { why },
            None if self.state.is_trial() => {
                tracing::info!(run = %self.run, "workflow trial ended: the copy it was run on is gone");
                Outcome::WorkflowGone
            }
            None => {
                return Err(Halt::End(RunEnd::SetAside {
                    why: SetAsideWhy::NoDefinition,
                    reason: NO_DEFINITION.to_owned(),
                }));
            }
        };
        self.clear_away(|_| true).await;
        // A trial ends as a trial and a real run as what it is.
        let end = self.state.ending(outcome);
        if self.write_if_it_fits(end).await? {
            Ok(RunEnd::Ended)
        } else {
            // A step is still written down as running under this driver's
            // own number. It is given up on at its deadline, and the run is
            // looked at again then.
            Ok(RunEnd::Waiting)
        }
    }

    async fn perform(&mut self, effect: Effect) -> Result<(), Halt> {
        match effect {
            Effect::RunStep { planned } => {
                // What arrived is looked at first, and the step worked out
                // again from it.
                if !self
                    .clear_away(|attempt| attempt.planned.step == planned.step)
                    .await
                {
                    return Ok(());
                }
                self.run_step(planned).await
            }
            Effect::OpenWait { wait } => self.ask(wait).await,
            // Each of these is one entry and nothing else: a wait is kept by
            // the store's index, not by this task.
            //
            // The core asks for no undo today: `Effect` has no such case.
            // When it gains one, this match stops compiling here.
            //
            // What a step of a trial would do is one entry too. Nothing is
            // asked of a gate or a runner for it: nothing is carried out.
            Effect::WouldDo { .. }
            | Effect::GiveUpWaiting { .. }
            | Effect::SetTimer { .. }
            | Effect::FireTimer { .. }
            | Effect::ExpireWait { .. }
            | Effect::ReachLimit { .. } => self.write(effect.event()).await,
            Effect::Finish { .. } => {
                if !self.clear_away(|_| true).await {
                    return Ok(());
                }
                self.write(effect.event()).await
            }
        }
    }

    /// Has the runner clear away what the tries among `these` left of Sovra's
    /// own, of all that did not finish. It is given a short time and no
    /// longer, so nothing waits for a disk that does not answer. False when
    /// something arrived for the run meanwhile, which comes first.
    async fn clear_away(&self, these: impl Fn(&Attempt) -> bool) -> bool {
        // Nothing is written anywhere for a trial.
        if self.state.is_trial() {
            return true;
        }
        let calls: Vec<ActionCall> = self
            .state
            .unfinished_tries()
            .filter(|attempt| these(attempt))
            .filter_map(|attempt| ActionCall::for_step(&self.state, &attempt.planned).ok())
            .collect();
        if calls.is_empty() {
            return true;
        }
        let runner = Arc::clone(&self.shared.ports.runner);
        let clearing = async {
            for call in &calls {
                runner.clear_away(call).await;
            }
        };
        tokio::select! {
            cleared = tokio::time::timeout(self.shared.ports.settings.settle_wait, clearing) => {
                if cleared.is_err() {
                    tracing::info!(run = %self.run, "clearing up after a workflow step took too long");
                }
                true
            }
            () = self.mail.arrived() => false,
        }
    }

    /// Asks a question: writes it down, and whoever reads the journal shows
    /// it.
    ///
    /// A question about a step that works on a file is asked once the file
    /// has been looked at, so a yes is a yes to what is in it. The look is
    /// taken first and the question then worked out afresh by the loop: the
    /// person has the whole of the question's time however long the look
    /// took, and a run that was stopped meanwhile asks nothing.
    async fn ask(&mut self, wait: WaitOpened) -> Result<(), Halt> {
        let Some(covers) = self.state.to_look_at(&wait).cloned() else {
            return self.write(RunEvent::WaitOpened(wait)).await;
        };
        if let Some(looked) = self.looked.take_if(|looked| looked.covers == covers) {
            let wait = self
                .state
                .with_files(wait, looked.files)
                .map_err(Halt::fault)?;
            return self.write(RunEvent::WaitOpened(wait)).await;
        }
        let look = self.look_at(&covers).await?;
        match look {
            Look::Found(files) => {
                self.looked = Some(Looked { covers, files });
                Ok(())
            }
            Look::NoFile => self.write(RunEvent::WaitOpened(wait)).await,
            Look::Stopped => Ok(()),
        }
    }

    /// Has the runner look at the files of the step `covers`, for no longer
    /// than the step itself would have: what cannot be read in that time
    /// cannot be copied or moved in it either.
    async fn look_at(&mut self, covers: &Covered) -> Result<Look, Halt> {
        let step_time = self
            .definition
            .as_ref()
            .map_or(0, |version| version.definition().limits.step_time_ms);
        let mut over = self
            .shared
            .now()
            .0
            .saturating_add(i64::try_from(step_time).unwrap_or(i64::MAX));
        // Nothing is asked once the run's own time is over.
        if let Some(run_over) = self.state.deadline() {
            over = over.min(run_over.0);
        }
        let over = Timestamp(over);
        let runner = Arc::clone(&self.shared.ports.runner);
        let longest = self.shared.ports.settings.longest_nap;
        let looking = runner.look_at(covers, over);
        tokio::pin!(looking);
        loop {
            let nap = until(self.shared.now(), over).min(longest);
            tokio::select! {
                found = &mut looking => {
                    return Ok(found.map_or(Look::NoFile, Look::Found));
                }
                // A stop does not wait for a disk.
                () = self.mail.arrived() => {
                    self.take_mail().await?;
                    if self.state.stopped().is_some() {
                        return Ok(Look::Stopped);
                    }
                }
                () = tokio::time::sleep(nap) => {}
            }
            if self.shared.now() >= over {
                tracing::info!(run = %self.run, step = %covers.step, "the files of a workflow step could not be looked at in time");
                return Ok(Look::Found(FilesSeen::NOT_READ));
            }
        }
    }

    /// Why the call of the step that was just planned is not made, when it is
    /// not. The list of actions is read here, for this one call.
    fn refusal(&self, call: &ActionCall, planned: &StepPlanned) -> Option<String> {
        refused_now(
            call,
            self.definition.as_ref().map(KnownVersion::definition),
            &planned.step,
            planned.approved_by.is_some(),
            &self.shared.offered,
            &self.shared.ports.catalogue.now(),
        )
    }

    /// One try of a step: written down, then asked about, then carried out,
    /// then written down again.
    async fn run_step(&mut self, planned: StepPlanned) -> Result<(), Halt> {
        self.write(RunEvent::StepPlanned(planned.clone())).await?;
        // A stop that arrived while that was written comes before the call.
        if self.mail.has_any() {
            self.take_mail().await?;
        }
        if self.state.stopped().is_some() {
            return self
                .write(RunEvent::failed(&planned, STOPPED_BEFORE_THE_CALL))
                .await;
        }
        let definition = self.definition.as_ref().map(KnownVersion::definition);
        let call = ActionCall::for_step(&self.state, &planned)
            .map_err(Halt::fault)?
            .with_what_was_said(&self.state, definition, &planned.step);
        if let Some(reason) = self.refusal(&call, &planned) {
            tracing::info!(run = %self.run, step = %planned.step, attempt = planned.attempt, trial = call.trial, "workflow step refused before any runner was called");
            return self
                .write(RunEvent::refused_by_gate(&planned, reason))
                .await;
        }
        let runner = Arc::clone(&self.shared.ports.runner);
        let longest = self.shared.ports.settings.longest_nap;
        let answer = {
            let action = runner.carry_out(&call);
            tokio::pin!(action);
            loop {
                // The deadline is on the journal's clock. The sleep is only a
                // reason to look at that clock again; the timer rings too.
                let nap = until(self.shared.now(), planned.deadline).min(longest);
                tokio::select! {
                    // The call first: a runner is never told to give up one it has
                    // not begun, and an answer that is there is taken before a stop.
                    biased;
                    outcome = &mut action => break Some(outcome),
                    () = self.mail.arrived() => {
                        self.take_mail().await?;
                        if self.state.stopped().is_some() {
                            runner.give_up(&call);
                        }
                    }
                    () = tokio::time::sleep(nap) => {}
                }
                if self.shared.now() >= planned.deadline {
                    break None;
                }
            }
        };
        let Some(outcome) = answer else {
            // Past the deadline the driver stops waiting. The action's future
            // is dropped here, and what the core then says (no answer came)
            // is what the loop writes next.
            tracing::info!(run = %self.run, step = %planned.step, attempt = planned.attempt, "workflow step did not answer by its deadline");
            return Ok(());
        };
        let outcome = self.checked(&planned.action, outcome);
        self.write(outcome.event(&planned)).await
    }

    /// A result is checked before it is written: the journal refuses one that
    /// is too large, and a later step relies on its shape. A result that fails
    /// is "cannot tell", never "did not happen": the action was called.
    fn checked(&self, action: &ActionName, outcome: ActionOutcome) -> ActionOutcome {
        match outcome {
            ActionOutcome::Happened { result } => {
                match self.shared.ports.catalogue.now().get(action) {
                    Some(spec) => ActionOutcome::happened(spec, result),
                    None if result.check_size().is_ok() => ActionOutcome::Happened { result },
                    None => ActionOutcome::CannotTell {
                        reason: "This step was carried out, and what it gave back is too large \
                                 for Sovra to keep."
                            .to_owned(),
                    },
                }
            }
            ActionOutcome::DidNotHappen { .. } | ActionOutcome::CannotTell { .. } => outcome,
        }
    }

    /// The latest try of a step that nobody can vouch for, is not safe to
    /// repeat, and that no person has decided about.
    fn lost_try(&self) -> Option<StepPlanned> {
        self.state.cannot_tell().into_iter().find_map(|step| {
            let last = self.state.attempts(step).last()?;
            let lost = match &last.outcome {
                // An earlier driver planned it and never wrote how it ended.
                None => last.owner < self.state.owner(),
                Some(AttemptOutcome::Unknown { .. }) => true,
                Some(
                    AttemptOutcome::Finished { .. }
                    | AttemptOutcome::Failed { .. }
                    | AttemptOutcome::Refused { .. },
                ) => false,
            };
            lost.then(|| last.planned.clone())
        })
    }

    /// Before a person is asked whether a step happened, the runner is: it
    /// may keep a record of the keys it has seen. When it cannot tell either,
    /// what it found is written down for a try nothing is written about, so
    /// the question can say it. True when something was written.
    async fn settle_a_lost_try(&mut self) -> Result<bool, Halt> {
        let Some(planned) = self.lost_try() else {
            return Ok(false);
        };
        if !self
            .asked_runner
            .insert((planned.step.clone(), planned.attempt))
        {
            return Ok(false);
        }
        let call = ActionCall::for_step(&self.state, &planned).map_err(Halt::fault)?;
        if let Some(reason) = never_made(&call, &self.shared.offered) {
            // The driver refuses this call before any runner hears of it, so
            // a try that was cut off at that point certainly did not happen.
            return self
                .write_if_it_fits(RunEvent::refused_by_gate(&planned, reason))
                .await;
        }
        let runner = Arc::clone(&self.shared.ports.runner);
        let wait = self.shared.ports.settings.settle_wait;
        let outcome = tokio::select! {
            outcome = tokio::time::timeout(wait, runner.already_happened(&call)) => outcome.ok(),
            // A stop or an answer does not wait for a runner.
            () = self.mail.arrived() => None,
        };
        let Some(outcome) = outcome else {
            return Ok(false);
        };
        match self.checked(&planned.action, outcome) {
            unsure @ ActionOutcome::CannotTell { .. } => {
                let nothing_written = self
                    .state
                    .attempts(&planned.step)
                    .last()
                    .is_some_and(|last| last.outcome.is_none());
                if nothing_written {
                    self.write_if_it_fits(unsure.event(&planned)).await
                } else {
                    Ok(false)
                }
            }
            settled @ (ActionOutcome::Happened { .. } | ActionOutcome::DidNotHappen { .. }) => {
                tracing::info!(run = %self.run, step = %planned.step, attempt = planned.attempt, "workflow runner settled a try nobody could vouch for");
                self.write_if_it_fits(settled.event(&planned)).await
            }
        }
    }

    /// Looks at what arrived: a stop first, then answers.
    async fn take_mail(&mut self) -> Result<(), Halt> {
        let Pending {
            stop,
            wake: _,
            mut answers,
        } = self.mail.take();
        if let Some(asked) = stop {
            match &mut self.stop {
                None => self.stop = Some(asked),
                Some(held) => held.replies.extend(asked.replies),
            }
        }
        if let Err(halt) = self.write_the_stop().await {
            refuse(answers, &halt.for_caller());
            return Err(halt);
        }
        while let Some(ask) = answers.pop_front() {
            let AnswerAsk { wait, said, reply } = ask;
            if self.definition.is_none() {
                // Nothing could follow the answer, so it is not used up.
                let _ = reply.send(Err(DriverError::UnknownWorkflow));
                continue;
            }
            let event = match said {
                Said::Answer {
                    by,
                    from,
                    answer,
                    content,
                } => RunEvent::WaitAnswered {
                    wait,
                    by,
                    from,
                    answer,
                    content,
                },
                // The core gives this entry to a trial only: a real run
                // gives every question its full time.
                Said::FinishNow => match self.state.cut_short(&wait) {
                    Ok(event) => event,
                    Err(why) => {
                        let _ = reply.send(Err(DriverError::Workflow(why)));
                        continue;
                    }
                },
            };
            let entry = self
                .state
                .entry(self.shared.owner, self.shared.now(), event);
            // The core decides whether this answer counts: the right
            // question, the right person, in time, and once. A refused answer
            // is not written, and nothing runs because of it.
            if let Err(why) = self.state.check(&entry) {
                tracing::info!(run = %self.run, entries = self.state.position(), "workflow answer refused");
                let _ = reply.send(Err(DriverError::Workflow(why)));
                continue;
            }
            match self.write_entry(entry).await {
                Ok(()) => {
                    let _ = reply.send(Ok(()));
                }
                Err(halt) => {
                    let why = halt.for_caller();
                    let _ = reply.send(Err(why.clone()));
                    refuse(answers, &why);
                    return Err(halt);
                }
            }
        }
        Ok(())
    }

    /// Writes down the stop that was asked for, when there is one, and tells
    /// whoever asked. One the store does not take is kept: whoever asked
    /// hears so when this task ends, and the run's next task has it again.
    async fn write_the_stop(&mut self) -> Result<(), Halt> {
        let Some(asked) = &self.stop else {
            return Ok(());
        };
        let done = if !self.state.is_in_progress() {
            Err(DriverError::Workflow(WorkflowError::RunFinished))
        } else if self.state.stopped().is_some() {
            // Already stopped: a second stop has nothing to add.
            Ok(())
        } else {
            let event = RunEvent::Stopped {
                by: asked.by.who.clone(),
                from: asked.by.from.clone(),
            };
            self.write(event).await?;
            Ok(())
        };
        if let Some(asked) = self.stop.take() {
            asked.tell(&done);
        }
        Ok(())
    }

    /// Writes `event` unless the fold would refuse it. True when it was
    /// written.
    async fn write_if_it_fits(&mut self, event: RunEvent) -> Result<bool, Halt> {
        let entry = self
            .state
            .entry(self.shared.owner, self.shared.now(), event);
        if let Err(why) = self.state.check(&entry) {
            tracing::debug!(run = %self.run, kind = kind_of(&entry.event), %why, "workflow entry does not fit and is not written");
            return Ok(false);
        }
        self.write_entry(entry).await.map(|()| true)
    }

    async fn write(&mut self, event: RunEvent) -> Result<(), Halt> {
        let entry = self
            .state
            .entry(self.shared.owner, self.shared.now(), event);
        self.write_entry(entry).await
    }

    /// Appends `entry` at the head of the journal and takes it into the
    /// state. The entry is on disk when this returns `Ok`.
    async fn write_entry(&mut self, entry: JournalEntry) -> Result<(), Halt> {
        let kind = kind_of(&entry.event);
        if let Err(why) = self.state.apply(&entry) {
            // The driver built an entry the fold refuses. The state has
            // counted it and the store will not hold it, so this task ends
            // and the run is read back from the store later.
            tracing::error!(run = %self.run, kind, %why, "workflow driver built an entry the journal refuses");
            return Err(Halt::fault(why));
        }
        let index = RunIndex::of(&self.state);
        let what = match &entry.event {
            RunEvent::WaitOpened(_) => RunChange::NeedsYou,
            RunEvent::Finished { .. } => RunChange::Ended,
            RunEvent::Started { .. }
            | RunEvent::Resumed
            | RunEvent::StepPlanned(_)
            | RunEvent::StepFinished { .. }
            | RunEvent::StepFailed { .. }
            | RunEvent::OutcomeUnknown { .. }
            | RunEvent::RefusedByGate { .. }
            | RunEvent::WaitAnswered { .. }
            | RunEvent::WaitExpired { .. }
            | RunEvent::TimerSet(_)
            | RunEvent::TimerFired { .. }
            | RunEvent::UndoStarted(_)
            | RunEvent::UndoFinished { .. }
            | RunEvent::UndoFailed { .. }
            | RunEvent::LimitReached { .. }
            | RunEvent::Would(_)
            | RunEvent::WaitCutShort { .. }
            | RunEvent::Stopped { .. } => RunChange::Entry,
        };
        let seq = entry.seq;
        self.untold = Some(seq);
        self.save(entry, index).await?;
        self.untold = None;
        tracing::debug!(run = %self.run, seq, kind, owner = self.shared.owner, "workflow entry written");
        self.tell(what);
        Ok(())
    }

    /// Lets the timer know what the run waits for now, and says to whoever
    /// listens that its journal has grown.
    fn tell(&self, what: RunChange) {
        let timers = RunIndex::of(&self.state).timers;
        if let Some(due) = timers.iter().map(|(_, due)| *due).min() {
            self.shared.bell.waits_for(due);
        }
        if let Some(workflow) = self.state.workflow() {
            self.shared.tell(Notice::Run {
                run: self.run.clone(),
                workflow: workflow.clone(),
                entries: self.state.position(),
                what,
            });
        }
    }

    /// Where the run stands, for whoever was not told how it got there.
    fn stands(&self) -> RunChange {
        if !self.state.is_in_progress() {
            RunChange::Ended
        } else if self.state.open_waits().is_empty() {
            RunChange::Entry
        } else {
            RunChange::NeedsYou
        }
    }

    /// Hands the entry to the store. A store that fails without saying
    /// whether the entry was written is asked where the journal ends.
    async fn save(&mut self, entry: JournalEntry, index: RunIndex) -> Result<(), Halt> {
        let settings = self.shared.ports.settings;
        let store = Arc::clone(&self.shared.ports.store);
        let mut tries = 0;
        loop {
            let error = match store.append(&self.run, entry.clone(), index.clone()).await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            if is_contention(&error) {
                return Err(Halt::Contended);
            }
            tries += 1;
            tracing::warn!(run = %self.run, seq = entry.seq, tries, %error, "workflow entry could not be saved");
            if tries > settings.save_tries {
                return Err(Halt::fault(error));
            }
            tokio::time::sleep(settings.save_pause).await;
            // The write may have reached the disk before the error did.
            if let Ok(stored) = store.load(&self.run).await {
                if stored.head == self.state.journal_head() {
                    return Ok(());
                }
                if stored.head.count != entry.seq || stored.head.last != entry.prev {
                    return Err(Halt::Contended);
                }
            }
        }
    }
}

fn refuse(answers: std::collections::VecDeque<AnswerAsk>, why: &DriverError) {
    for ask in answers {
        let _ = ask.reply.send(Err(why.clone()));
    }
}

/// Whether the store turned an entry away because another writer was there
/// first, or a newer driver owns the run.
fn is_contention(error: &WorkflowError) -> bool {
    matches!(
        error,
        WorkflowError::Conflict { .. } | WorkflowError::StaleOwner
    )
}

/// Whether this entry shows the run got past its start.
fn has_begun(event: &RunEvent) -> bool {
    match event {
        RunEvent::Started { .. } | RunEvent::Resumed => false,
        RunEvent::StepPlanned(_)
        | RunEvent::StepFinished { .. }
        | RunEvent::StepFailed { .. }
        | RunEvent::OutcomeUnknown { .. }
        | RunEvent::RefusedByGate { .. }
        | RunEvent::WaitOpened(_)
        | RunEvent::WaitAnswered { .. }
        | RunEvent::WaitExpired { .. }
        | RunEvent::TimerSet(_)
        | RunEvent::TimerFired { .. }
        | RunEvent::UndoStarted(_)
        | RunEvent::UndoFinished { .. }
        | RunEvent::UndoFailed { .. }
        | RunEvent::LimitReached { .. }
        | RunEvent::Would(_)
        | RunEvent::WaitCutShort { .. }
        | RunEvent::Stopped { .. }
        | RunEvent::Finished { .. } => true,
    }
}

/// Whether an effect starts anything, as opposed to only ending the run.
fn starts_something(effect: &Effect) -> bool {
    match effect {
        Effect::ReachLimit { .. } | Effect::Finish { .. } => false,
        Effect::RunStep { .. }
        | Effect::GiveUpWaiting { .. }
        | Effect::OpenWait { .. }
        | Effect::SetTimer { .. }
        | Effect::FireTimer { .. }
        | Effect::WouldDo { .. }
        | Effect::ExpireWait { .. } => true,
    }
}

/// The kind of an entry, for the log. Never what the entry holds.
fn kind_of(event: &RunEvent) -> &'static str {
    match event {
        RunEvent::Started { .. } => "started",
        RunEvent::Resumed => "resumed",
        RunEvent::StepPlanned(_) => "step_planned",
        RunEvent::StepFinished { .. } => "step_finished",
        RunEvent::StepFailed { .. } => "step_failed",
        RunEvent::OutcomeUnknown { .. } => "outcome_unknown",
        RunEvent::RefusedByGate { .. } => "refused_by_gate",
        RunEvent::WaitOpened(_) => "wait_opened",
        RunEvent::WaitAnswered { .. } => "wait_answered",
        RunEvent::WaitExpired { .. } => "wait_expired",
        RunEvent::TimerSet(_) => "timer_set",
        RunEvent::TimerFired { .. } => "timer_fired",
        RunEvent::UndoStarted(_) => "undo_started",
        RunEvent::UndoFinished { .. } => "undo_finished",
        RunEvent::UndoFailed { .. } => "undo_failed",
        RunEvent::LimitReached { .. } => "limit_reached",
        RunEvent::Stopped { .. } => "stopped",
        RunEvent::Would(_) => "would",
        RunEvent::WaitCutShort { .. } => "wait_cut_short",
        RunEvent::Finished { .. } => "finished",
    }
}

/// `to - from` as a sleep, never negative.
fn until(from: Timestamp, to: Timestamp) -> Duration {
    Duration::from_millis(u64::try_from(to.0.saturating_sub(from.0)).unwrap_or(0))
}

/// The core's refusals start with a small letter, for use inside a sentence.
/// Standing alone, one starts with a capital and ends with a full stop.
pub(super) fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    let Some(first) = letters.next() else {
        return String::new();
    };
    let mut text: String = first.to_uppercase().chain(letters).collect();
    if !text.ends_with('.') {
        text.push('.');
    }
    text
}
