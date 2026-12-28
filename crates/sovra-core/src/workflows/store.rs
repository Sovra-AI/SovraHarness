//! The storage port a workflow driver appends to.
//!
//! The journal is the only record of a run. Everything else a store keeps is an
//! index worked out from it by [`RunIndex::of`], so that finding the runs to
//! resume, the questions that are open and the moments a run must be looked at
//! again never means reading every journal. An adapter writes an entry, the
//! journal's head and the index in one transaction and decides nothing.

use std::cmp::Ordering;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::WorkflowError;
use super::definition::WorkflowId;
use super::run::{
    JournalEntry, JournalHead, Outcome, RunId, RunState, RunStatus, StartedBy, StopReason,
    TimerRef, TriggerEventId, WaitOpened, cut_to, load,
};
use crate::Timestamp;

/// The most runs one page of a workflow's history holds. A store hands back
/// no more than this however many it is asked for.
pub const MAX_RUNS_LISTED: usize = 100;

/// The longest sentence a run's index keeps about how the run ended, in
/// bytes. A longer one is cut here and ends in "…".
pub const MAX_LISTED_WORDS_BYTES: usize = 300;

/// Where a run in progress stands, as a list of runs shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunProgress {
    Running,
    /// An **Ask me first** is waiting for its answer.
    WaitingForAnswer,
    /// A **Wait** step is waiting for its time.
    WaitingForTime,
    /// A step went wrong, and the run is parked until a person decides.
    NeedsPerson,
    /// It was stopped, by a person or by a limit, and is winding up.
    Stopping,
}

impl RunProgress {
    /// Whether the run says more of itself than [`RunSummary::words`]: which
    /// moment it waits for, whether its step is known to have failed, who
    /// stopped it. Only the run read back has that.
    pub const fn run_says_more(self) -> bool {
        match self {
            Self::Running | Self::WaitingForAnswer => false,
            Self::WaitingForTime | Self::NeedsPerson | Self::Stopping => true,
        }
    }
}

/// How a run ended, as a list of runs shows it: a word a screen can pick an
/// icon by. The sentence beside it says the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunEnding {
    /// Every step that should run has run. For a trial: it was shown to its
    /// end, and nothing in it would stop a real run.
    Done,
    /// A **Stop** step ended it, as the workflow says.
    SaidStop,
    /// A person stopped it.
    Stopped,
    /// It reached one of its limits.
    ReachedLimit,
    /// A person answered no.
    SaidNo,
    NobodyAnswered,
    /// A step was not allowed.
    NotAllowed,
    /// A step could not be done.
    Failed,
    /// Only a trial: it was shown to its end, and a real run would stop at
    /// one of its steps.
    WouldNotWork,
    /// Sovra no longer has the version of the workflow it keeps to. No step
    /// is at fault.
    WorkflowGone,
}

impl RunEnding {
    pub fn of(outcome: &Outcome) -> Self {
        // Also the form an earlier Sovra wrote it in.
        if outcome.is_workflow_gone() {
            return Self::WorkflowGone;
        }
        match outcome {
            Outcome::Done => Self::Done,
            Outcome::StoppedByStep { .. } => Self::SaidStop,
            Outcome::Stopped { why } => match why {
                StopReason::ByPerson { .. } => Self::Stopped,
                StopReason::Limit { .. } => Self::ReachedLimit,
            },
            Outcome::Refused { .. } => Self::SaidNo,
            Outcome::NobodyAnswered { .. } => Self::NobodyAnswered,
            Outcome::RefusedByGate { .. } => Self::NotAllowed,
            Outcome::Failed { .. } => Self::Failed,
            Outcome::WorkflowGone => Self::WorkflowGone,
            Outcome::Trial { end, would_stop_at } => {
                let ending = Self::of(end);
                let shown_to_its_end = matches!(ending, Self::Done | Self::SaidStop);
                if shown_to_its_end && *would_stop_at > 0 {
                    Self::WouldNotWork
                } else {
                    ending
                }
            }
        }
    }
}

/// What a list of runs says about one run, short enough to keep in its index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunSummary {
    /// Nothing started it: its journal has no first entry that fits.
    NotStarted,
    InProgress {
        status: RunProgress,
    },
    Ended {
        outcome: RunEnding,
        /// The core's own sentence for how it ended ([`RunState::ending_words`]),
        /// cut to [`MAX_LISTED_WORDS_BYTES`].
        words: String,
    },
    /// Part of its history is missing or was changed.
    Damaged,
}

impl RunSummary {
    pub fn of(state: &RunState) -> Self {
        let status = match state.status() {
            RunStatus::NotStarted => return Self::NotStarted,
            RunStatus::Damaged => return Self::Damaged,
            RunStatus::Finished { outcome } => {
                return Self::Ended {
                    outcome: RunEnding::of(&outcome),
                    words: cut_to(
                        state.ending_words().unwrap_or_else(|| outcome.words()),
                        MAX_LISTED_WORDS_BYTES,
                    ),
                };
            }
            RunStatus::Running => RunProgress::Running,
            RunStatus::WaitingForAnswer { .. } => RunProgress::WaitingForAnswer,
            RunStatus::WaitingForTime { .. } => RunProgress::WaitingForTime,
            RunStatus::NeedsPerson { .. } => RunProgress::NeedsPerson,
            RunStatus::Stopping { .. } => RunProgress::Stopping,
        };
        Self::InProgress { status }
    }

    /// Where the run stands, as a sentence. It is the run's own sentence
    /// ([`RunView::status`](super::RunView::status)), which is made of this
    /// one, unless [`Self::run_says_more`]: then it is what can be said
    /// without the run, and is true whichever way the run stands. The words
    /// of an ended run are cut to [`MAX_LISTED_WORDS_BYTES`].
    pub fn words(&self) -> String {
        match self {
            Self::NotStarted => "Not started yet.",
            Self::InProgress { status } => match status {
                RunProgress::Running => "Running.",
                RunProgress::WaitingForAnswer => "Waiting for an answer.",
                RunProgress::WaitingForTime => "Waiting for its time.",
                RunProgress::NeedsPerson => "Needs you.",
                RunProgress::Stopping => "Stopping.",
            },
            Self::Ended { words, .. } => words.as_str(),
            Self::Damaged => {
                "Part of this run's history is missing or was changed. Sovra does nothing more \
                 with it."
            }
        }
        .to_owned()
    }

    /// Whether the run waits for a person: for the answer to a question, or
    /// for what to do about a step that went wrong.
    pub const fn needs_person(&self) -> bool {
        match self {
            Self::InProgress { status } => match status {
                RunProgress::WaitingForAnswer | RunProgress::NeedsPerson => true,
                RunProgress::Running | RunProgress::WaitingForTime | RunProgress::Stopping => false,
            },
            Self::NotStarted | Self::Ended { .. } | Self::Damaged => false,
        }
    }

    /// Whether the run says more of itself than [`Self::words`].
    pub const fn run_says_more(&self) -> bool {
        match self {
            Self::InProgress { status } => status.run_says_more(),
            Self::NotStarted | Self::Ended { .. } | Self::Damaged => false,
        }
    }
}

/// What a store keeps beside a run's journal so it can be found: worked out
/// from the state after the entry being written, and replaced whole each time.
///
/// A store keeps every part of it and reads none of it for meaning. It holds
/// what is needed to find the runs to resume, the open questions and the due
/// moments, and to list a workflow's runs, without reading any journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunIndex {
    /// Started and not finished: a driver resumes it when it starts.
    pub in_progress: bool,
    /// Questions waiting for an answer.
    pub waits: Vec<WaitOpened>,
    /// Every moment at which the run must be looked at again with no new
    /// entry: a running action's deadline, a **Wait**, a question's time
    /// limit and the run's own time limit. The earliest of them is what
    /// [`wake_at`](super::wake_at) returns, so a store that brings a run back
    /// when one of these is due never leaves it asleep past its time.
    pub timers: Vec<(TimerRef, Timestamp)>,
    /// A trial run: the run behind **Try it**. A store leaves it out of
    /// [`WorkflowStore::runs_started_since`], and a driver leaves it out of
    /// everything [`may_start`](super::may_start) counts.
    pub trial: bool,
    /// The event that started the run. `None` only for a journal that never
    /// started.
    pub trigger: Option<TriggerEventId>,
    /// Who or what started the run, and from where. `None` only for a journal
    /// that never started.
    pub started_by: Option<StartedBy>,
    /// When the run started.
    pub started_at: Option<Timestamp>,
    /// When the run ended, once it has.
    pub ended_at: Option<Timestamp>,
    /// Where the run stands or how it ended, for a list of runs.
    pub summary: RunSummary,
}

