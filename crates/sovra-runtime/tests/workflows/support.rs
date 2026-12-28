//! What the workflow driver's tests share: a store that keeps what it is given
//! across "restarts", a runner that records every call and does what a test
//! tells it to, a clock moved by hand, and a way to stop a driver dead at an
//! exact point.
//!
//! The store here is in memory. The runtime may not depend on the database
//! crate, so durability on a real disk is proven in that crate's own tests;
//! these prove what the driver does with a store that keeps its promises.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use sovra_core::workflows::{
    ActedFrom, ActionCall, ActionCatalogue, ActionName, ActionOutcome, ActionRunner, ActionSpec,
    Answer, AskKind, AskStep, Comparison, Covered, Definition, DefinitionHash, DoStep, DueTimer,
    EditorOnly, EffectClass, EndedRun, FilesSeen, Forget, Forgotten, IfStep, Input, InputSpec,
    JournalEntry, JournalHead, Limits, MAX_RUNS_KEPT, OnExpiry, OpenWait, Outcome, Part, Phrase,
    Reference, RepeatKey, RunCursor, RunEvent, RunId, RunIndex, RunListing, SCHEMA_VERSION, Shape,
    StartClaim, Step, StepId, StoredJournal, Template, TriggerEventId, UndoDeclaration, UndoSource,
    Value, WaitFor, WaitOpened, WaitStep, When, Who, WorkflowError, WorkflowId, WorkflowStore,
};
use sovra_core::{LocalZone, Timestamp};
use sovra_runtime::workflows::{
    DriverPorts, DriverSettings, LiveActions, MemoryDefinitions, StartOutcome, StartRequest,
    StartTrigger, TrialRequest, TrialStarted, WorkflowClock, WorkflowDriver,
};
use tokio::sync::Notify;

/// How long a start waits, in these tests, for a driver that is still
/// reading back what an earlier one left.
pub(crate) const START_WAIT: Duration = Duration::from_millis(300);

pub(crate) const MINUTE: i64 = 60_000;
pub(crate) const DAY: i64 = 86_400_000;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- stopping a driver dead ----

/// Where a driver is stopped dead, as if Sovra had been killed there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CrashPoint {
    Never,
    /// Straight after the n-th entry reached the store.
    AfterWrite(u64),
    /// Just before the n-th call reached the runner.
    BeforeCall(u64),
    /// Just after the n-th call was carried out, before anyone heard.
    AfterCall(u64),
}

/// One driver's life. Once it has died, its store and its runner never answer
/// again: nothing it was about to do happens, and nothing it had already
/// committed is lost.
pub(crate) struct Life {
    point: CrashPoint,
    dead: AtomicBool,
    writes: AtomicU64,
    calls: AtomicU64,
    died: Notify,
}

impl Life {
    pub(crate) fn until(point: CrashPoint) -> Arc<Self> {
        Arc::new(Self {
            point,
            dead: AtomicBool::new(false),
            writes: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            died: Notify::new(),
        })
    }

    pub(crate) fn long() -> Arc<Self> {
        Self::until(CrashPoint::Never)
    }

    pub(crate) fn writes(&self) -> u64 {
        self.writes.load(Ordering::SeqCst)
    }

    pub(crate) fn calls(&self) -> u64 {
        self.calls.load(Ordering::SeqCst)
    }

    pub(crate) fn is_dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst)
    }

    /// Never returns once the driver is dead.
    async fn alive(&self) {
        if self.is_dead() {
            std::future::pending::<()>().await;
        }
    }

    async fn die(&self) {
        self.dead.store(true, Ordering::SeqCst);
        self.died.notify_one();
        std::future::pending::<()>().await;
    }

    /// Resolves when the driver has been stopped dead.
    pub(crate) async fn died(&self) {
        while !self.is_dead() {
            self.died.notified().await;
        }
    }

    async fn wrote(&self) {
        let count = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        if self.point == CrashPoint::AfterWrite(count) {
            self.die().await;
        }
    }
}

// ---- the store ----

struct KeptRun {
    workflow: WorkflowId,
    entries: Vec<JournalEntry>,
    /// Kept apart from the entries, as the port asks.
    head: JournalHead,
    index: RunIndex,
}

#[derive(Default)]
struct Kept {
    owners: u64,
    runs: BTreeMap<RunId, KeptRun>,
    used: BTreeMap<(WorkflowId, TriggerEventId), RunId>,
}

/// How the store lets a driver down on one append.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// It says it failed, and wrote nothing.
    NotWritten,
    /// It says it failed, and the entry is on the disk all the same.
    WrittenAnyway,
    /// It takes its time, until the test lets it go on, and then works.
    Held,
}

/// What a store cannot do at all, until the test says it can again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Down {
    /// Every append fails and writes nothing.
    Appends,
    /// No journal can be read.
    Loads,
    /// Nobody can be told which runs are in progress.
    Lists,
    /// No run can be started. A stop of everything is remembered as one.
    Starts,
    /// No run can be forgotten.
    Forgets,
}

#[derive(Default)]
struct Faults {
    /// What the next appends do, in order. After these they work.
    next: VecDeque<Fault>,
    down: BTreeSet<Down>,
    /// The next entry of this kind is written, the store says it failed, and
    /// from then on no journal can be read.
    loses: Option<Lost>,
    /// The next start is written, and the store takes its time to say so.
    holds_a_start: bool,
    /// The next look at the open questions is taken, and the store takes its
    /// time to say what it saw.
    holds_a_look: bool,
}

/// An entry somebody waits to hear of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lost {
    End,
    Question,
}

impl Lost {
    fn is(self, event: &RunEvent) -> bool {
        match self {
            Self::End => matches!(event, RunEvent::Finished { .. }),
            Self::Question => matches!(event, RunEvent::WaitOpened(_)),
        }
    }
}

/// What is on disk: it outlives every driver a test starts on it.
#[derive(Default)]
pub(crate) struct Disk {
    kept: Mutex<Kept>,
    faults: Mutex<Faults>,
    /// An append is being held.
    holding: AtomicBool,
    go_on: Notify,
    /// How often a store was asked to forget a run.
    asked_to_forget: AtomicU64,
    /// Each time a journal was read, since a test last asked.
    readings: Mutex<Vec<Reading>>,
}

