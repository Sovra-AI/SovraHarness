//! The storage port a workflow driver appends to.
//!
//! The journal is the only record of a run. Everything else a store keeps is an
//! index worked out from it by [`RunIndex::of`], so that finding the runs to
//! resume, the questions that are open and the moments a run must be looked at
//! again never means reading every journal. An adapter writes an entry, the
//! journal's head and the index in one transaction and decides nothing.

use async_trait::async_trait;

use super::WorkflowError;
use super::definition::WorkflowId;
use super::run::{
    JournalEntry, JournalHead, RunId, RunState, TimerRef, TriggerEventId, WaitOpened, load,
};
use crate::Timestamp;

/// What a store keeps beside a run's journal so it can be found: worked out
/// from the state after the entry being written, and replaced whole each time.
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
}

impl RunIndex {
    pub fn of(state: &RunState) -> Self {
        Self {
            in_progress: state.is_in_progress(),
            waits: state.open_waits().into_iter().cloned().collect(),
            timers: state.pending_timers(),
        }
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
        run: RunId,
    },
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

    /// Runs that have started and not finished.
    async fn runs_in_progress(&self) -> Result<Vec<(RunId, WorkflowId)>, WorkflowError>;

    /// How many runs of `workflow` have started at or after `since`.
    async fn runs_started_since(
        &self,
        workflow: &WorkflowId,
        since: Timestamp,
    ) -> Result<u32, WorkflowError>;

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
    use crate::workflows::run::{
        Answer, Effect, RunEvent, StartedBy, WaitId, fold, next, start, wake_at,
    };
    use crate::workflows::testing::{Trial, asked_first, catalogue};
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
                .filter(|kept| kept.entries.first().is_some_and(|first| first.at >= since))
                .count();
            Ok(u32::try_from(count).unwrap())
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
            StartedBy::ByHand { by: Who::Me },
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
}
