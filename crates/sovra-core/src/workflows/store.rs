//! The storage port a workflow driver appends to.
//!
//! The journal is the only record of a run. Everything else a store keeps is an
//! index worked out from it by [`RunIndex::of`], so that finding the runs to
//! resume, the questions that are open and the timers that are due never means
//! reading every journal. An adapter writes an entry and its index in one
//! transaction and decides nothing.

use async_trait::async_trait;

use super::WorkflowError;
use super::definition::WorkflowId;
use super::run::{JournalEntry, RunId, RunState, TimerRef, TriggerEventId, WaitOpened, load};
use crate::Timestamp;

/// What a store keeps beside a run's journal so it can be found: worked out
/// from the state after the entry being written, and replaced whole each time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunIndex {
    /// Started and not finished: a driver resumes it when it starts.
    pub in_progress: bool,
    /// Questions waiting for an answer.
    pub waits: Vec<WaitOpened>,
    /// Moments the run is waiting for.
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
    /// How many entries the store's own record of the run says were written.
    /// Kept apart from the entries, so a journal that was cut short shows.
    pub recorded: u64,
}

impl StoredJournal {
    /// The state this journal adds up to. Refused when an entry is missing.
    pub fn state(&self) -> Result<RunState, WorkflowError> {
        load(&self.entries, self.recorded)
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

    /// Appends `entry` and replaces the run's index.
    ///
    /// Refused with [`WorkflowError::Conflict`] unless `entry.seq` is the
    /// number of entries the run has, and with [`WorkflowError::StaleOwner`]
    /// when `entry.owner` is lower than an owner that has already written to
    /// the run.
    async fn append(
        &self,
        run: &RunId,
        entry: JournalEntry,
        index: RunIndex,
    ) -> Result<(), WorkflowError>;

    /// A run's journal with the store's own count of it.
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

    /// Every moment a run is waiting for that is at or before `now`.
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
    use crate::workflows::run::{Answer, Effect, RunEvent, StartedBy, fold, next, start};
    use crate::workflows::testing::{asked_first, catalogue};
    use crate::workflows::{Definition, Who};

    #[derive(Debug, Default)]
    struct Kept {
        workflow: Option<WorkflowId>,
        entries: Vec<JournalEntry>,
        recorded: u64,
        index: Option<RunIndex>,
    }

    /// A store that keeps everything in memory, to show the port can be met.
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
            self.runs.lock().unwrap().insert(
                run.clone(),
                Kept {
                    workflow: Some(workflow.clone()),
                    entries: vec![first],
                    recorded: 1,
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
            if entry.seq != kept.recorded {
                return Err(WorkflowError::Conflict {
                    expected: entry.seq,
                    found: kept.recorded,
                });
            }
            if kept
                .entries
                .iter()
                .any(|earlier| earlier.owner > entry.owner)
            {
                return Err(WorkflowError::StaleOwner);
            }
            kept.entries.push(entry);
            kept.recorded += 1;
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
                recorded: kept.recorded,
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

    fn entry(seq: u64, owner: u64, at: i64, event: RunEvent) -> JournalEntry {
        JournalEntry {
            seq,
            owner,
            at: Timestamp(at),
            event,
        }
    }

    fn started(definition: &Definition, run: &str, trigger: &TriggerEventId) -> RunEvent {
        start(
            definition,
            &catalogue(),
            RunId::from(run),
            trigger.clone(),
            BTreeMap::new(),
            StartedBy::ByHand { by: Who::Me },
        )
        .unwrap()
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
            let first = entry(0, owner, 1_000, started(&definition, delivery, &trigger));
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
        let first = entry(0, owner, 2_000, started(&definition, "run-d", &other));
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
        let first = entry(0, owner, 1_000, started(&definition, "run-1", &trigger));
        let index = RunIndex::of(&fold(std::slice::from_ref(&first)));
        now_or_panic(store.start_run(&definition.id, &trigger, &run, first, index)).unwrap();

        // What a driver does with every entry: check it, then write it with
        // the index of the state it leads to.
        let write = |at: i64, event: RunEvent| -> Result<(), WorkflowError> {
            let mut state = now_or_panic(store.load(&run))?.state()?;
            let line = entry(state.position(), owner, at, event);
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
        let again = entry(1, owner, 2_500, RunEvent::Resumed);
        assert_eq!(
            now_or_panic(store.append(&run, again, RunIndex::of(&state))),
            Err(WorkflowError::Conflict {
                expected: 1,
                found: 3
            })
        );

        // A newer driver takes over, and the old one can no longer write.
        let newer = now_or_panic(store.next_owner()).unwrap();
        assert!(newer > owner);
        let taken = entry(state.position(), newer, 3_000, RunEvent::Resumed);
        now_or_panic(store.append(&run, taken, RunIndex::of(&state))).unwrap();
        let late = entry(state.position() + 1, owner, 3_500, RunEvent::Resumed);
        assert_eq!(
            now_or_panic(store.append(&run, late, RunIndex::of(&state))),
            Err(WorkflowError::StaleOwner)
        );
        assert_eq!(
            now_or_panic(store.load(&RunId::from("nowhere"))),
            Err(WorkflowError::NotFound("nowhere".to_owned()))
        );
    }

    #[test]
    fn a_journal_that_lost_an_entry_is_not_carried_on() {
        let definition = asked_first("notify.show");
        let trigger = TriggerEventId::by_hand("press-1");
        let first = entry(0, 1, 1_000, started(&definition, "run-1", &trigger));
        let whole = StoredJournal {
            entries: vec![
                first.clone(),
                entry(1, 2, 2_000, RunEvent::Resumed),
                entry(2, 3, 3_000, RunEvent::Resumed),
            ],
            recorded: 3,
        };
        assert_eq!(whole.state().unwrap().position(), 3);

        // The log was cut short behind the store's back.
        let cut = StoredJournal {
            entries: whole.entries[..2].to_vec(),
            recorded: 3,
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
            recorded: 3,
        };
        assert_eq!(
            holed.state(),
            Err(WorkflowError::JournalGap {
                expected: 1,
                found: 2
            })
        );
        // The same entry twice is damage too.
        let doubled = StoredJournal {
            entries: vec![first.clone(), first],
            recorded: 2,
        };
        assert_eq!(
            doubled.state(),
            Err(WorkflowError::JournalGap {
                expected: 1,
                found: 0
            })
        );
    }
}