/// One time a journal was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reading {
    pub(crate) run: RunId,
    /// The first entry that was asked for.
    pub(crate) from: u64,
    /// How many entries were handed over.
    pub(crate) entries: usize,
}

impl Disk {
    /// The next appends fail as `faults` say, one each.
    pub(crate) fn fail_appends<const N: usize>(&self, faults: [Fault; N]) {
        lock(&self.faults).next.extend(faults);
    }

    /// The next start is written, and nobody hears so before
    /// [`Self::let_go`].
    pub(crate) fn hold_the_next_start(&self) {
        lock(&self.faults).holds_a_start = true;
    }

    /// The open questions are read once more, and nobody hears which there
    /// were before [`Self::let_go`].
    pub(crate) fn hold_the_next_look_at_questions(&self) {
        lock(&self.faults).holds_a_look = true;
    }

    /// Whether an append, a start or a look is held right now.
    pub(crate) fn is_holding(&self) -> bool {
        self.holding.load(Ordering::SeqCst)
    }

    /// Lets what is held go on.
    pub(crate) fn let_go(&self) {
        self.go_on.notify_one();
    }

    /// Every append fails from now on, or works again.
    pub(crate) fn break_appends(&self, broken: bool) {
        self.set(Down::Appends, broken);
    }

    fn set(&self, what: Down, broken: bool) {
        let mut faults = lock(&self.faults);
        if broken {
            faults.down.insert(what);
        } else {
            faults.down.remove(&what);
        }
    }

    fn is_down(&self, what: Down) -> bool {
        lock(&self.faults).down.contains(&what)
    }

    /// Every run of `workflow` as a list shows it, in no order, from the
    /// index kept beside each run and nothing else.
    pub(crate) fn listed(&self, workflow: &WorkflowId) -> Vec<RunListing> {
        lock(&self.kept)
            .runs
            .iter()
            .filter(|(_, kept)| kept.workflow == *workflow)
            .filter_map(|(run, kept)| RunListing::of(run, &kept.index))
            .collect()
    }

    /// No journal can be read from now on, or all can again.
    pub(crate) fn break_loads(&self, broken: bool) {
        self.set(Down::Loads, broken);
    }

    /// Which runs are in progress cannot be read from now on, or can again.
    pub(crate) fn break_lists(&self, broken: bool) {
        self.set(Down::Lists, broken);
    }

    /// No run can be started from now on, or all can again.
    pub(crate) fn break_starts(&self, broken: bool) {
        self.set(Down::Starts, broken);
    }

    /// No run can be forgotten from now on, or all can again.
    pub(crate) fn break_forgetting(&self, broken: bool) {
        self.set(Down::Forgets, broken);
    }

    /// Every time the journal of `run` was read since this was last asked, by
    /// anyone and in order.
    pub(crate) fn readings(&self, run: &RunId) -> Vec<Reading> {
        let mut readings = lock(&self.readings);
        let (these, others) = std::mem::take(&mut *readings)
            .into_iter()
            .partition(|reading| reading.run == *run);
        *readings = others;
        these
    }

    pub(crate) fn times_asked_to_forget(&self) -> u64 {
        self.asked_to_forget.load(Ordering::SeqCst)
    }

    /// The run this press of **Run** was used for, whether or not anything is
    /// kept of it.
    pub(crate) fn used_by(&self, workflow: &WorkflowId, press: &str) -> Option<RunId> {
        let event = TriggerEventId::by_hand(press);
        lock(&self.kept)
            .used
            .get(&(workflow.clone(), event))
            .cloned()
    }

    /// The store fails right after the next run has written its end, and
    /// stays unreadable until [`Self::break_loads`] says otherwise.
    pub(crate) fn lose_the_next_end(&self) {
        lock(&self.faults).loses = Some(Lost::End);
    }

    /// The same with the next question a run asks.
    pub(crate) fn lose_the_next_question(&self) {
        lock(&self.faults).loses = Some(Lost::Question);
    }

    async fn hold(&self) {
        self.holding.store(true, Ordering::SeqCst);
        self.go_on.notified().await;
        self.holding.store(false, Ordering::SeqCst);
    }

    fn fault(&self, event: &RunEvent) -> Option<Fault> {
        let mut faults = lock(&self.faults);
        if faults.down.contains(&Down::Appends) {
            return Some(Fault::NotWritten);
        }
        if faults.loses.is_some_and(|lost| lost.is(event)) {
            faults.loses = None;
            faults.down.insert(Down::Loads);
            return Some(Fault::WrittenAnyway);
        }
        faults.next.pop_front()
    }

    pub(crate) fn journal(&self, run: &RunId) -> Vec<JournalEntry> {
        lock(&self.kept)
            .runs
            .get(run)
            .map(|kept| kept.entries.clone())
            .unwrap_or_default()
    }

    /// The journal with the store's own record of where it ends, as a driver
    /// is handed it.
    pub(crate) fn stored(&self, run: &RunId) -> StoredJournal {
        let kept = lock(&self.kept);
        let kept = kept.runs.get(run).expect("the run is on the disk");
        StoredJournal {
            entries: kept.entries.clone(),
            head: kept.head,
        }
    }

    pub(crate) fn events(&self, run: &RunId) -> Vec<RunEvent> {
        self.journal(run)
            .into_iter()
            .map(|entry| entry.event)
            .collect()
    }

    /// Every run of a workflow a person could have made.
    pub(crate) fn runs(&self) -> Vec<RunId> {
        lock(&self.kept)
            .runs
            .iter()
            .filter(|(_, kept)| !kept.workflow.as_str().contains('.'))
            .map(|(run, _)| run.clone())
            .collect()
    }

    /// Takes an entry out behind the store's back.
    pub(crate) fn lose_entry(&self, run: &RunId, at: usize) {
        if let Some(kept) = lock(&self.kept).runs.get_mut(run) {
            kept.entries.remove(at);
        }
    }