impl RunIndex {
    pub fn of(state: &RunState) -> Self {
        Self {
            in_progress: state.is_in_progress(),
            waits: state.open_waits().into_iter().cloned().collect(),
            timers: state.pending_timers(),
            trial: state.is_trial(),
            trigger: state.trigger().cloned(),
            started_by: state.started_by().cloned(),
            started_at: state.started_at(),
            ended_at: state.ended_at(),
            summary: RunSummary::of(state),
        }
    }
}

/// Where a page of a workflow's runs left off: the last run on it. The next
/// page holds only runs that come after this one, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCursor {
    pub started_at: Timestamp,
    pub run: RunId,
}

impl RunCursor {
    /// Whether a run that started at `started_at` and is called `run` comes
    /// after this one in a list with the newest first: it started earlier,
    /// or at the same instant under a name that sorts before this one's.
    pub fn is_before(&self, started_at: Timestamp, run: &RunId) -> bool {
        (started_at, run) < (self.started_at, &self.run)
    }
}

/// One run in the list of a workflow's runs: only what its index holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunListing {
    pub run: RunId,
    /// The event that started it.
    pub trigger: TriggerEventId,
    /// Who or what started it, and from where. `None` only for a run whose
    /// first entry could no longer be read when its row was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<StartedBy>,
    pub started_at: Timestamp,
    pub in_progress: bool,
    /// A trial run. A screen shows it as **Simulated**.
    pub trial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    pub summary: RunSummary,
}

impl RunListing {
    /// The run called `run` as a list shows it, from its index alone. `None`
    /// for a journal that never started, which is no run to list.
    pub fn of(run: &RunId, index: &RunIndex) -> Option<Self> {
        Some(Self {
            run: run.clone(),
            trigger: index.trigger.clone()?,
            started_by: index.started_by.clone(),
            started_at: index.started_at?,
            in_progress: index.in_progress,
            trial: index.trial,
            ended_at: index.ended_at,
            summary: index.summary.clone(),
        })
    }

    /// Where a list that ends with this run is carried on from.
    pub fn cursor(&self) -> RunCursor {
        RunCursor {
            started_at: self.started_at,
            run: self.run.clone(),
        }
    }

    /// The order of a list of runs: the newest first, and among runs that
    /// started at the same instant the one whose name sorts last. Names are
    /// compared as text, byte by byte, so every store orders alike and no
    /// two runs ever tie.
    pub fn newest_first(&self, other: &Self) -> Ordering {
        (other.started_at, &other.run).cmp(&(self.started_at, &self.run))
    }

    /// One page of `runs`: newest first, only the runs after `before`, and
    /// at most `limit` of them, never more than [`MAX_RUNS_LISTED`].
    ///
    /// This is the whole rule of [`WorkflowStore::list_runs`], written once.
    /// A store that can sort and cut in its own query does that and must
    /// give the same page.
    pub fn page(mut runs: Vec<Self>, limit: usize, before: Option<&RunCursor>) -> Vec<Self> {
        runs.retain(|run| before.is_none_or(|before| before.is_before(run.started_at, &run.run)));
        runs.sort_by(Self::newest_first);
        runs.truncate(limit.min(MAX_RUNS_LISTED));
        runs
    }
}

/// A journal as a store hands it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredJournal {
    /// Every entry, in the order of [`JournalEntry::seq`].
    pub entries: Vec<JournalEntry>,
    /// Where the store's own record says the journal ends: how many entries
    /// were written and the hash of the last. Kept apart from the entries, so
    /// a journal that was cut short, or whose last entry was changed, shows.
    ///
    /// A database put back whole to an earlier moment takes this record back
    /// with it and still looks sound. That is not detectable from inside the
    /// database; a witness kept outside it is a later piece.
    pub head: JournalHead,
}

impl StoredJournal {
    /// The state this journal adds up to. Refused when an entry is missing,
    /// repeated, changed or from another run.
    pub fn state(&self) -> Result<RunState, WorkflowError> {
        load(&self.entries, &self.head)
    }
}

/// What came of asking a store to start a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartClaim {
    Started,
    /// This event already started a run of this workflow. Nothing was written.
    AlreadyUsed {
        /// That run. It may be one the store has forgotten since.
        run: RunId,
    },
}

/// A run that is over, as [`WorkflowStore::ended_runs`] names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedRun {
    pub run: RunId,
    /// `None` when it is no longer known: the run's first entry could not be
    /// read when its row was written. No list shows such a run.
    pub started_at: Option<Timestamp>,
}

impl EndedRun {
    /// The first of `runs`: the ones whose start is not known, then by when
    /// each started, and by name among those that started at the same instant.
    /// At most `limit`, never more than [`MAX_RUNS_LISTED`].
    ///
    /// This is the whole order of [`WorkflowStore::ended_runs`], written once.
    pub fn first(mut runs: Vec<Self>, limit: usize) -> Vec<Self> {
        runs.sort_by(|a, b| (a.started_at, &a.run).cmp(&(b.started_at, &b.run)));
        runs.truncate(limit.min(MAX_RUNS_LISTED));
        runs
    }
}

/// Which runs a store may be asked to forget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forget {
    /// Only one that is over. A run in progress is left exactly as it is.
    OnlyEnded,
    /// Also one that still counts as in progress. This is for a run nobody
    /// can carry on or end, because its journal is damaged, of a workflow a
    /// person deleted.
    EvenUnfinished,
}

/// What came of asking a store to forget a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forgotten {
    /// Nothing of the run is kept, whether or not anything was before.
    Gone,
    /// It is in progress, and was asked for with [`Forget::OnlyEnded`].
    /// Nothing was removed.
    InProgress,
}

/// A question waiting for an answer, in any run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWait {
    pub run: RunId,
    pub workflow: WorkflowId,
    pub wait: WaitOpened,
}

/// A moment a run is waiting for that has come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueTimer {
    pub run: RunId,
    pub timer: TimerRef,
    pub due_at: Timestamp,
}

/// Where runs are kept. Implementations live in adapter crates; a driver holds
/// one and never names a backend.
///
/// Every write is one transaction that has reached the disk when the call
/// returns. A waiting run costs nothing but its rows.
#[async_trait]
pub trait WorkflowStore: Send + Sync {
    /// A counter higher than any this store has handed out. A driver takes one
    /// when it starts and writes it into every entry, so a driver that was
    /// replaced can no longer write.
    async fn next_owner(&self) -> Result<u64, WorkflowError>;

    /// Starts `run` for the event `trigger`: records the event as used for
    /// `workflow` and writes `first`, the run's `Started` entry, together or
    /// not at all. An event that was already used starts nothing, so the same
    /// email delivered twenty times is one run.
    async fn start_run(
        &self,
        workflow: &WorkflowId,
        trigger: &TriggerEventId,
        run: &RunId,
        first: JournalEntry,
        index: RunIndex,
    ) -> Result<StartClaim, WorkflowError>;

    /// Appends `entry`, moves the journal's head on to it and replaces the
    /// run's index, together or not at all.
    ///
    /// Refused with [`WorkflowError::Conflict`] unless `entry.seq` is the
    /// number of entries the run has and `entry.prev` is the hash of the last
    /// one, with [`WorkflowError::WrongRun`] when `entry.run` is not `run`,
    /// and with [`WorkflowError::StaleOwner`] when `entry.owner` is lower than
    /// the owner on any entry already in the journal. That is the owner
    /// [`RunState::owner`] reports: the highest on any entry, whether or not
    /// the fold accepted the entry.
    async fn append(
        &self,
        run: &RunId,
        entry: JournalEntry,
        index: RunIndex,
    ) -> Result<(), WorkflowError>;

    /// A run's journal with the store's own record of where it ends.
    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError>;