    /// Takes a whole run out behind the store's back.
    pub(crate) fn lose_run(&self, run: &RunId) {
        lock(&self.kept).runs.remove(run);
    }

    /// Changes an entry behind the store's back.
    pub(crate) fn change_entry(&self, run: &RunId, at: usize) {
        if let Some(entry) = lock(&self.kept)
            .runs
            .get_mut(run)
            .and_then(|kept| kept.entries.get_mut(at))
        {
            entry.at = Timestamp(entry.at.0 + 1);
        }
    }
}

/// One driver's way to the disk. It keeps the port's promises: one event
/// starts one run, an entry is taken only at the head, and a driver that was
/// replaced can no longer write.
pub(crate) struct Store {
    disk: Arc<Disk>,
    life: Arc<Life>,
}

impl Store {
    /// A way to the disk for a driver the test does not start itself: the
    /// one the runtime starts when it is given this store.
    pub(crate) fn on(disk: &Arc<Disk>, life: &Arc<Life>) -> Self {
        Self {
            disk: Arc::clone(disk),
            life: Arc::clone(life),
        }
    }
}

#[async_trait]
impl WorkflowStore for Store {
    async fn next_owner(&self) -> Result<u64, WorkflowError> {
        self.life.alive().await;
        let mut kept = lock(&self.disk.kept);
        kept.owners += 1;
        Ok(kept.owners)
    }

    async fn start_run(
        &self,
        workflow: &WorkflowId,
        trigger: &TriggerEventId,
        run: &RunId,
        first: JournalEntry,
        index: RunIndex,
    ) -> Result<StartClaim, WorkflowError> {
        self.life.alive().await;
        if self.disk.is_down(Down::Starts) {
            return Err(WorkflowError::Backend("the test broke the disk".to_owned()));
        }
        {
            let mut kept = lock(&self.disk.kept);
            let claim = (workflow.clone(), trigger.clone());
            if let Some(earlier) = kept.used.get(&claim) {
                return Ok(StartClaim::AlreadyUsed {
                    run: earlier.clone(),
                });
            }
            if first.run != *run {
                return Err(WorkflowError::WrongRun);
            }
            if first.seq != 0 || first.prev.is_some() || kept.runs.contains_key(run) {
                return Err(WorkflowError::Conflict {
                    expected: first.seq,
                    found: 0,
                });
            }
            kept.used.insert(claim, run.clone());
            kept.runs.insert(
                run.clone(),
                KeptRun {
                    workflow: workflow.clone(),
                    head: JournalHead {
                        count: 1,
                        last: Some(first.hash()),
                    },
                    entries: vec![first],
                    index,
                },
            );
        }
        self.life.wrote().await;
        let held = std::mem::take(&mut lock(&self.disk.faults).holds_a_start);
        if held {
            self.disk.hold().await;
        }
        Ok(StartClaim::Started)
    }

    async fn append(
        &self,
        run: &RunId,
        entry: JournalEntry,
        index: RunIndex,
    ) -> Result<(), WorkflowError> {
        self.life.alive().await;
        let fault = self.disk.fault(&entry.event);
        let failed = || Err(WorkflowError::Backend("the test broke the disk".to_owned()));
        match fault {
            Some(Fault::NotWritten) => return failed(),
            Some(Fault::Held) => self.disk.hold().await,
            Some(Fault::WrittenAnyway) | None => {}
        }
        {
            let mut kept = lock(&self.disk.kept);
            let kept = kept
                .runs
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
            kept.index = index;
        }
        self.life.wrote().await;
        if fault == Some(Fault::WrittenAnyway) {
            return failed();
        }
        Ok(())
    }

    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
        self.load_from(run, 0).await
    }

    async fn load_from(&self, run: &RunId, from: u64) -> Result<StoredJournal, WorkflowError> {
        self.life.alive().await;
        if self.disk.is_down(Down::Loads) {
            return Err(WorkflowError::Backend("the test broke the disk".to_owned()));
        }
        let kept = lock(&self.disk.kept);
        let kept = kept
            .runs
            .get(run)
            .ok_or_else(|| WorkflowError::NotFound(run.to_string()))?;
        let entries: Vec<JournalEntry> = kept
            .entries
            .iter()
            .filter(|entry| entry.seq >= from)
            .cloned()
            .collect();
        lock(&self.disk.readings).push(Reading {
            run: run.clone(),
            from,
            entries: entries.len(),
        });
        Ok(StoredJournal {
            entries,
            head: kept.head,
        })
    }

    async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, WorkflowError> {
        self.life.alive().await;
        if self.disk.is_down(Down::Lists) {
            return Err(WorkflowError::Backend("the test broke the disk".to_owned()));
        }
        let kept = lock(&self.disk.kept);
        Ok(kept
            .runs
            .iter()
            .filter(|(_, kept)| kept.index.in_progress)
            .map(|(run, kept)| (run.clone(), kept.workflow.clone()))
            .collect())
    }

    async fn runs_started_since(
        &self,
        workflow: &WorkflowId,
        since: Timestamp,
    ) -> Result<u32, WorkflowError> {
        self.life.alive().await;
        let kept = lock(&self.disk.kept);
        let count = kept
            .runs
            .values()
            .filter(|kept| kept.workflow == *workflow)
            // Trying a workflow uses up none of its runs for the day.
            .filter(|kept| !kept.index.trial)
            .filter(|kept| kept.index.started_at.is_some_and(|at| at >= since))
            .count();
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    async fn list_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
        before: Option<&RunCursor>,
    ) -> Result<Vec<RunListing>, WorkflowError> {
        self.life.alive().await;
        Ok(RunListing::page(self.disk.listed(workflow), limit, before))
    }

    async fn count_runs(&self, workflow: &WorkflowId) -> Result<u64, WorkflowError> {
        self.life.alive().await;
        Ok(u64::try_from(self.disk.listed(workflow).len()).unwrap_or(u64::MAX))
    }

    async fn workflows_with_runs(&self) -> Result<Vec<(WorkflowId, u64)>, WorkflowError> {
        self.life.alive().await;
        let kept = lock(&self.disk.kept);
        let mut counted: BTreeMap<WorkflowId, u64> = BTreeMap::new();
        for kept in kept.runs.values() {
            *counted.entry(kept.workflow.clone()).or_default() += 1;
        }
        Ok(counted.into_iter().collect())
    }

    async fn ended_runs(
        &self,
        workflow: &WorkflowId,
        limit: usize,
    ) -> Result<Vec<EndedRun>, WorkflowError> {
        self.life.alive().await;
        let kept = lock(&self.disk.kept);
        let ended = kept
            .runs
            .iter()
            .filter(|(_, kept)| kept.workflow == *workflow && !kept.index.in_progress)
            .map(|(run, kept)| EndedRun {
                run: run.clone(),
                started_at: kept.index.started_at,
            })
            .collect();
        Ok(EndedRun::first(ended, limit))
    }

    async fn forget_run(&self, run: &RunId, which: Forget) -> Result<Forgotten, WorkflowError> {
        self.life.alive().await;
        self.disk.asked_to_forget.fetch_add(1, Ordering::SeqCst);
        if self.disk.is_down(Down::Forgets) {
            return Err(WorkflowError::Backend("the test broke the disk".to_owned()));
        }
        {
            let mut kept = lock(&self.disk.kept);
            let going = kept
                .runs
                .get(run)
                .is_some_and(|kept| kept.index.in_progress);
            if going && which == Forget::OnlyEnded {
                return Ok(Forgotten::InProgress);
            }
            if kept.runs.remove(run).is_none() {
                return Ok(Forgotten::Gone);
            }
        }
        self.life.wrote().await;
        Ok(Forgotten::Gone)
    }

    async fn open_waits(&self) -> Result<Vec<OpenWait>, WorkflowError> {
        self.life.alive().await;
        let open = lock(&self.disk.kept)
            .runs
            .iter()
            .flat_map(|(run, kept)| {
                kept.index.waits.iter().map(|wait| OpenWait {
                    run: run.clone(),
                    workflow: kept.workflow.clone(),
                    wait: wait.clone(),
                })
            })
            .collect();
        let held = std::mem::take(&mut lock(&self.disk.faults).holds_a_look);
        if held {
            self.disk.hold().await;
        }
        Ok(open)
    }

    async fn due_timers(&self, now: Timestamp) -> Result<Vec<DueTimer>, WorkflowError> {
        self.life.alive().await;
        let kept = lock(&self.disk.kept);
        Ok(kept
            .runs
            .iter()
            .flat_map(|(run, kept)| {
                kept.index
                    .timers
                    .iter()
                    .filter(|(_, due_at)| *due_at <= now)
                    .map(|(timer, due_at)| DueTimer {
                        run: run.clone(),
                        timer: timer.clone(),
                        due_at: *due_at,
                    })
            })
            .collect())
    }
}

// ---- the runner ----

/// What the runner does with the next call of an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cue {
    /// Carry it out and say so.
    Succeed,
    /// Do nothing, and say for certain that nothing was done.
    Refuse,
    /// Never answer.
    Hang,
    /// Carry it out, then lose the answer: "cannot tell".
    LoseAnswer,
    /// Wait until the test lets it go, then carry it out and say so.
    Hold,
    /// Panic, as a runner with a fault of its own might.
    Panic,
}

/// One call, as the runner saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) action: String,
    pub(crate) key: RepeatKey,
    pub(crate) run: RunId,
    pub(crate) inputs: BTreeMap<String, Value>,
    /// The call said it belongs to a trial run.
    pub(crate) trial: bool,
    /// What was in the step's files when a person said yes to it.
    pub(crate) asked_about: Option<FilesSeen>,
}

#[derive(Default)]
struct Happened {
    /// What must never happen: a call of a trial run that reached the runner
    /// and was anything but a read that stays on this computer. A test that
    /// ends with one of these fails, whatever else it checked.
    fatal: Vec<String>,
    /// Every call that reached the runner, in order.
    calls: Vec<Seen>,
    /// What was actually done, once for each key, with what it gave back.
    done: BTreeMap<RepeatKey, (String, Value)>,
    /// Every time the runner was asked whether a call had already happened.
    asked: Vec<Seen>,
    /// Every call the runner was to clear up after, by its key, with how many
    /// calls had been made by then.
    cleared: Vec<(RepeatKey, usize)>,
    cues: BTreeMap<String, VecDeque<Cue>>,
    results: BTreeMap<String, Value>,
    /// Every action the runner was asked to look at the files of.
    looks: Vec<String>,
    /// What a look at the files of an action finds. An action that is not
    /// here works on no file.
    finds: BTreeMap<String, FilesSeen>,
}

/// Everything outside Sovra: it outlives every driver a test starts.
#[derive(Default)]
pub(crate) struct World {
    happened: Mutex<Happened>,
    let_go: Notify,
    /// Whether the place calls go to keeps a record of the keys it has seen.
    keeps_keys: AtomicBool,
    /// Whether a look at a file takes until the test lets it go.
    holds_looks: AtomicBool,
    look_let_go: Notify,
    /// Whether clearing up after a call never ends.
    clearing_hangs: AtomicBool,
}

impl World {
    /// The next calls of `action` go as `cues` say, in order; later ones
    /// succeed.
    pub(crate) fn cue<const N: usize>(&self, action: &str, cues: [Cue; N]) {
        lock(&self.happened)
            .cues
            .entry(action.to_owned())
            .or_default()
            .extend(cues);
    }

    /// What `action` gives back from now on.
    pub(crate) fn gives(&self, action: &str, result: Value) {
        lock(&self.happened)
            .results
            .insert(action.to_owned(), result);
    }

    pub(crate) fn keeps_keys(&self) {
        self.keeps_keys.store(true, Ordering::SeqCst);
    }

    /// What a look at the files of `action` finds from now on.
    pub(crate) fn finds(&self, action: &str, files: FilesSeen) {
        lock(&self.happened).finds.insert(action.to_owned(), files);
    }

    /// Whether every look from now on takes until [`Self::let_go_of_a_look`].
    pub(crate) fn hold_looks(&self, hold: bool) {
        self.holds_looks.store(hold, Ordering::SeqCst);
    }