    /// [`Self::load`] without the first `from` entries, for whoever has taken
    /// those in already ([`RunState::read_on`](super::RunState::read_on)).
    /// The head is where the whole journal ends, read together with the
    /// entries. A journal that has no more entries than that gives none.
    ///
    /// A run is shown while it goes on, so it is read again each time it has
    /// grown. A store that can read the end of a journal by itself does so.
    async fn load_from(&self, run: &RunId, from: u64) -> Result<StoredJournal, WorkflowError> {
        let mut stored = self.load(run).await?;
        stored.entries.retain(|entry| entry.seq >= from);
        Ok(stored)
    }

    /// Runs that have started and not finished.
    async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, WorkflowError>;

    /// How many runs of `workflow` have started at or after `since`.
    ///
    /// **Trial runs are not counted**: this is what a workflow's limit on
    /// runs per day is held to, and trying a workflow uses up none of them.
    /// A store tells a trial by [`RunIndex::trial`].
    async fn runs_started_since(
        &self,
        workflow: &WorkflowId,
        since: Timestamp,
    ) -> Result<u32, WorkflowError>;

    /// One page of the runs of `workflow`, the newest first, trial runs
    /// included and marked.
    ///
    /// The order is [`RunListing::newest_first`]: by when each run started,
    /// and by name among runs that started at the same instant, so no two
    /// runs tie and a page never repeats or skips one. `before` is the
    /// cursor of the last run of the page before ([`RunListing::cursor`]),
    /// and `None` for the first page. At most `limit` runs come back and
    /// never more than [`MAX_RUNS_LISTED`], whatever `limit` is.
    ///
    /// Everything in a [`RunListing`] is in the run's [`RunIndex`], which a
    /// store was given with the run's last entry. **No journal is read to
    /// answer this.** [`RunListing::page`] is the rule in full.
    async fn list_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
        before: Option<&RunCursor>,
    ) -> Result<Vec<RunListing>, WorkflowError>;

    /// The newest run of each of `workflows`, trial runs included and
    /// marked: what [`Self::list_runs`] would list first. A workflow with no
    /// run is left out. In the order of `workflows`.
    ///
    /// Like a list, it is answered from each run's [`RunIndex`]. **No journal
    /// is read.** A store that can look several up at once does so.
    async fn latest_runs(
        &self,
        workflows: &[WorkflowId],
    ) -> Result<Vec<(WorkflowId, RunListing)>, WorkflowError> {
        let mut latest = Vec::with_capacity(workflows.len());
        for workflow in workflows {
            let newest = self.list_runs(workflow, 1, None).await?;
            latest.extend(newest.into_iter().map(|run| (workflow.clone(), run)));
        }
        Ok(latest)
    }

    /// How many runs of `workflow` the store holds: every run
    /// [`Self::list_runs`] would list over all its pages, trial runs
    /// included. For "and 240 older runs".
    async fn count_runs(&self, workflow: &WorkflowId) -> Result<u64, WorkflowError>;

    /// How many runs of `workflow` come after `after` in its list: how many
    /// more there are behind a page that ends there. Every run
    /// [`Self::list_runs`] would list with that cursor over all its pages.
    ///
    /// A store that can count without listing does so.
    async fn count_runs_after(
        &self,
        workflow: &WorkflowId,
        after: &RunCursor,
    ) -> Result<u64, WorkflowError> {
        let mut counted = 0_u64;
        let mut after = after.clone();
        loop {
            let page = self
                .list_runs(workflow, MAX_RUNS_LISTED, Some(&after))
                .await?;
            counted = counted.saturating_add(u64::try_from(page.len()).unwrap_or(u64::MAX));
            match page.last() {
                Some(last) if page.len() == MAX_RUNS_LISTED => after = last.cursor(),
                Some(_) | None => return Ok(counted),
            }
        }
    }

    /// Every workflow the store holds a run of, and how many: runs in
    /// progress, trials, and runs no list shows are all counted.
    async fn workflows_with_runs(&self) -> Result<Vec<(WorkflowId, u64)>, WorkflowError>;

    /// Runs of `workflow` that are over, the ones that started first at the
    /// front, trials included. [`EndedRun::first`] is the order in full. At
    /// most `limit` come back, and never more than [`MAX_RUNS_LISTED`].
    ///
    /// Like a list, it is answered from each run's [`RunIndex`]. Unlike one,
    /// it also names a run whose start is no longer known.
    async fn ended_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
    ) -> Result<Vec<EndedRun>, WorkflowError>;

    /// Removes everything the store keeps of `run`, together or not at all:
    /// its journal, the record of where that ends, and its index. From then on
    /// no list, count or question here knows of it.
    ///
    /// **The event that started it stays used.** Whatever comes of a run, the
    /// same event never starts another ([`StartClaim::AlreadyUsed`]).
    ///
    /// A run that is not there is [`Forgotten::Gone`], so what a crash cut
    /// short is simply asked for again.
    async fn forget_run(&self, run: &RunId, which: Forget) -> Result<Forgotten, WorkflowError>;

    /// Every question waiting for an answer.
    async fn open_waits(&self) -> Result<Vec<OpenWait>, WorkflowError>;

    /// Every moment in a run's index that is at or before `now`: a wait, a
    /// question's limit, a running action's deadline, a run's time limit. A
    /// driver loads each run named here and asks [`next`](super::next).
    async fn due_timers(&self, now: Timestamp) -> Result<Vec<DueTimer>, WorkflowError>;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::future::Future;
    use std::pin::pin;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};

    use super::*;
    use crate::time_zone::LocalZone;
    use crate::workflows::acted_from::ActedFrom;
    use crate::workflows::run::{
        Answer, Effect, RunEvent, StartedBy, WaitId, fold, next, start, start_trial, wake_at,
    };
    use crate::workflows::testing::{Trial, asked_first, catalogue, invoices, one_step};
    use crate::workflows::view::run_view;
    use crate::workflows::{Definition, StepId, Who};

    #[derive(Debug, Default)]
    struct Kept {
        workflow: Option<WorkflowId>,
        entries: Vec<JournalEntry>,
        /// Kept apart from the entries, as the port asks.
        head: JournalHead,
        index: Option<RunIndex>,
    }

    /// A store that keeps everything in memory, to show the port can be met.
    /// Like a real one it decides nothing: it never folds a journal.
    #[derive(Debug, Default)]
    struct MemoryStore {
        owners: Mutex<u64>,
        runs: Mutex<BTreeMap<RunId, Kept>>,
        used: Mutex<BTreeMap<(WorkflowId, TriggerEventId), RunId>>,
    }

    impl MemoryStore {
        /// Every run of `workflow` as a list shows it, in no order. It looks
        /// at the index kept beside each run and at nothing else: a list of
        /// runs never needs a journal.
        fn listed(&self, workflow: &WorkflowId) -> Vec<RunListing> {
            let runs = self.runs.lock().unwrap();
            runs.iter()
                .filter(|(_, kept)| kept.workflow.as_ref() == Some(workflow))
                .filter_map(|(run, kept)| RunListing::of(run, kept.index.as_ref()?))
                .collect()
        }

        /// Throws every journal away and keeps each run's index, as a store
        /// would look if its entries could not be read.
        fn forget_the_journals(&self) {
            for kept in self.runs.lock().unwrap().values_mut() {
                kept.entries.clear();
            }
        }
    }

    #[async_trait]
    impl WorkflowStore for MemoryStore {
        async fn next_owner(&self) -> Result<u64, WorkflowError> {
            let mut owners = self.owners.lock().unwrap();
            *owners += 1;
            Ok(*owners)
        }

        async fn start_run(
            &self,
            workflow: &WorkflowId,
            trigger: &TriggerEventId,
            run: &RunId,
            first: JournalEntry,
            index: RunIndex,
        ) -> Result<StartClaim, WorkflowError> {
            let mut used = self.used.lock().unwrap();
            let claim = (workflow.clone(), trigger.clone());
            if let Some(earlier) = used.get(&claim) {
                return Ok(StartClaim::AlreadyUsed {
                    run: earlier.clone(),
                });
            }
            used.insert(claim, run.clone());
            let head = JournalHead {
                count: 1,
                last: Some(first.hash()),
            };
            self.runs.lock().unwrap().insert(
                run.clone(),
                Kept {
                    workflow: Some(workflow.clone()),
                    entries: vec![first],
                    head,
                    index: Some(index),
                },
            );
            Ok(StartClaim::Started)
        }

        async fn append(
            &self,
            run: &RunId,
            entry: JournalEntry,
            index: RunIndex,
        ) -> Result<(), WorkflowError> {
            let mut runs = self.runs.lock().unwrap();
            let kept = runs
                .get_mut(run)
                .ok_or_else(|| WorkflowError::NotFound(run.to_string()))?;
            if entry.run != *run {
                return Err(WorkflowError::WrongRun);
            }
            if entry.seq != kept.head.count || entry.prev != kept.head.last {
                return Err(WorkflowError::Conflict {
                    expected: entry.seq,
                    found: kept.head.count,
                });
            }
            if kept
                .entries
                .iter()
                .any(|earlier| earlier.owner > entry.owner)
            {
                return Err(WorkflowError::StaleOwner);
            }
            kept.head = JournalHead {
                count: kept.head.count + 1,
                last: Some(entry.hash()),
            };
            kept.entries.push(entry);
            kept.index = Some(index);
            Ok(())
        }

        async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
            let runs = self.runs.lock().unwrap();
            let kept = runs
                .get(run)
                .ok_or_else(|| WorkflowError::NotFound(run.to_string()))?;
            Ok(StoredJournal {
                entries: kept.entries.clone(),
                head: kept.head,
            })
        }

        async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, WorkflowError> {
            let runs = self.runs.lock().unwrap();
            Ok(runs
                .iter()
                .filter(|(_, kept)| kept.index.as_ref().is_some_and(|index| index.in_progress))
                .filter_map(|(run, kept)| Some((run.clone(), kept.workflow.clone()?)))
                .collect())
        }

        async fn runs_started_since(
            &self,
            workflow: &WorkflowId,
            since: Timestamp,
        ) -> Result<u32, WorkflowError> {
            let runs = self.runs.lock().unwrap();
            let count = runs
                .values()
                .filter(|kept| kept.workflow.as_ref() == Some(workflow))
                .filter_map(|kept| kept.index.as_ref())
                // Trying a workflow uses up none of its runs for the day.
                .filter(|index| !index.trial)
                .filter(|index| index.started_at.is_some_and(|at| at >= since))
                .count();
            Ok(u32::try_from(count).unwrap())
        }

        async fn list_runs(
            &self,
            workflow: &WorkflowId,
            limit: usize,
            before: Option<&RunCursor>,
        ) -> Result<Vec<RunListing>, WorkflowError> {
            Ok(RunListing::page(self.listed(workflow), limit, before))
        }

        async fn count_runs(&self, workflow: &WorkflowId) -> Result<u64, WorkflowError> {
            Ok(u64::try_from(self.listed(workflow).len()).unwrap())
        }

        async fn workflows_with_runs(&self) -> Result<Vec<(WorkflowId, u64)>, WorkflowError> {
            let runs = self.runs.lock().unwrap();
            let mut counted: BTreeMap<WorkflowId, u64> = BTreeMap::new();
            for workflow in runs.values().filter_map(|kept| kept.workflow.as_ref()) {
                *counted.entry(workflow.clone()).or_default() += 1;
            }
            Ok(counted.into_iter().collect())
        }

        async fn ended_runs(
            &self,
            workflow: &WorkflowId,
            limit: usize,
        ) -> Result<Vec<EndedRun>, WorkflowError> {
            let runs = self.runs.lock().unwrap();
            let ended = runs
                .iter()
                .filter(|(_, kept)| kept.workflow.as_ref() == Some(workflow))
                .filter_map(|(run, kept)| Some((run, kept.index.as_ref()?)))
                .filter(|(_, index)| !index.in_progress)
                .map(|(run, index)| EndedRun {
                    run: run.clone(),
                    started_at: index.started_at,
                })
                .collect();
            Ok(EndedRun::first(ended, limit))
        }

        async fn forget_run(&self, run: &RunId, which: Forget) -> Result<Forgotten, WorkflowError> {
            let mut runs = self.runs.lock().unwrap();
            let going = runs
                .get(run)
                .and_then(|kept| kept.index.as_ref())
                .is_some_and(|index| index.in_progress);
            if going && which == Forget::OnlyEnded {
                return Ok(Forgotten::InProgress);
            }
            // `used` is not touched: the event stays used.
            runs.remove(run);
            Ok(Forgotten::Gone)
        }

        async fn open_waits(&self) -> Result<Vec<OpenWait>, WorkflowError> {
            let runs = self.runs.lock().unwrap();
            let mut waits = Vec::new();
            for (run, kept) in runs.iter() {
                let (Some(workflow), Some(index)) = (&kept.workflow, &kept.index) else {
                    continue;
                };
                for wait in &index.waits {
                    waits.push(OpenWait {
                        run: run.clone(),
                        workflow: workflow.clone(),
                        wait: wait.clone(),
                    });
                }
            }
            Ok(waits)
        }

        async fn due_timers(&self, now: Timestamp) -> Result<Vec<DueTimer>, WorkflowError> {
            let runs = self.runs.lock().unwrap();
            let mut due = Vec::new();
            for (run, kept) in runs.iter() {
                let timers = kept.index.iter().flat_map(|index| &index.timers);
                for (timer, due_at) in timers.filter(|(_, due_at)| *due_at <= now) {
                    due.push(DueTimer {
                        run: run.clone(),
                        timer: timer.clone(),
                        due_at: *due_at,
                    });
                }
            }
            Ok(due)
        }
    }

    /// Runs a future that never has to wait, as every one of the memory
    /// store's is. Core has no async runtime, and this needs none.
    fn now_or_panic<T>(future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("the memory store never waits"),
        }
    }

    /// The entry that starts `run`, as its first driver writes it.
    fn first_entry(
        definition: &Definition,
        run: &str,
        trigger: &TriggerEventId,
        owner: u64,
        at: i64,
    ) -> JournalEntry {
        let started = start(
            definition,
            &catalogue(),
            RunId::from(run),
            trigger.clone(),
            BTreeMap::new(),
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        )
        .unwrap();
        RunState::default().entry(owner, Timestamp(at), started)
    }

    /// A journal of three entries, the last two each a take-over.
    fn three_entries() -> Vec<JournalEntry> {
        let definition = asked_first("notify.show");
        let trigger = TriggerEventId::by_hand("press-1");
        let mut entries = vec![first_entry(&definition, "run-1", &trigger, 1, 1_000)];
        for (owner, at) in [(2, 2_000), (3, 3_000)] {
            let next = fold(&entries).entry(owner, Timestamp(at), RunEvent::Resumed);
            entries.push(next);
        }
        entries
    }

    fn head_of(entries: &[JournalEntry]) -> JournalHead {
        JournalHead {
            count: u64::try_from(entries.len()).unwrap(),
            last: entries.last().map(JournalEntry::hash),
        }
    }

    #[test]
    fn one_event_starts_at_most_one_run() {
        let store = MemoryStore::default();
        let definition = asked_first("message.send");
        let trigger = TriggerEventId::new("mail:msg-77");
        let owner = now_or_panic(store.next_owner()).unwrap();

        let mut claims = Vec::new();
        // The same email, delivered three times.
        for delivery in ["run-a", "run-b", "run-c"] {
            let first = first_entry(&definition, delivery, &trigger, owner, 1_000);
            let index = RunIndex::of(&fold(std::slice::from_ref(&first)));
            claims.push(
                now_or_panic(store.start_run(
                    &definition.id,
                    &trigger,
                    &RunId::from(delivery),
                    first,
                    index,
                ))
                .unwrap(),
            );
        }
        let earlier = StartClaim::AlreadyUsed {
            run: RunId::from("run-a"),
        };
        assert_eq!(claims, [StartClaim::Started, earlier.clone(), earlier]);
        assert_eq!(
            now_or_panic(store.runs_in_progress()).unwrap(),
            [(RunId::from("run-a"), definition.id.clone())]
        );
        assert_eq!(
            now_or_panic(store.runs_started_since(&definition.id, Timestamp(0))).unwrap(),
            1
        );

        // Another event is another run.
        let other = TriggerEventId::new("mail:msg-78");
        let first = first_entry(&definition, "run-d", &other, owner, 2_000);
        let index = RunIndex::of(&fold(std::slice::from_ref(&first)));
        let claim = now_or_panic(store.start_run(
            &definition.id,
            &other,
            &RunId::from("run-d"),
            first,
            index,
        ))
        .unwrap();
        assert_eq!(claim, StartClaim::Started);
    }

    #[test]
    fn a_driver_runs_against_the_port_and_a_waiting_run_is_only_rows() {
        let store = MemoryStore::default();
        let definition = asked_first("notify.show");
        let trigger = TriggerEventId::by_hand("press-1");
        let run = RunId::from("run-1");
        let owner = now_or_panic(store.next_owner()).unwrap();
        let first = first_entry(&definition, "run-1", &trigger, owner, 1_000);
        let index = RunIndex::of(&fold(std::slice::from_ref(&first)));
        now_or_panic(store.start_run(&definition.id, &trigger, &run, first, index)).unwrap();

        // What a driver does with every entry: check it, then write it with
        // the index of the state it leads to.
        let write = |at: i64, event: RunEvent| -> Result<(), WorkflowError> {
            let mut state = now_or_panic(store.load(&run))?.state()?;
            let line = state.entry(owner, Timestamp(at), event);
            state.apply(&line)?;
            now_or_panic(store.append(&run, line, RunIndex::of(&state)))
        };
        let state = now_or_panic(store.load(&run)).unwrap().state().unwrap();
        let effects = next(&state, &definition, Timestamp(1_000)).unwrap();
        let [Effect::OpenWait { wait }] = effects.as_slice() else {
            panic!("expected one question, got {effects:?}");
        };
        write(1_000, RunEvent::WaitOpened(wait.clone())).unwrap();

        // The question is found without reading any journal.
        let open = now_or_panic(store.open_waits()).unwrap();
        assert_eq!(
            open,
            [OpenWait {
                run: run.clone(),
                workflow: definition.id,
                wait: wait.clone(),
            }]
        );
        let expires = wait.expires_at().unwrap();
        assert_eq!(
            now_or_panic(store.due_timers(Timestamp(expires.0 - 1))).unwrap(),
            []
        );
        assert_eq!(
            now_or_panic(store.due_timers(expires)).unwrap(),
            [DueTimer {
                run: run.clone(),
                timer: TimerRef::Wait {
                    wait: wait.wait.clone()
                },
                due_at: expires,
            }]
        );

        // An answer closes it, in the journal and in the index together.
        write(
            2_000,
            RunEvent::WaitAnswered {
                wait: wait.wait.clone(),
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                answer: Answer::Yes,
                content: wait.content,
            },
        )
        .unwrap();
        assert_eq!(now_or_panic(store.open_waits()).unwrap(), []);
        assert_eq!(now_or_panic(store.due_timers(expires)).unwrap(), []);

        // An entry numbered for a place that is already taken is refused.
        let stored = now_or_panic(store.load(&run)).unwrap();
        let state = stored.state().unwrap();
        let mut again = state.entry(owner, Timestamp(2_500), RunEvent::Resumed);
        again.seq = 1;
        assert_eq!(
            now_or_panic(store.append(&run, again, RunIndex::of(&state))),
            Err(WorkflowError::Conflict {
                expected: 1,
                found: 3
            })
        );
        // So is one with the right number that does not follow the last entry.
        let mut unchained = state.entry(owner, Timestamp(2_500), RunEvent::Resumed);
        unchained.prev = stored.entries[0].prev;
        assert_eq!(
            now_or_panic(store.append(&run, unchained, RunIndex::of(&state))),
            Err(WorkflowError::Conflict {
                expected: 3,
                found: 3
            })
        );
        // And one that names another run.
        let mut foreign = state.entry(owner, Timestamp(2_500), RunEvent::Resumed);
        foreign.run = RunId::from("run-2");
        assert_eq!(
            now_or_panic(store.append(&run, foreign, RunIndex::of(&state))),
            Err(WorkflowError::WrongRun)
        );

        // A newer driver takes over, and the old one can no longer write.
        let newer = now_or_panic(store.next_owner()).unwrap();
        assert!(newer > owner);
        let mut state = state;
        let taken = state.entry(newer, Timestamp(3_000), RunEvent::Resumed);
        state.apply(&taken).unwrap();
        now_or_panic(store.append(&run, taken, RunIndex::of(&state))).unwrap();
        let late = state.entry(owner, Timestamp(3_500), RunEvent::Resumed);
        assert_eq!(
            now_or_panic(store.append(&run, late, RunIndex::of(&state))),
            Err(WorkflowError::StaleOwner)
        );
        assert_eq!(
            now_or_panic(store.load(&RunId::from("nowhere"))),
            Err(WorkflowError::NotFound("nowhere".to_owned()))
        );
    }

    /// The store looks at the owner on every entry it holds. The fold used to
    /// look only at the entries it accepted, so after an entry that did not
    /// fit the two could name different owners, and a driver the store had
    /// already shut out could still pass the fold's check.
    #[test]
    fn the_fold_and_a_store_name_the_same_owner_after_an_entry_that_did_not_fit() {
        let store = MemoryStore::default();
        let definition = asked_first("notify.show");
        let trigger = TriggerEventId::by_hand("press-1");
        let run = RunId::from("run-1");
        let old = now_or_panic(store.next_owner()).unwrap();
        let first = first_entry(&definition, "run-1", &trigger, old, 1_000);
        let index = RunIndex::of(&fold(std::slice::from_ref(&first)));
        now_or_panic(store.start_run(&definition.id, &trigger, &run, first, index)).unwrap();

        // A newer driver's first entry does not fit: it closes a question
        // nobody asked. A store decides nothing, so it is in the journal.
        let newer = now_or_panic(store.next_owner()).unwrap();
        let mut state = now_or_panic(store.load(&run)).unwrap().state().unwrap();
        let odd = state.entry(
            newer,
            Timestamp(2_000),
            RunEvent::WaitExpired {
                wait: WaitId::question(&StepId::from("nowhere"), 1),
            },
        );
        assert_eq!(state.apply(&odd), Err(WorkflowError::UnknownWait));
        now_or_panic(store.append(&run, odd, RunIndex::of(&state))).unwrap();

        let state = now_or_panic(store.load(&run)).unwrap().state().unwrap();
        assert_eq!(state.rejected().len(), 1);
        assert_eq!(state.owner(), newer);
        // Both now shut the old driver out.
        let late = state.entry(old, Timestamp(3_000), RunEvent::Resumed);
        assert_eq!(state.check(&late), Err(WorkflowError::StaleOwner));
        assert_eq!(
            now_or_panic(store.append(&run, late, RunIndex::of(&state))),
            Err(WorkflowError::StaleOwner)
        );
        // And both let the newer one write on.
        let effects = next(&state, &definition, Timestamp(3_000)).unwrap();
        let [Effect::OpenWait { wait }] = effects.as_slice() else {
            panic!("expected one question, got {effects:?}");
        };
        let mut state = state;
        let asked = state.entry(newer, Timestamp(3_000), RunEvent::WaitOpened(wait.clone()));
        state.apply(&asked).unwrap();
        now_or_panic(store.append(&run, asked, RunIndex::of(&state))).unwrap();
        assert_eq!(state.owner(), newer);
    }

    #[test]
    fn a_journal_that_lost_an_entry_is_not_carried_on() {
        let entries = three_entries();
        let whole = StoredJournal {
            head: head_of(&entries),
            entries,
        };
        assert_eq!(whole.state().unwrap().position(), 3);
        assert_eq!(whole.state().unwrap().journal_head(), whole.head);

        // The log was cut short behind the store's back.
        let cut = StoredJournal {
            entries: whole.entries[..2].to_vec(),
            head: whole.head,
        };
        assert_eq!(
            cut.state(),
            Err(WorkflowError::JournalCutShort {
                recorded: 3,
                found: 2
            })
        );
        // An entry went missing from the middle.
        let holed = StoredJournal {
            entries: vec![whole.entries[0].clone(), whole.entries[2].clone()],
            head: whole.head,
        };
        assert_eq!(
            holed.state(),
            Err(WorkflowError::JournalGap {
                expected: 1,
                found: 2
            })
        );
        // The same entry twice is damage too, and is called what it is.
        let first = whole.entries[0].clone();
        let doubled = StoredJournal {
            entries: vec![first.clone(), first],
            head: whole.head,
        };
        let twice = doubled.state().unwrap_err();
        assert_eq!(
            twice,
            WorkflowError::JournalRepeat {
                expected: 1,
                found: 0
            }
        );
        assert_eq!(
            twice.to_string(),
            "part of this run's history is there twice: entry 1 should come next, and entry 0 \
             was found again. Sovra does nothing more with this run"
        );
    }

    #[test]
    fn a_journal_that_was_changed_does_not_match_its_chain_or_its_head() {
        let entries = three_entries();
        let head = head_of(&entries);
        let state_of = |entries: Vec<JournalEntry>| StoredJournal { entries, head }.state();

        // An entry in the middle was rewritten: the entry after it no longer
        // follows it.
        let mut rewritten = entries.clone();
        rewritten[1].at = Timestamp(2_001);
        assert_eq!(
            state_of(rewritten),
            Err(WorkflowError::JournalChanged { at: 2 })
        );
        // The last entry was rewritten. No entry follows it, and the head the
        // store keeps apart is what shows it.
        let mut rewritten = entries.clone();
        rewritten[2].at = Timestamp(3_001);
        assert_eq!(
            state_of(rewritten),
            Err(WorkflowError::JournalChanged { at: 2 })
        );
        // An entry was put in from another run's journal, numbered and chained
        // to pass.
        let mut foreign = entries.clone();
        foreign[1].run = RunId::from("run-2");
        assert_eq!(
            state_of(foreign),
            Err(WorkflowError::JournalWrongRun { at: 1 })
        );
        // The entries of another run, whole, under this run's head.
        let mut other = Vec::new();
        for entry in &entries {
            let mut copy = fold(&other).entry(entry.owner, entry.at, entry.event.clone());
            copy.at = Timestamp(entry.at.0 + 1);
            other.push(copy);
        }
        assert!(fold(&other).damage().is_none());
        assert_eq!(
            state_of(other),
            Err(WorkflowError::JournalChanged { at: 2 })
        );
        // A damaged journal is never acted on.
        let mut rewritten = entries.clone();
        rewritten[1].owner = 9;
        let damaged = fold(&rewritten);
        assert!(damaged.damage().is_some());
        assert_eq!(damaged.position(), 2);
        // Untouched, it reads back.
        assert_eq!(state_of(entries).unwrap().position(), 3);
    }

    /// The index is all a store has to decide when to bring a run back, so it
    /// holds every moment `wake_at` can name.
    #[test]
    fn the_index_holds_every_moment_the_run_must_be_looked_at() {
        /// The run's index, which must wake it exactly when `wake_at` says.
        fn timers(trial: &Trial) -> Vec<(TimerRef, Timestamp)> {
            let state = trial.state();
            let index = RunIndex::of(&state);
            let earliest = index.timers.iter().map(|(_, due)| *due).min();
            assert_eq!(earliest, wake_at(&state, &trial.definition));
            index.timers
        }

        let mut trial = Trial::new(asked_first("notify.show"));
        // Nothing has happened yet: only the run's own time limit.
        let run_ends = Timestamp(1_000 + 3_600_000);
        assert_eq!(timers(&trial), [(TimerRef::RunTime, run_ends)]);

        // A question: its limit and the run's.
        let wait = trial.open_wait();
        assert_eq!(
            timers(&trial),
            [
                (
                    TimerRef::Wait {
                        wait: wait.wait.clone()
                    },
                    Timestamp(601_000)
                ),
                (TimerRef::RunTime, run_ends),
            ]
        );
        trial.now = 2_000;
        trial.answer(&wait, Answer::Yes);
        // A running action: the moment it is given up on, and the run's limit.
        let planned = trial.run_step();
        assert_eq!(
            timers(&trial),
            [
                (
                    TimerRef::StepDeadline {
                        step: planned.step.clone(),
                        occurrence: planned.occurrence.clone(),
                        attempt: 1,
                    },
                    Timestamp(62_000)
                ),
                (TimerRef::RunTime, run_ends),
            ]
        );
        // A finished run waits for nothing.
        trial.write(RunEvent::finished(
            &planned,
            crate::workflows::Value::record([]),
        ));
        assert!(matches!(trial.act().as_slice(), [Effect::Finish { .. }]));
        assert_eq!(timers(&trial), []);
    }

    /// A run of `definition` that has only started: a real run, or a trial.
    fn started(definition: Definition, run: &str, press: &str, at: i64, trial: bool) -> Trial {
        let first = if trial {
            start_trial(
                &definition,
                &catalogue(),
                RunId::from(run),
                press,
                BTreeMap::new(),
                Who::Me,
                ActedFrom::ThisComputer,
            )
        } else {
            start(
                &definition,
                &catalogue(),
                RunId::from(run),
                TriggerEventId::by_hand(press),
                BTreeMap::new(),
                StartedBy::ByHand {
                    by: Who::Me,
                    from: ActedFrom::ThisComputer,
                    chat: None,
                },
            )
        }
        .unwrap();
        let mut journal = Trial {
            definition,
            entries: Vec::new(),
            owner: 1,
            now: at,
        };
        journal.write(first);
        journal
    }

    /// Keeps `journal` in `store` as a driver would: every entry with the
    /// index of the state it leads to.
    fn keep(store: &MemoryStore, journal: &Trial) {
        for (position, entry) in journal.entries.iter().enumerate() {
            let state = fold(&journal.entries[..=position]);
            let index = RunIndex::of(&state);
            if position == 0 {
                let claim = now_or_panic(store.start_run(
                    &journal.definition.id,
                    state.trigger().unwrap(),
                    &entry.run,
                    entry.clone(),
                    index,
                ))
                .unwrap();
                assert_eq!(claim, StartClaim::Started);
            } else {
                now_or_panic(store.append(&entry.run, entry.clone(), index)).unwrap();
            }
        }
    }

    /// Acts until the run in `journal` has ended.
    fn to_its_end(journal: &mut Trial) {
        for _ in 0..50 {
            for effect in journal.act() {
                if let Effect::RunStep { planned } = effect {
                    journal.write(RunEvent::finished(
                        &planned,
                        crate::workflows::Value::record([]),
                    ));
                }
            }
            if !journal.state().is_in_progress() {
                return;
            }
        }
        panic!("the run never ended");
    }

    fn names(runs: &[RunListing]) -> Vec<&str> {
        runs.iter().map(|run| run.run.as_str()).collect()
    }

    #[test]
    fn a_workflows_runs_are_listed_newest_first_a_page_at_a_time() {
        let store = MemoryStore::default();
        let workflow = one_step("notify.show").id;
        // Three runs share one moment, and two share another.
        let runs = [
            ("run-a", 5_000, false),
            ("run-b", 3_000, false),
            ("run-c", 3_000, true),
            ("run-d", 3_000, false),
            ("run-e", 1_000, true),
            ("run-f", 1_000, false),
            ("run-g", 9_000, false),
        ];
        for (run, at, trial) in runs {
            keep(
                &store,
                &started(one_step("notify.show"), run, run, at, trial),
            );
        }
        // Another workflow's runs are no part of the list.
        keep(&store, &started(invoices(), "other", "other", 7_000, false));

        // Newest first, and by name where the moment is the same.
        let all = now_or_panic(store.list_runs(&workflow, 100, None)).unwrap();
        let in_order = [
            "run-g", "run-a", "run-d", "run-c", "run-b", "run-f", "run-e",
        ];
        assert_eq!(names(&all), in_order);
        assert_eq!(now_or_panic(store.count_runs(&workflow)).unwrap(), 7);
        assert_eq!(now_or_panic(store.count_runs(&invoices().id)).unwrap(), 1);
        // Trials are in the list, and marked.
        let trials: Vec<&str> = all
            .iter()
            .filter(|run| run.trial)
            .map(|run| run.run.as_str())
            .collect();
        assert_eq!(trials, ["run-c", "run-e"]);
        assert_eq!(all[0].trigger, TriggerEventId::by_hand("run-g"));
        assert_eq!(all[3].trigger, TriggerEventId::trying("run-c"));
        assert_eq!(all[0].started_at, Timestamp(9_000));
        assert!(
            all.iter()
                .all(|run| run.in_progress && run.ended_at.is_none())
        );

        // Two at a time, each page carried on from the last run of the one
        // before: every run once, in the same order, even where the cut
        // falls between runs that started at the same moment.
        for size in 1..=4 {
            let mut paged: Vec<RunListing> = Vec::new();
            let mut before: Option<RunCursor> = None;
            loop {
                let page = now_or_panic(store.list_runs(&workflow, size, before.as_ref())).unwrap();
                assert!(page.len() <= size);
                let Some(last) = page.last() else {
                    break;
                };
                before = Some(last.cursor());
                paged.extend(page);
            }
            assert_eq!(paged, all, "pages of {size}");
        }
        // A cursor that names no run still cuts the list at its place.
        let between = RunCursor {
            started_at: Timestamp(3_000),
            run: RunId::from("run-cc"),
        };
        assert_eq!(
            names(&now_or_panic(store.list_runs(&workflow, 2, Some(&between))).unwrap()),
            ["run-c", "run-b"]
        );
        assert_eq!(
            now_or_panic(store.list_runs(&workflow, 0, None)).unwrap(),
            []
        );
        assert_eq!(
            now_or_panic(store.list_runs(&WorkflowId::from("nothing"), 10, None)).unwrap(),
            []
        );
    }

    #[test]
    fn a_page_of_runs_is_never_longer_than_the_port_allows() {
        let store = MemoryStore::default();
        let workflow = one_step("notify.show").id;
        for index in 0..MAX_RUNS_LISTED + 5 {
            let run = format!("run-{index:03}");
            keep(
                &store,
                &started(
                    one_step("notify.show"),
                    &run,
                    &run,
                    i64::try_from(index).unwrap(),
                    false,
                ),
            );
        }
        let total = u64::try_from(MAX_RUNS_LISTED + 5).unwrap();
        assert_eq!(now_or_panic(store.count_runs(&workflow)).unwrap(), total);
        // However many are asked for.
        let page = now_or_panic(store.list_runs(&workflow, usize::MAX, None)).unwrap();
        assert_eq!(page.len(), MAX_RUNS_LISTED);
        assert_eq!(page[0].run.as_str(), "run-104");
        // The rest are on the next page, and the count says how many.
        let rest = now_or_panic(store.list_runs(
            &workflow,
            usize::MAX,
            Some(&page.last().unwrap().cursor()),
        ))
        .unwrap();
        assert_eq!(rest.len(), 5);
        assert_eq!(rest.last().unwrap().run.as_str(), "run-000");
    }

    /// What forgetting a run takes away, and the two things it leaves: every
    /// other run, and that the event was used.
    #[test]
    fn a_forgotten_run_is_gone_and_its_event_stays_used() {
        let store = MemoryStore::default();
        let workflow = one_step("notify.show").id;
        for (run, at) in [("run-a", 1_000), ("run-b", 2_000), ("run-c", 3_000)] {
            let mut journal = started(one_step("notify.show"), run, run, at, false);
            to_its_end(&mut journal);
            keep(&store, &journal);
        }
        let mut asking = started(asked_first("notify.show"), "run-d", "run-d", 500, false);
        asking.open_wait();
        assert_eq!(asking.definition.id, workflow);
        keep(&store, &asking);
        keep(&store, &started(invoices(), "other", "other", 100, false));

        let kept = now_or_panic(store.workflows_with_runs()).unwrap();
        assert_eq!(kept, [(invoices().id, 1), (workflow.clone(), 4)]);
        // The run in progress is the oldest, and is not among those that are
        // over.
        let ended = now_or_panic(store.ended_runs(&workflow, 2)).unwrap();
        assert_eq!(
            ended,
            [
                EndedRun {
                    run: RunId::from("run-a"),
                    started_at: Some(Timestamp(1_000)),
                },
                EndedRun {
                    run: RunId::from("run-b"),
                    started_at: Some(Timestamp(2_000)),
                },
            ]
        );

        let first = RunId::from("run-a");
        for _ in 0..2 {
            // The second time there is nothing left to forget, as after a
            // crash that came once it was done.
            assert_eq!(
                now_or_panic(store.forget_run(&first, Forget::OnlyEnded)).unwrap(),
                Forgotten::Gone
            );
            assert_eq!(
                now_or_panic(store.load(&first)),
                Err(WorkflowError::NotFound("run-a".to_owned()))
            );
            let listed = now_or_panic(store.list_runs(&workflow, 10, None)).unwrap();
            assert_eq!(names(&listed), ["run-c", "run-b", "run-d"]);
            assert_eq!(now_or_panic(store.count_runs(&workflow)).unwrap(), 3);
        }
        // The event that started it starts nothing more.
        let again = started(one_step("notify.show"), "run-z", "run-a", 9_000, false);
        let state = again.state();
        assert_eq!(
            now_or_panic(store.start_run(
                &workflow,
                state.trigger().unwrap(),
                &RunId::from("run-z"),
                again.entries[0].clone(),
                RunIndex::of(&state),
            ))
            .unwrap(),
            StartClaim::AlreadyUsed { run: first }
        );

        // A run in progress stays, unless the caller says that an unfinished
        // one may go too. Then its question goes with it.
        let going = RunId::from("run-d");
        assert_eq!(
            now_or_panic(store.forget_run(&going, Forget::OnlyEnded)).unwrap(),
            Forgotten::InProgress
        );
        assert_eq!(now_or_panic(store.open_waits()).unwrap().len(), 1);
        assert_eq!(
            now_or_panic(store.forget_run(&going, Forget::EvenUnfinished)).unwrap(),
            Forgotten::Gone
        );
        assert_eq!(now_or_panic(store.open_waits()).unwrap(), []);
    }

    /// Every way a run can stand or end, as the list of runs shows it: the
    /// summary in the index says what the run read back says.
    #[test]
    fn a_listed_run_says_what_the_run_read_back_says() {
        let store = MemoryStore::default();
        let mut journals = Vec::new();

        // In progress, each way a run can be.
        let running = started(one_step("notify.show"), "running", "p1", 1_000, false);
        journals.push((running, Some(RunProgress::Running)));
        let mut asking = started(asked_first("notify.show"), "asking", "p2", 1_000, false);
        asking.open_wait();
        journals.push((asking, Some(RunProgress::WaitingForAnswer)));
        let wait = crate::workflows::Step::Wait(crate::workflows::WaitStep {
            id: StepId::from("pause"),
            wait: crate::workflows::WaitFor::Duration { ms: 60_000 },
        });
        let mut waiting = started(
            Definition {
                steps: vec![wait],
                ..one_step("notify.show")
            },
            "waiting",
            "p3",
            1_000,
            false,
        );
        waiting.act();
        journals.push((waiting, Some(RunProgress::WaitingForTime)));
        let mut one_try = one_step("notify.show");
        one_try.limits.tries_per_step = 1;
        let mut stuck = started(one_try.clone(), "stuck", "p4", 1_000, false);
        let planned = stuck.run_step();
        stuck.write(RunEvent::failed(&planned, "The service said no."));
        let trouble = stuck.open_wait();
        journals.push((stuck, Some(RunProgress::NeedsPerson)));
        // Not safe to do twice, so nobody can say that it did not happen.
        let mut unclear = started(one_step("mail.move"), "unclear", "p11", 1_000, false);
        let planned = unclear.run_step();
        unclear.write(RunEvent::OutcomeUnknown {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            attempt: planned.attempt,
            reason: "The line went quiet.".to_owned(),
        });
        unclear.open_wait();
        journals.push((unclear, Some(RunProgress::NeedsPerson)));
        let mut stopping = started(one_step("notify.show"), "stopping", "p5", 1_000, false);
        stopping.write(RunEvent::Stopped {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        });
        journals.push((stopping, Some(RunProgress::Stopping)));

        // Ended, each way.
        let mut done = started(one_step("notify.show"), "done", "p6", 1_000, false);
        done.now = 4_000;
        to_its_end(&mut done);
        journals.push((done, None));
        let mut refused = started(asked_first("notify.show"), "refused", "p7", 1_000, false);
        let question = refused.open_wait();
        refused.answer(&question, Answer::No);
        to_its_end(&mut refused);
        journals.push((refused, None));
        let mut stopped = started(one_step("notify.show"), "stopped", "p8", 1_000, false);
        stopped.write(RunEvent::Stopped {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        });
        to_its_end(&mut stopped);
        journals.push((stopped, None));
        let mut failed = started(one_try, "failed", "p9", 1_000, false);
        let planned = failed.run_step();
        failed.write(RunEvent::failed(&planned, "The service said no."));
        let asked = failed.open_wait();
        assert_eq!(asked.asked, trouble.asked);
        failed.answer(
            &asked,
            Answer::Decision {
                choice: crate::workflows::Choice::LeaveIt,
            },
        );
        to_its_end(&mut failed);
        journals.push((failed, None));
        let mut tried = started(asked_first("message.send"), "tried", "p10", 1_000, true);
        let question = tried.open_wait();
        tried.answer(&question, Answer::Yes);
        to_its_end(&mut tried);
        journals.push((tried, None));

        for (journal, _) in &journals {
            keep(&store, journal);
        }
        let workflow = one_step("notify.show").id;
        let listed = now_or_panic(store.list_runs(&workflow, 100, None)).unwrap();
        assert_eq!(listed.len(), journals.len());
        let mut endings = Vec::new();
        let mut says_more = Vec::new();
        for (journal, progress) in &journals {
            let state = journal.state();
            let run = state.run_id().unwrap();
            let listing = listed.iter().find(|listing| listing.run == *run).unwrap();
            assert_eq!(listing.in_progress, state.is_in_progress(), "{run}");
            assert_eq!(listing.trial, state.is_trial(), "{run}");
            assert_eq!(listing.started_at, Timestamp(1_000), "{run}");
            // One sentence for one run: the list has it, or knows that the
            // run says more.
            let of_itself = run_view(&state, &journal.definition, &LocalZone::utc()).status;
            if listing.summary.run_says_more() {
                says_more.push((of_itself, listing.summary.words()));
            } else {
                assert_eq!(listing.summary.words(), of_itself, "{run}");
            }
            match (progress, state.outcome()) {
                (Some(status), None) => {
                    assert_eq!(
                        listing.summary,
                        RunSummary::InProgress { status: *status },
                        "{run}"
                    );
                    assert_eq!(listing.ended_at, None, "{run}");
                }
                (None, Some(outcome)) => {
                    // The sentence is the core's own, and is what the run
                    // read back says of itself.
                    let words = run_view(&state, &journal.definition, &LocalZone::utc()).status;
                    assert_eq!(words, outcome.words(), "{run}");
                    assert_eq!(
                        listing.summary,
                        RunSummary::Ended {
                            outcome: RunEnding::of(outcome),
                            words,
                        },
                        "{run}"
                    );
                    assert_eq!(
                        listing.ended_at,
                        journal.entries.last().map(|last| last.at),
                        "{run}"
                    );
                    endings.push(RunEnding::of(outcome));
                }
                other => panic!("{run}: {other:?}"),
            }
        }
        // What the list says without the run is true of it all the same.
        let says_more: Vec<(&str, &str)> = says_more
            .iter()
            .map(|(run, list)| (run.as_str(), list.as_str()))
            .collect();
        assert_eq!(
            says_more,
            [
                (
                    "Waiting until 1 January 1970 at 0:01.",
                    "Waiting for its time."
                ),
                ("Needs you: a step did not work.", "Needs you."),
                (
                    "Needs you: Sovra cannot tell whether a step happened.",
                    "Needs you."
                ),
                ("Stopping. You stopped it.", "Stopping."),
            ]
        );
        assert_eq!(
            endings,
            [
                RunEnding::Done,
                RunEnding::SaidNo,
                RunEnding::Stopped,
                RunEnding::Failed,
                RunEnding::Done,
            ]
        );
        let done = listed
            .iter()
            .find(|run| run.run.as_str() == "done")
            .unwrap();
        assert_eq!(done.ended_at, Some(Timestamp(4_000)));
        let tried = listed
            .iter()
            .find(|run| run.run.as_str() == "tried")
            .unwrap();
        assert_eq!(
            tried.summary,
            RunSummary::Ended {
                outcome: RunEnding::Done,
                words: "Finished. Nothing was changed.".to_owned()
            }
        );

        // None of this needed a journal: with every entry gone, the list is
        // the same list.
        store.forget_the_journals();
        assert_eq!(
            now_or_panic(store.load(&RunId::from("done")))
                .unwrap()
                .entries,
            []
        );
        assert_eq!(
            now_or_panic(store.list_runs(&workflow, 100, None)).unwrap(),
            listed
        );
        assert_eq!(
            now_or_panic(store.count_runs(&workflow)).unwrap(),
            u64::try_from(journals.len()).unwrap()
        );
    }

    #[test]
    fn what_a_list_of_runs_says_is_small_and_saved_under_plain_names() {
        // A sentence of any length is cut to what an index keeps.
        let long = Outcome::StoppedByStep {
            step: StepId::from("end"),
            message: "word ".repeat(2_000),
        };
        let mut journal = started(one_step("notify.show"), "run-1", "p1", 1_000, false);
        let planned = journal.run_step();
        journal.write(RunEvent::finished(
            &planned,
            crate::workflows::Value::record([]),
        ));
        journal.write(RunEvent::Finished {
            outcome: long.clone(),
        });
        let index = RunIndex::of(&journal.state());
        let RunSummary::Ended { outcome, words } = &index.summary else {
            panic!("expected an ended run, got {:?}", index.summary);
        };
        assert_eq!(*outcome, RunEnding::SaidStop);
        assert!(long.words().len() > MAX_LISTED_WORDS_BYTES);
        assert_eq!(words.len(), MAX_LISTED_WORDS_BYTES);
        assert!(words.ends_with('…') && long.words().starts_with(words.trim_end_matches('…')));

        let listing = RunListing::of(&RunId::from("run-1"), &index).unwrap();
        let saved = serde_json::to_value(&listing).unwrap();
        assert_eq!(saved["summary"]["ended"]["outcome"], "said_stop");
        assert_eq!(saved["trigger"], "hand:p1");
        assert_eq!(saved["ended_at"], 1_000);
        assert_eq!(
            serde_json::from_value::<RunListing>(saved).unwrap(),
            listing
        );
        assert_eq!(
            serde_json::to_string(&RunSummary::InProgress {
                status: RunProgress::WaitingForAnswer
            })
            .unwrap(),
            r#"{"in_progress":{"status":"waiting_for_answer"}}"#
        );
        assert_eq!(
            serde_json::to_string(&listing.cursor()).unwrap(),
            r#"{"started_at":1000,"run":"run-1"}"#
        );
        // Each ending has its own word.
        let limit = Outcome::Stopped {
            why: StopReason::Limit {
                limit: crate::workflows::LimitHit::Steps,
            },
        };
        assert_eq!(RunEnding::of(&limit), RunEnding::ReachedLimit);
        let would_stop = |end: Outcome, would_stop_at: u32| Outcome::Trial {
            end: Box::new(end),
            would_stop_at,
        };
        // A trial that was shown to its end, with a step a real run would
        // stop at, does not read as one that went through.
        assert_eq!(
            RunEnding::of(&would_stop(Outcome::Done, 1)),
            RunEnding::WouldNotWork
        );
        assert_eq!(
            RunEnding::of(&would_stop(Outcome::Done, 0)),
            RunEnding::Done
        );
        assert_eq!(
            RunEnding::of(&would_stop(limit, 2)),
            RunEnding::ReachedLimit
        );
        // A journal that never started is no run to list.
        let nothing = RunIndex::of(&RunState::default());
        assert_eq!(nothing.summary, RunSummary::NotStarted);
        assert_eq!(RunListing::of(&RunId::from("run-1"), &nothing), None);
    }

    #[test]
    fn trying_a_workflow_uses_up_none_of_its_runs_and_none_of_its_events() {
        let store = MemoryStore::default();
        let definition = one_step("notify.show");
        // The same press id, once as a real run and once as a trial: the
        // store claims two different events, so neither is in the other's way.
        let real = started(definition.clone(), "run-1", "press-1", 1_000, false);
        let trial = started(definition.clone(), "try-1", "press-1", 1_000, true);
        keep(&store, &real);
        keep(&store, &trial);
        keep(
            &store,
            &started(definition.clone(), "try-2", "press-2", 2_000, true),
        );
        // What a limit on runs per day is held to counts the real run only.
        assert_eq!(
            now_or_panic(store.runs_started_since(&definition.id, Timestamp(0))).unwrap(),
            1
        );
        // Both are still listed, and resumed when Sovra starts.
        assert_eq!(now_or_panic(store.count_runs(&definition.id)).unwrap(), 3);
        assert_eq!(now_or_panic(store.runs_in_progress()).unwrap().len(), 3);
        let index = RunIndex::of(&trial.state());
        assert!(index.trial && !RunIndex::of(&real.state()).trial);
        assert_eq!(index.trigger, Some(TriggerEventId::trying("press-1")));
    }
}