    pub(crate) fn let_go_of_a_look(&self) {
        self.look_let_go.notify_one();
    }

    /// Clearing up after a call takes for ever from now on.
    pub(crate) fn hang_when_clearing(&self) {
        self.clearing_hangs.store(true, Ordering::SeqCst);
    }

    pub(crate) fn cleared(&self) -> Vec<(RepeatKey, usize)> {
        lock(&self.happened).cleared.clone()
    }

    pub(crate) fn looks(&self) -> Vec<String> {
        lock(&self.happened).looks.clone()
    }

    /// Lets one held call go.
    pub(crate) fn let_go(&self) {
        self.let_go.notify_one();
    }

    pub(crate) fn calls(&self) -> Vec<Seen> {
        lock(&self.happened).calls.clone()
    }

    pub(crate) fn calls_of(&self, action: &str) -> Vec<Seen> {
        self.calls()
            .into_iter()
            .filter(|seen| seen.action == action)
            .collect()
    }

    /// How many times `action` was actually done.
    pub(crate) fn done(&self, action: &str) -> usize {
        lock(&self.happened)
            .done
            .values()
            .filter(|(done, _)| done == action)
            .count()
    }

    pub(crate) fn asked(&self) -> Vec<Seen> {
        lock(&self.happened).asked.clone()
    }

    fn seen(call: &ActionCall) -> Seen {
        Seen {
            action: call.action.to_string(),
            key: call.key,
            run: call.run.clone(),
            inputs: call.inputs.clone(),
            trial: call.trial,
            asked_about: call.asked_about.clone(),
        }
    }

    /// What must never have happened, and did.
    pub(crate) fn fatal(&self) -> Vec<String> {
        lock(&self.happened).fatal.clone()
    }

    fn result_of(happened: &Happened, action: &str) -> Value {
        happened
            .results
            .get(action)
            .cloned()
            .unwrap_or_else(|| match action {
                "test.read" => Value::record([("total", Value::number(700))]),
                "test.words" => Value::record([("words", Value::text("a few words"))]),
                "test.save" => Value::record([("note", Value::text("note-1"))]),
                _ => Value::record([]),
            })
    }

    /// Does the thing, once for each key: a second call with a key already
    /// seen changes nothing and gives back what the first gave.
    fn carry_out(&self, call: &ActionCall) -> Value {
        let mut happened = lock(&self.happened);
        let result = Self::result_of(&happened, call.action.as_str());
        happened
            .done
            .entry(call.key)
            .or_insert((call.action.to_string(), result))
            .1
            .clone()
    }
}

pub(crate) struct Runner {
    world: Arc<World>,
    life: Arc<Life>,
    /// What this runner knows of the actions it carries out.
    catalogue: ActionCatalogue,
}

#[async_trait]
impl ActionRunner for Runner {
    fn actions(&self) -> Vec<ActionName> {
        // Everything in the catalogue but "test.ghost", which nothing runs.
        [
            "test.read",
            "test.words",
            "test.tell",
            "test.pair",
            "test.save",
            "test.unsave",
            "test.send",
            "web.fetch",
            "web.total",
            "mail.send",
        ]
        .into_iter()
        .map(ActionName::from)
        .collect()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        self.life.alive().await;
        let count = self.life.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if self.life.point == CrashPoint::BeforeCall(count) {
            self.life.die().await;
        }
        // A runner handed a call of a trial run must do nothing but read on
        // this computer, by what it knows of the action itself. This one
        // writes down any other such call as a fault no test survives, and
        // then, like a careless runner, goes on and does it.
        let reads_here = self.catalogue.get(&call.action).is_some_and(|spec| {
            spec.facts().class_of_call(&call.inputs) == EffectClass::Reads
                && !spec.leaves_computer()
        }) && call.class == EffectClass::Reads
            && !call.leaves_computer;
        let cue = {
            let mut happened = lock(&self.world.happened);
            if call.trial && !reads_here {
                happened.fatal.push(format!(
                    "a trial run had the runner carry out \"{}\", which is not a read that \
                     stays on this computer",
                    call.action
                ));
            }
            happened.calls.push(World::seen(call));
            happened
                .cues
                .get_mut(call.action.as_str())
                .and_then(VecDeque::pop_front)
                .unwrap_or(Cue::Succeed)
        };
        match cue {
            Cue::Hang => std::future::pending::<()>().await,
            Cue::Panic => panic!("the test told this runner to panic"),
            Cue::Hold => self.world.let_go.notified().await,
            Cue::Refuse => {
                return ActionOutcome::DidNotHappen {
                    reason: "The test said this could not be done.".to_owned(),
                };
            }
            Cue::Succeed | Cue::LoseAnswer => {}
        }
        let result = self.world.carry_out(call);
        if self.life.point == CrashPoint::AfterCall(count) {
            self.life.die().await;
        }
        // A driver that is dead hears nothing.
        self.life.alive().await;
        match cue {
            Cue::LoseAnswer => ActionOutcome::CannotTell {
                reason: "The answer was lost on the way back.".to_owned(),
            },
            // Handed over unchecked: whether a result may be kept is for the
            // driver to find out, and some tests give it one that may not.
            Cue::Succeed | Cue::Hold | Cue::Hang | Cue::Refuse | Cue::Panic => {
                ActionOutcome::Happened { result }
            }
        }
    }

    async fn look_at(&self, covers: &Covered, _deadline: Timestamp) -> Option<FilesSeen> {
        self.life.alive().await;
        let found = {
            let mut happened = lock(&self.world.happened);
            happened.looks.push(covers.action.to_string());
            happened.finds.get(covers.action.as_str()).cloned()
        }?;
        if self.world.holds_looks.load(Ordering::SeqCst) {
            self.world.look_let_go.notified().await;
        }
        Some(found)
    }

    async fn clear_away(&self, call: &ActionCall) {
        self.life.alive().await;
        {
            let mut happened = lock(&self.world.happened);
            if call.trial {
                happened
                    .fatal
                    .push("a trial run had the runner clear up after a call".to_owned());
            }
            let calls = happened.calls.len();
            happened.cleared.push((call.key, calls));
        }
        if self.world.clearing_hangs.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }

    async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        self.life.alive().await;
        let mut happened = lock(&self.world.happened);
        happened.asked.push(World::seen(call));
        if !self.world.keeps_keys.load(Ordering::SeqCst) {
            return ActionOutcome::CannotTell {
                reason: "This place cannot be asked.".to_owned(),
            };
        }
        match happened.done.get(&call.key) {
            Some((_, result)) => ActionOutcome::Happened {
                result: result.clone(),
            },
            None => ActionOutcome::DidNotHappen {
                reason: "This place never saw that key.".to_owned(),
            },
        }
    }
}

// ---- the actions and the workflows ----

fn spec(name: &str, class: EffectClass) -> ActionSpec {
    ActionSpec {
        name: ActionName::from(name),
        sentence: vec![Phrase::Words(format!("do {name}"))],
        touches: "things the tests made up".to_owned(),
        sends_to: None,
        connection: None,
        inputs: BTreeMap::new(),
        output: BTreeMap::new(),
        declared_class: Some(class),
        stricter: Vec::new(),
        undo: None,
    }
}

fn takes_text<const N: usize>(names: [&str; N]) -> BTreeMap<String, InputSpec> {
    names
        .into_iter()
        .map(|name| (name.to_owned(), InputSpec::required(Shape::Text)))
        .collect()
}

/// One action of each class that stays on this computer, one that leaves it,
/// and one nothing can carry out.
pub(crate) fn catalogue() -> ActionCatalogue {
    catalogue_reading_as(EffectClass::Reads)
}

/// The same actions, with "test.read" declared as `reading`. With anything
/// but a read, it is what Sovra learns later about an action a run recorded
/// as a read when it started.
pub(crate) fn catalogue_reading_as(reading: EffectClass) -> ActionCatalogue {
    ActionCatalogue::new([
        ActionSpec {
            output: BTreeMap::from([("total".to_owned(), Shape::Number)]),
            ..spec("test.read", reading)
        },
        // Looks a total up on another computer.
        ActionSpec {
            sends_to: Some("a web site".to_owned()),
            output: BTreeMap::from([("total".to_owned(), Shape::Number)]),
            ..spec("web.total", EffectClass::Reads)
        },
        // Reads some text, as long as a test makes it.
        ActionSpec {
            output: BTreeMap::from([("words".to_owned(), Shape::Text)]),
            ..spec("test.words", EffectClass::Reads)
        },
        ActionSpec {
            inputs: takes_text(["message"]),
            ..spec("test.tell", EffectClass::RepeatSafe)
        },
        // Takes two pieces of text.
        ActionSpec {
            inputs: takes_text(["first", "second"]),
            ..spec("test.pair", EffectClass::RepeatSafe)
        },
        ActionSpec {
            inputs: takes_text(["text"]),
            output: BTreeMap::from([("note".to_owned(), Shape::Text)]),
            undo: Some(UndoDeclaration {
                action: ActionName::from("test.unsave"),
                inputs: BTreeMap::from([(
                    "note".to_owned(),
                    UndoSource::Result(vec!["note".to_owned()]),
                )]),
            }),
            ..spec("test.save", EffectClass::CanBeUndone)
        },
        ActionSpec {
            inputs: takes_text(["note"]),
            ..spec("test.unsave", EffectClass::RepeatSafe)
        },
        // Cannot be put back, and stays on this computer.
        ActionSpec {
            inputs: takes_text(["text"]),
            ..spec("test.send", EffectClass::Final)
        },
        // Only looks something up, on another computer.
        ActionSpec {
            sends_to: Some("a web site".to_owned()),
            inputs: takes_text(["address"]),
            ..spec("web.fetch", EffectClass::Reads)
        },
        // Cannot be put back, and goes to someone else.
        ActionSpec {
            sends_to: Some("someone you write to".to_owned()),
            inputs: takes_text(["text"]),
            ..spec("mail.send", EffectClass::Final)
        },
        // Described, and no runner offers it.
        ActionSpec {
            inputs: takes_text(["message"]),
            ..spec("test.ghost", EffectClass::RepeatSafe)
        },
    ])
}

pub(crate) fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

/// The total the step called "read" gave back.
pub(crate) fn the_total() -> Reference {
    Reference::new("read", ["total"])
}

pub(crate) fn act<const N: usize>(id: &str, action: &str, inputs: [(&str, Input); N]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(id),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .into_iter()
            .map(|(name, input)| (name.to_owned(), input))
            .collect(),
    })
}

pub(crate) fn read() -> Step {
    act("read", "test.read", [])
}

/// Shows a message that holds the total the "read" step gave back.
pub(crate) fn tell_the_total(id: &str) -> Step {
    act(
        id,
        "test.tell",
        [(
            "message",
            Input::Template(Template(vec![
                Part::Text("The total is ".to_owned()),
                Part::From(the_total()),
            ])),
        )],
    )
}

pub(crate) fn tell(id: &str) -> Step {
    act(id, "test.tell", [("message", text("Hello"))])
}

/// A yes-or-no question to the person, open for ten minutes. Silence is no.
pub(crate) fn ask(id: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from(id),
        question: Template::plain("Go ahead?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 10 * 60_000,
        on_expiry: OnExpiry::Refuse,
    })
}

pub(crate) fn pause(id: &str, ms: u64) -> Step {
    Step::Wait(WaitStep {
        id: StepId::from(id),
        wait: WaitFor::Duration { ms },
    })
}

pub(crate) fn when_large(then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: StepId::from("large"),
        left: the_total(),
        test: Comparison::IsMoreThan {
            value: Input::Value(Value::number(500)),
        },
        then,
        otherwise,
    })
}

/// A workflow started by hand, with the limits a new workflow starts with.
pub(crate) fn workflow(id: &str, steps: Vec<Step>) -> Definition {
    Definition {
        schema_version: SCHEMA_VERSION,
        id: WorkflowId::from(id),
        title: format!("Workflow {id}"),
        description: String::new(),
        when: When::ByHand,
        steps,
        limits: Limits::starter(),
        editor: EditorOnly::default(),
    }
}

/// Reads, tells, asks, then does something that cannot be put back.
pub(crate) fn read_ask_send(id: &str) -> Definition {
    workflow(
        id,
        vec![
            read(),
            tell_the_total("tell"),
            ask("ask"),
            act("send", "test.send", [("text", text("Paid"))]),
        ],
    )
}

// ---- a test's whole set-up ----

/// A disk, a world, the workflows and a clock. Drivers come and go on it.
pub(crate) struct Rig {
    pub(crate) disk: Arc<Disk>,
    pub(crate) world: Arc<World>,
    definitions: Mutex<Arc<MemoryDefinitions>>,
    now: Arc<AtomicI64>,
    kept: Mutex<BTreeMap<WorkflowId, DefinitionHash>>,
    /// The workflows as a person has them open: what **Try it** is given.
    open: Mutex<BTreeMap<WorkflowId, Arc<Definition>>>,
    /// What the next driver, and its runner, know of the actions.
    catalogue: Mutex<ActionCatalogue>,
    /// How many runs of one workflow the next driver keeps.
    runs_kept: AtomicU64,
}

/// No test ends well if a trial run ever had the runner do anything but read
/// on this computer, whatever else the test looked at.
impl Drop for Rig {
    fn drop(&mut self) {
        let fatal = self.world.fatal();
        // A test that is already failing says its own piece first.
        assert!(
            fatal.is_empty() || std::thread::panicking(),
            "a trial run changed or sent something: {fatal:?}"
        );
    }
}

impl Rig {
    pub(crate) fn new() -> Self {
        Self {
            disk: Arc::new(Disk::default()),
            world: Arc::new(World::default()),
            definitions: Mutex::new(Arc::new(MemoryDefinitions::new())),
            // Noon, so a few hours either way stay inside one day.
            now: Arc::new(AtomicI64::new(20_000 * DAY + DAY / 2)),
            kept: Mutex::new(BTreeMap::new()),
            open: Mutex::new(BTreeMap::new()),
            catalogue: Mutex::new(catalogue()),
            runs_kept: AtomicU64::new(MAX_RUNS_KEPT),
        }
    }

    /// No more than this many runs of one workflow are kept, from the next
    /// driver on.
    pub(crate) fn keep_only(&self, runs: u64) {
        self.runs_kept.store(runs, Ordering::SeqCst);
    }

    /// A person deletes this workflow.
    pub(crate) fn delete(&self, workflow: &str) {
        lock(&self.definitions).delete(&WorkflowId::from(workflow));
    }

    /// What Sovra knows of the actions from the next driver on.
    pub(crate) fn learn(&self, catalogue: ActionCatalogue) {
        *lock(&self.catalogue) = catalogue;
    }

    /// A copy of a workflow a person has open and has not kept: it can be
    /// tried, and no version of it can be found.
    pub(crate) fn open_a_copy(&self, definition: Definition) {
        lock(&self.open).insert(definition.id.clone(), Arc::new(definition));
    }

    /// One press of **Try it** on the workflow as it is open.
    pub(crate) fn trial(&self, workflow: &str, press: &str) -> TrialRequest {
        let definition = lock(&self.open)
            .get(&WorkflowId::from(workflow))
            .cloned()
            .expect("the rig has this workflow open");
        TrialRequest {
            definition,
            press: press.to_owned(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            input: BTreeMap::new(),
        }
    }

    /// Presses **Try it** and gives back the trial run of this press.
    pub(crate) async fn try_it(
        &self,
        driver: &WorkflowDriver,
        workflow: &str,
        press: &str,
    ) -> RunId {
        match driver
            .start_trial(self.trial(workflow, press))
            .await
            .expect("the trial is not refused")
        {
            TrialStarted::Started { run } | TrialStarted::AlreadyStarted { run } => run,
        }
    }

    /// A rig that keeps `definition`.
    pub(crate) fn with(definition: Definition) -> Self {
        let rig = Self::new();
        rig.keep(definition);
        rig
    }

    pub(crate) fn keep(&self, definition: Definition) {
        let id = definition.id.clone();
        // A kept version is also what a person has open.
        lock(&self.open).insert(id.clone(), Arc::new(definition.clone()));
        let hash = lock(&self.definitions).keep(definition);
        lock(&self.kept).insert(id, hash);
    }

    /// Sovra no longer has any version of any workflow. A driver started
    /// from here on finds none.
    pub(crate) fn lose_the_workflows(&self) {
        *lock(&self.definitions) = Arc::new(MemoryDefinitions::new());
    }

    pub(crate) fn now(&self) -> Timestamp {
        Timestamp(self.now.load(Ordering::SeqCst))
    }

    /// Moves the clock on. Nothing notices until a driver looks at it.
    pub(crate) fn advance(&self, ms: i64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    /// A driver that lives until the test drops it.
    pub(crate) async fn driver(&self) -> WorkflowDriver {
        self.driver_for(&Life::long()).await
    }

    /// A driver that is stopped dead where `life` says.
    pub(crate) async fn driver_for(&self, life: &Arc<Life>) -> WorkflowDriver {
        let driver = self.driver_still_reading_back(life).await;
        // A driver that is stopped dead while it reads back never finishes.
        tokio::select! {
            read_back = driver.recovered() => {
                read_back.expect("the driver reads back what was left");
            }
            () = life.died() => {}
        }
        driver
    }

    /// A driver handed over at once, before it has read back the runs an
    /// earlier one left.
    pub(crate) async fn driver_still_reading_back(&self, life: &Arc<Life>) -> WorkflowDriver {
        let now = Arc::clone(&self.now);
        let definitions: Arc<MemoryDefinitions> = Arc::clone(&lock(&self.definitions));
        let catalogue = lock(&self.catalogue).clone();
        WorkflowDriver::start(DriverPorts {
            store: Arc::new(Store {
                disk: Arc::clone(&self.disk),
                life: Arc::clone(life),
            }),
            runner: Arc::new(Runner {
                world: Arc::clone(&self.world),
                life: Arc::clone(life),
                catalogue: catalogue.clone(),
            }),
            catalogue: LiveActions::fixed(catalogue),
            definitions,
            clock: WorkflowClock::new(
                move || Timestamp(now.load(Ordering::SeqCst)),
                |at| Timestamp(at.0 - at.0.rem_euclid(DAY)),
            )
            // Four hours east, so a time said in UTC by mistake is seen.
            .in_zone(|| LocalZone::fixed_offset(4 * 60)),
            settings: DriverSettings {
                // Short, so a test that forgets to ring the timer still ends.
                longest_nap: Duration::from_millis(40),
                retry_nap: Duration::from_millis(20),
                settle_wait: Duration::from_millis(200),
                save_pause: Duration::from_millis(2),
                start_wait: START_WAIT,
                runs_kept: self.runs_kept.load(Ordering::SeqCst),
                ..DriverSettings::default()
            },
        })
        .await
        .expect("the driver starts on a store that answers")
    }

    pub(crate) fn request(&self, workflow: &str, press: &str) -> StartRequest {
        let workflow = WorkflowId::from(workflow);
        let definition = *lock(&self.kept)
            .get(&workflow)
            .expect("the rig keeps this workflow");
        StartRequest {
            workflow,
            definition,
            trigger: StartTrigger::ByHand {
                press: press.to_owned(),
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
            input: BTreeMap::new(),
        }
    }

    /// Presses **Run** and gives back the run this press belongs to.
    pub(crate) async fn press(
        &self,
        driver: &WorkflowDriver,
        workflow: &str,
        press: &str,
    ) -> RunId {
        match driver
            .start_run(self.request(workflow, press))
            .await
            .expect("the start is not refused")
        {
            StartOutcome::Started { run }
            | StartOutcome::Queued { run }
            | StartOutcome::AlreadyStarted { run } => run,
            other @ (StartOutcome::Skipped | StartOutcome::NotRun { .. }) => {
                panic!("the press started no run: {other:?}")
            }
        }
    }
}

/// Looks again every few milliseconds until `look` finds something, and fails
/// the test, naming `what`, if that takes ten seconds.
pub(crate) async fn until<T>(what: &str, mut look: impl AsyncFnMut() -> Option<T>) -> T {
    let give_up = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(found) = look().await {
            return found;
        }
        assert!(
            tokio::time::Instant::now() < give_up,
            "gave up waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// How the run ended, once it has.
pub(crate) async fn ended(driver: &WorkflowDriver, run: &RunId) -> Outcome {
    until("the run to end", async || {
        let snapshot = driver.run(run).await.expect("the run can be read");
        snapshot.state.outcome().cloned()
    })
    .await
}

/// The question the run is waiting on, once it is.
pub(crate) async fn question(driver: &WorkflowDriver, run: &RunId) -> WaitOpened {
    until("the run to ask", async || {
        let open = driver
            .open_questions()
            .await
            .expect("questions can be read");
        open.into_iter()
            .find(|open| open.run == *run)
            .map(|open| open.wait)
    })
    .await
}

/// The name of the stop of everything that is in force.
pub(crate) async fn stop_in_force(driver: &WorkflowDriver) -> RunId {
    let report = driver.report().await.expect("the driver answers");
    report
        .everything_stopped
        .expect("everything is stopped")
        .stop
}

/// Who stopped everything and from where, while everything is stopped.
pub(crate) async fn everything_stopped(
    driver: &WorkflowDriver,
) -> Option<(Who, Option<ActedFrom>)> {
    let report = driver.report().await.expect("the driver answers");
    report
        .everything_stopped
        .map(|stopped| (stopped.by, stopped.from))
}

/// Lets workflows run again, by the stop that is in force.
pub(crate) async fn let_run_again(driver: &WorkflowDriver) {
    let stop = stop_in_force(driver).await;
    driver
        .resume_everything(&stop, Who::Me, ActedFrom::ThisComputer)
        .await
        .expect("workflows may run again");
}

/// Waits until no run has a task: everything in progress is waiting.
pub(crate) async fn all_waiting(driver: &WorkflowDriver) {
    until("every run to wait", async || {
        let report = driver.report().await.expect("the driver answers");
        (report.run_tasks == 0 && report.recovering == 0).then_some(())
    })
    .await;
}

pub(crate) async fn say(
    driver: &WorkflowDriver,
    run: &RunId,
    wait: &WaitOpened,
    answer: Answer,
) -> Result<(), sovra_runtime::workflows::DriverError> {
    driver
        .answer(
            run,
            wait.wait.clone(),
            Who::Me,
            ActedFrom::ThisComputer,
            answer,
            wait.content,
        )
        .await
}

/// The kinds of entry in a journal, in order: what a test reads a run by.
pub(crate) fn kinds(events: &[RunEvent]) -> Vec<&'static str> {
    events
        .iter()
        .map(|event| match event {
            RunEvent::Started { .. } => "started",
            RunEvent::Resumed => "resumed",
            RunEvent::StepPlanned(_) => "planned",
            RunEvent::StepFinished { .. } => "finished-step",
            RunEvent::StepFailed { .. } => "failed-step",
            RunEvent::OutcomeUnknown { .. } => "unknown",
            RunEvent::RefusedByGate { .. } => "refused",
            RunEvent::WaitOpened(_) => "asked",
            RunEvent::WaitAnswered { .. } => "answered",
            RunEvent::WaitExpired { .. } => "expired",
            RunEvent::TimerSet(_) => "timer",
            RunEvent::TimerFired { .. } => "fired",
            RunEvent::UndoStarted(_) => "undo",
            RunEvent::UndoFinished { .. } => "undone",
            RunEvent::UndoFailed { .. } => "undo-failed",
            RunEvent::LimitReached { .. } => "limit",
            RunEvent::Stopped { .. } => "stopped",
            RunEvent::Would(_) => "would",
            RunEvent::WaitCutShort { .. } => "cut-short",
            RunEvent::Finished { .. } => "ended",
        })
        .collect()
}

/// How many entries of one kind a journal holds.
pub(crate) fn count(events: &[RunEvent], kind: &str) -> usize {
    kinds(events)
        .into_iter()
        .filter(|found| *found == kind)
        .count()
}
