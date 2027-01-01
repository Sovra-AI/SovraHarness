//! The list of a workflow's runs, against a real store on disk.
//!
//! The first five tests are the ones the core's in-memory store passes for
//! the list (`sovra-core/src/workflows/store.rs`), run here against the
//! embedded engine in a scratch folder. The rest cover what only a real store
//! can get wrong: the database's own ordering of text, a summary's words
//! surviving a restart, and a folder whose rows were written before a row
//! held what a list needs.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicI64;
use std::time::Duration;

use sovra_core::workflows::{
    ActedFrom, Answer, Choice, Definition, Effect, JournalEntry, MAX_LISTED_WORDS_BYTES,
    MAX_RUNS_LISTED, Outcome, RunCursor, RunEnding, RunEvent, RunId, RunIndex, RunListing,
    RunProgress, RunState, RunSummary, StartClaim, StartedBy, Step, StepId, StepPlanned,
    TriggerEventId, Value, WaitFor, WaitOpened, WaitStep, Who, WorkflowError, WorkflowId,
    WorkflowStore, fold, next, run_view, start, start_trial,
};
use sovra_core::{LocalZone, MemoryError, Timestamp};
use surrealdb::types::SurrealValue;
use tokio::time::Instant;

use super::workflows::{
    COUNT_RUNS, COUNT_RUNS_AFTER, INDEX_FORM, LIST_RUNS, LIST_RUNS_AFTER, RUNS_STARTED_SINCE,
    latest_run, order_key,
};
use super::workflows_tests::{
    Folder, asked_first, catalogue, listed, open, remove_entry, state_of, stored_index,
};
use super::{StoreConfig, SurrealStore, schema};

/// One step, called "only", with nothing before it.
fn one_step(action: &str) -> Definition {
    let mut definition = asked_first(action);
    definition.steps.remove(0);
    definition
}

/// A workflow that is not the one the tests list.
fn another_workflow() -> Definition {
    let mut definition = asked_first("notify.show");
    definition.id = WorkflowId::from("another");
    definition
}

/// A run kept in memory, written as a driver writes one: what the store is
/// checked against.
pub(crate) struct Journal {
    pub(crate) definition: Definition,
    pub(crate) entries: Vec<JournalEntry>,
    pub(crate) owner: u64,
    pub(crate) now: i64,
}

impl Journal {
    /// A run of `definition` that has only started: a real run, or a trial.
    pub(crate) fn started(
        definition: Definition,
        run: &str,
        press: &str,
        at: i64,
        trial: bool,
    ) -> Self {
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
        .expect("the checker lets this workflow start");
        let mut journal = Self {
            definition,
            entries: Vec::new(),
            owner: 1,
            now: at,
        };
        journal.write(first);
        journal
    }

    pub(crate) fn state(&self) -> RunState {
        fold(&self.entries)
    }

    pub(crate) fn run(&self) -> RunId {
        self.entries[0].run.clone()
    }

    /// What a list shows of this run, by the core's own rule.
    pub(crate) fn listing(&self) -> RunListing {
        RunListing::of(&self.run(), &RunIndex::of(&self.state())).expect("a started run is listed")
    }

    /// Appends `event`, which the fold must accept.
    pub(crate) fn write(&mut self, event: RunEvent) {
        let state = self.state();
        let entry = state.entry(self.owner, Timestamp(self.now), event);
        state
            .check(&entry)
            .unwrap_or_else(|why| panic!("{:?} was refused: {why}", entry.event));
        self.entries.push(entry);
    }

    /// Asks what to do and writes down the entry each effect starts with.
    pub(crate) fn act(&mut self) -> Vec<Effect> {
        let effects = next(&self.state(), &self.definition, Timestamp(self.now))
            .expect("the journal can be acted on");
        for effect in &effects {
            self.write(effect.event());
        }
        effects
    }

    fn run_step(&mut self) -> StepPlanned {
        match self.act().as_slice() {
            [Effect::RunStep { planned }] => planned.clone(),
            other => panic!("expected one step to run, got {other:?}"),
        }
    }

    pub(crate) fn open_wait(&mut self) -> WaitOpened {
        match self.act().as_slice() {
            [Effect::OpenWait { wait }] => wait.clone(),
            other => panic!("expected one question, got {other:?}"),
        }
    }

    pub(crate) fn answer(&mut self, wait: &WaitOpened, answer: Answer) {
        self.write(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer,
            content: wait.content,
        });
    }

    /// Acts until the run has ended.
    pub(crate) fn run_to_its_end(&mut self) {
        for _ in 0..50 {
            for effect in self.act() {
                if let Effect::RunStep { planned } = effect {
                    self.write(RunEvent::finished(&planned, Value::record([])));
                }
            }
            if !self.state().is_in_progress() {
                return;
            }
        }
        panic!("the run never ended");
    }
}

/// Keeps `journal` in `store` as a driver would: every entry with the index
/// of the state it leads to.
pub(crate) async fn keep(store: &SurrealStore, journal: &Journal) {
    for (position, entry) in journal.entries.iter().enumerate() {
        let state = fold(&journal.entries[..=position]);
        let index = RunIndex::of(&state);
        if position == 0 {
            let claim = store
                .start_run(
                    &journal.definition.id,
                    state.trigger().expect("a started run has its event"),
                    &entry.run,
                    entry.clone(),
                    index,
                )
                .await
                .expect("the run starts");
            assert_eq!(claim, StartClaim::Started);
        } else {
            store
                .append(&entry.run, entry.clone(), index)
                .await
                .expect("the entry is written");
        }
    }
}

fn names(runs: &[RunListing]) -> Vec<&str> {
    runs.iter().map(|run| run.run.as_str()).collect()
}

#[tokio::test]
async fn a_workflows_runs_are_listed_newest_first_a_page_at_a_time() {
    let folder = Folder::new("list-pages");
    let store = open(&folder.store()).await;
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
            &Journal::started(one_step("notify.show"), run, run, at, trial),
        )
        .await;
    }
    // Another workflow's runs are no part of the list.
    keep(
        &store,
        &Journal::started(another_workflow(), "other", "other", 7_000, false),
    )
    .await;

    // Newest first, and by name where the moment is the same.
    let all = store.list_runs(&workflow, 100, None).await.unwrap();
    let in_order = [
        "run-g", "run-a", "run-d", "run-c", "run-b", "run-f", "run-e",
    ];
    assert_eq!(names(&all), in_order);
    assert_eq!(store.count_runs(&workflow).await.unwrap(), 7);
    assert_eq!(store.count_runs(&another_workflow().id).await.unwrap(), 1);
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

    // A few at a time, each page carried on from the last run of the one
    // before: every run once, in the same order, even where the cut falls
    // between runs that started at the same moment.
    for size in 1..=4 {
        let mut paged: Vec<RunListing> = Vec::new();
        let mut before: Option<RunCursor> = None;
        loop {
            let page = store
                .list_runs(&workflow, size, before.as_ref())
                .await
                .unwrap();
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
        names(&store.list_runs(&workflow, 2, Some(&between)).await.unwrap()),
        ["run-c", "run-b"]
    );
    assert_eq!(store.list_runs(&workflow, 0, None).await.unwrap(), []);
    assert_eq!(
        store
            .list_runs(&WorkflowId::from("nothing"), 10, None)
            .await
            .unwrap(),
        []
    );
    assert_eq!(
        store
            .count_runs(&WorkflowId::from("nothing"))
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn a_page_of_runs_is_never_longer_than_the_port_allows() {
    let folder = Folder::new("list-bound");
    let store = open(&folder.store()).await;
    let workflow = one_step("notify.show").id;
    for index in 0..MAX_RUNS_LISTED + 5 {
        let run = format!("run-{index:03}");
        keep(
            &store,
            &Journal::started(
                one_step("notify.show"),
                &run,
                &run,
                i64::try_from(index).unwrap(),
                false,
            ),
        )
        .await;
    }
    let total = u64::try_from(MAX_RUNS_LISTED + 5).unwrap();
    assert_eq!(store.count_runs(&workflow).await.unwrap(), total);
    // However many are asked for.
    let page = store.list_runs(&workflow, usize::MAX, None).await.unwrap();
    assert_eq!(page.len(), MAX_RUNS_LISTED);
    assert_eq!(page[0].run.as_str(), "run-104");
    // The rest are on the next page, and the count says how many.
    let rest = store
        .list_runs(&workflow, usize::MAX, Some(&page.last().unwrap().cursor()))
        .await
        .unwrap();
    assert_eq!(rest.len(), 5);
    assert_eq!(rest.last().unwrap().run.as_str(), "run-000");
    // One more than the bound is still the bound.
    assert_eq!(
        store
            .list_runs(&workflow, MAX_RUNS_LISTED + 1, None)
            .await
            .unwrap(),
        page
    );
}

/// Every way a run can stand or end, as the list of runs shows it: the
/// summary in the index says what the run read back says.
#[tokio::test]
async fn a_listed_run_says_what_the_run_read_back_says() {
    let folder = Folder::new("list-says");
    let directory = folder.store();
    let store = open(&directory).await;
    let mut journals = Vec::new();

    // In progress, each way a run can be.
    let running = Journal::started(one_step("notify.show"), "running", "p1", 1_000, false);
    journals.push((running, Some(RunProgress::Running)));
    let mut asking = Journal::started(asked_first("notify.show"), "asking", "p2", 1_000, false);
    asking.open_wait();
    journals.push((asking, Some(RunProgress::WaitingForAnswer)));
    let wait = Step::Wait(WaitStep {
        id: StepId::from("pause"),
        wait: WaitFor::Duration { ms: 60_000 },
    });
    let mut waiting = Journal::started(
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
    let mut stuck = Journal::started(one_try.clone(), "stuck", "p4", 1_000, false);
    let planned = stuck.run_step();
    stuck.write(RunEvent::failed(&planned, "The service said no."));
    let trouble = stuck.open_wait();
    journals.push((stuck, Some(RunProgress::NeedsPerson)));
    let mut stopping = Journal::started(one_step("notify.show"), "stopping", "p5", 1_000, false);
    stopping.write(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    });
    journals.push((stopping, Some(RunProgress::Stopping)));

    // Ended, each way.
    let mut done = Journal::started(one_step("notify.show"), "done", "p6", 1_000, false);
    done.now = 4_000;
    done.run_to_its_end();
    journals.push((done, None));
    let mut refused = Journal::started(asked_first("notify.show"), "refused", "p7", 1_000, false);
    let question = refused.open_wait();
    refused.answer(&question, Answer::No);
    refused.run_to_its_end();
    journals.push((refused, None));
    let mut stopped = Journal::started(one_step("notify.show"), "stopped", "p8", 1_000, false);
    stopped.write(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    });
    stopped.run_to_its_end();
    journals.push((stopped, None));
    let mut failed = Journal::started(one_try, "failed", "p9", 1_000, false);
    let planned = failed.run_step();
    failed.write(RunEvent::failed(&planned, "The service said no."));
    let asked = failed.open_wait();
    assert_eq!(asked.asked, trouble.asked);
    failed.answer(
        &asked,
        Answer::Decision {
            choice: Choice::LeaveIt,
        },
    );
    failed.run_to_its_end();
    journals.push((failed, None));
    let mut tried = Journal::started(asked_first("message.send"), "tried", "p10", 1_000, true);
    let question = tried.open_wait();
    tried.answer(&question, Answer::Yes);
    tried.run_to_its_end();
    journals.push((tried, None));

    for (journal, _) in &journals {
        keep(&store, journal).await;
    }
    let workflow = one_step("notify.show").id;
    let listed = store.list_runs(&workflow, 100, None).await.unwrap();
    assert_eq!(listed.len(), journals.len());
    let mut endings = Vec::new();
    for (journal, progress) in &journals {
        let state = journal.state();
        let run = state.run_id().unwrap();
        let listing = listed.iter().find(|listing| listing.run == *run).unwrap();
        // The store kept the index it was handed, whole.
        assert_eq!(*listing, journal.listing(), "{run}");
        assert_eq!(
            stored_index(&store, run).await,
            RunIndex::of(&state),
            "{run}"
        );
        assert_eq!(listing.in_progress, state.is_in_progress(), "{run}");
        assert_eq!(listing.trial, state.is_trial(), "{run}");
        assert_eq!(listing.started_at, Timestamp(1_000), "{run}");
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
                // The sentence is the core's own, and is what the run read
                // back says of itself.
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

    // None of this needed a journal: with every entry gone, the list is the
    // same list.
    store
        .db
        .query("DELETE workflow_entry;")
        .await
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(store.load(&RunId::from("done")).await.unwrap().entries, []);
    assert_eq!(store.list_runs(&workflow, 100, None).await.unwrap(), listed);
    let count = u64::try_from(journals.len()).unwrap();
    assert_eq!(store.count_runs(&workflow).await.unwrap(), count);
    // Nor does it change when the store is closed and opened again.
    drop(store);
    let store = open(&directory).await;
    assert_eq!(store.list_runs(&workflow, 100, None).await.unwrap(), listed);
    assert_eq!(store.count_runs(&workflow).await.unwrap(), count);
}

#[tokio::test]
async fn trying_a_workflow_uses_up_none_of_its_runs_and_none_of_its_events() {
    let folder = Folder::new("list-trials");
    let store = open(&folder.store()).await;
    let definition = one_step("notify.show");
    // The same press id, once as a real run and once as a trial: the store
    // claims two different events, so neither is in the other's way.
    let real = Journal::started(definition.clone(), "run-1", "press-1", 1_000, false);
    let trial = Journal::started(definition.clone(), "try-1", "press-1", 1_000, true);
    keep(&store, &real).await;
    keep(&store, &trial).await;
    keep(
        &store,
        &Journal::started(definition.clone(), "try-2", "press-2", 2_000, true),
    )
    .await;
    // What a limit on runs per day is held to counts the real run only.
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(0))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(1_001))
            .await
            .unwrap(),
        0
    );
    // Both are still listed, and resumed when Sovra starts.
    assert_eq!(store.count_runs(&definition.id).await.unwrap(), 3);
    assert_eq!(store.runs_in_progress().await.unwrap().len(), 3);
    let index = RunIndex::of(&trial.state());
    assert!(index.trial && !RunIndex::of(&real.state()).trial);
    assert_eq!(index.trigger, Some(TriggerEventId::trying("press-1")));
    assert_eq!(
        names(&store.list_runs(&definition.id, 10, None).await.unwrap()),
        ["try-2", "try-1", "run-1"]
    );

    // The two claims are two rows under two names.
    let claims: Vec<String> = store
        .db
        .query("SELECT VALUE trigger FROM workflow_trigger ORDER BY trigger;")
        .await
        .unwrap()
        .take(0)
        .unwrap();
    assert_eq!(claims, ["hand:press-1", "try:press-1", "try:press-2"]);
    // A second trial for the same press is the first trial, and a second
    // real run for it the first real run.
    let again = Journal::started(definition.clone(), "try-9", "press-1", 9_000, true);
    let index = RunIndex::of(&again.state());
    assert_eq!(
        store
            .start_run(
                &definition.id,
                &TriggerEventId::trying("press-1"),
                &RunId::from("try-9"),
                again.entries[0].clone(),
                index.clone(),
            )
            .await,
        Ok(StartClaim::AlreadyUsed {
            run: RunId::from("try-1")
        })
    );
    assert_eq!(
        store
            .start_run(
                &definition.id,
                &TriggerEventId::by_hand("press-1"),
                &RunId::from("try-9"),
                again.entries[0].clone(),
                index,
            )
            .await,
        Ok(StartClaim::AlreadyUsed {
            run: RunId::from("run-1")
        })
    );
    assert_eq!(store.count_runs(&definition.id).await.unwrap(), 3);
}

/// A sentence of any length is cut by the core to what an index keeps, and
/// the store hands back exactly those bytes, before and after a restart.
#[tokio::test]
async fn what_the_list_says_of_a_run_comes_back_byte_for_byte() {
    let folder = Folder::new("list-bytes");
    let directory = folder.store();
    let store = open(&directory).await;
    let definition = one_step("notify.show");

    // The core's own cut of a long ending.
    let long = Outcome::StoppedByStep {
        step: StepId::from("end"),
        message: "wörd ".repeat(2_000),
    };
    let mut journal = Journal::started(definition.clone(), "run-long", "p1", 1_000, false);
    let planned = journal.run_step();
    journal.write(RunEvent::finished(&planned, Value::record([])));
    journal.write(RunEvent::Finished {
        outcome: long.clone(),
    });
    keep(&store, &journal).await;
    let RunSummary::Ended { words, .. } = &journal.listing().summary else {
        panic!("expected an ended run");
    };
    assert!(long.words().len() > MAX_LISTED_WORDS_BYTES);
    assert!(words.len() <= MAX_LISTED_WORDS_BYTES && words.ends_with('…'));

    // The store reads none of it for meaning, so it is handed every summary
    // there is, and words a database would be most likely to change.
    let awkward = "quote \" backslash \\ newline \n tab \t nul \0 bell \u{7} \
                   naïve café ☕ 日本語 \u{1F600} e\u{301} \u{FFFF} \u{E000} end";
    let summaries = [
        RunSummary::NotStarted,
        RunSummary::Damaged,
        RunSummary::InProgress {
            status: RunProgress::Running,
        },
        RunSummary::InProgress {
            status: RunProgress::WaitingForAnswer,
        },
        RunSummary::InProgress {
            status: RunProgress::WaitingForTime,
        },
        RunSummary::InProgress {
            status: RunProgress::NeedsPerson,
        },
        RunSummary::InProgress {
            status: RunProgress::Stopping,
        },
        RunSummary::Ended {
            outcome: RunEnding::Done,
            words: String::new(),
        },
        RunSummary::Ended {
            outcome: RunEnding::SaidStop,
            words: awkward.to_owned(),
        },
        RunSummary::Ended {
            outcome: RunEnding::Stopped,
            words: "null".to_owned(),
        },
        RunSummary::Ended {
            outcome: RunEnding::ReachedLimit,
            words: " leading and trailing ".to_owned(),
        },
        RunSummary::Ended {
            outcome: RunEnding::SaidNo,
            words: "{\"in_progress\":{\"status\":\"running\"}}".to_owned(),
        },
        RunSummary::Ended {
            outcome: RunEnding::NobodyAnswered,
            words: "é".repeat(150),
        },
        RunSummary::Ended {
            outcome: RunEnding::NotAllowed,
            words: "A".to_owned(),
        },
        RunSummary::Ended {
            outcome: RunEnding::Failed,
            words: "a".to_owned(),
        },
        RunSummary::Ended {
            outcome: RunEnding::WouldNotWork,
            words: "Finished. Nothing was changed. A real run would stop at 1 step.".to_owned(),
        },
    ];
    let mut expected = vec![journal.listing()];
    for (number, summary) in (0_i64..).zip(summaries) {
        let name = format!("run-{number:02}");
        let started = Journal::started(definition.clone(), &name, &name, 2_000 + number, false);
        // Every other part is set by hand too, so each is seen to be kept as
        // given and not worked out by the store.
        let index = RunIndex {
            in_progress: number % 2 == 0,
            trial: number % 3 == 0,
            trigger: Some(TriggerEventId::new(format!("odd:\0{awkward}:{number}"))),
            started_at: Some(Timestamp(2_000 + number)),
            ended_at: (number % 4 == 0).then_some(Timestamp(-number)),
            summary,
            ..RunIndex::of(&started.state())
        };
        let run = started.run();
        let trigger = TriggerEventId::by_hand(&name);
        let claim = store
            .start_run(
                &definition.id,
                &trigger,
                &run,
                started.entries[0].clone(),
                index.clone(),
            )
            .await
            .unwrap();
        assert_eq!(claim, StartClaim::Started);
        expected.push(RunListing::of(&run, &index).unwrap());
    }
    expected.sort_by(RunListing::newest_first);
    let saved = |runs: &[RunListing]| serde_json::to_string(runs).unwrap();
    let before = listed(&store, &definition.id).await;
    assert_eq!(before, expected);
    assert_eq!(saved(&before), saved(&expected));
    // The runs the index calls trials are the ones left out of the day's count.
    let trials = u32::try_from(expected.iter().filter(|run| run.trial).count()).unwrap();
    let all = u32::try_from(expected.len()).unwrap();
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(i64::MIN))
            .await
            .unwrap(),
        all - trials
    );

    drop(store);
    let store = open(&directory).await;
    let after = listed(&store, &definition.id).await;
    assert_eq!(after, expected);
    assert_eq!(saved(&after), saved(&expected));
}

/// The index says what is a run to list. One with no event or no start is
/// none, whatever else it holds, until an entry brings an index that has both.
#[tokio::test]
async fn a_run_whose_index_has_no_start_is_not_listed_until_it_has_one() {
    let folder = Folder::new("list-unstarted");
    let store = open(&folder.store()).await;
    let definition = one_step("notify.show");
    let mut expected = Vec::new();
    for (name, has_event, has_start) in [
        ("neither", false, false),
        ("no-event", false, true),
        ("no-start", true, false),
        ("both", true, true),
    ] {
        let started = Journal::started(definition.clone(), name, name, 1_000, false);
        let whole = RunIndex::of(&started.state());
        let index = RunIndex {
            trigger: whole.trigger.clone().filter(|_| has_event),
            started_at: whole.started_at.filter(|_| has_start),
            ..whole
        };
        assert_eq!(
            RunListing::of(&started.run(), &index).is_some(),
            has_event && has_start
        );
        expected.extend(RunListing::of(&started.run(), &index));
        store
            .start_run(
                &definition.id,
                &TriggerEventId::by_hand(name),
                &started.run(),
                started.entries[0].clone(),
                index,
            )
            .await
            .unwrap();
    }
    assert_eq!(listed(&store, &definition.id).await, expected);
    assert_eq!(store.count_runs(&definition.id).await.unwrap(), 1);
    // The day's count goes by the start alone, as the port's own store does.
    assert_eq!(
        store
            .runs_started_since(&definition.id, Timestamp(0))
            .await
            .unwrap(),
        2
    );
    // All four are runs in progress all the same.
    assert_eq!(store.runs_in_progress().await.unwrap().len(), 4);

    // The next entry of each brings a whole index, and the run is listed.
    for name in ["neither", "no-event", "no-start"] {
        let run = RunId::from(name);
        let mut state = state_of(&store, &run).await;
        let entry = state.entry(2, Timestamp(2_000), RunEvent::Resumed);
        state.apply(&entry).unwrap();
        store
            .append(&run, entry, RunIndex::of(&state))
            .await
            .unwrap();
    }
    assert_eq!(store.count_runs(&definition.id).await.unwrap(), 4);
    assert_eq!(
        names(&listed(&store, &definition.id).await),
        ["no-start", "no-event", "neither", "both"]
    );
    // And an index that loses its start again takes the run off the list.
    let run = RunId::from("both");
    let mut state = state_of(&store, &run).await;
    let entry = state.entry(2, Timestamp(3_000), RunEvent::Resumed);
    state.apply(&entry).unwrap();
    let index = RunIndex {
        started_at: None,
        ..RunIndex::of(&state)
    };
    store.append(&run, entry, index).await.unwrap();
    assert_eq!(store.count_runs(&definition.id).await.unwrap(), 3);
    assert_eq!(
        names(&listed(&store, &definition.id).await),
        ["no-start", "no-event", "neither"]
    );
}

/// Names a database might order in a way of its own: by case, by a
/// language's rules, by a letter's number in UTF-16, or with a NUL or a
/// control character treated specially.
fn awkward_names() -> Vec<String> {
    let mut names: Vec<String> = [
        "",
        "\0",
        "\u{1}",
        "\u{1}\0",
        "\0\u{1}",
        " ",
        "0",
        "00",
        "1",
        "10",
        "2",
        "9",
        "A",
        "B",
        "Z",
        "a",
        "a\0",
        "a\u{1}",
        "aa",
        "ab",
        "b",
        "z",
        "zz",
        "~",
        "\u{7f}",
        "\u{80}",
        "\u{ff}",
        "\u{100}",
        "é",
        "e\u{301}",
        "E\u{301}",
        "É",
        "ß",
        "ss",
        "\u{7ff}",
        "\u{800}",
        "\u{d7ff}",
        "\u{e000}",
        "\u{ffff}",
        "\u{10000}",
        "\u{1F600}",
        "\u{10ffff}",
        "日本語",
        "run-10",
        "run-9",
        "run-é",
        "Run-9",
        "f",
        "g",
        "0f",
        "0g",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    // Every single byte a name can start with, and a long one.
    names.extend((0_u8..0x80).map(|byte| format!("{}-byte", char::from(byte))));
    names.push("n".repeat(1_000));
    names.sort();
    names.dedup();
    names
}

/// The port orders runs that started together by their names, compared as
/// text, byte by byte. The store must give the same pages whatever the
/// database makes of the letters in a name.
#[tokio::test]
async fn runs_are_ordered_as_the_port_orders_them_whatever_their_names_hold() {
    let folder = Folder::new("list-order");
    let store = open(&folder.store()).await;
    let definition = one_step("notify.show");
    let template = Journal::started(definition.clone(), "template", "template", 5_000, false);
    let names = awkward_names();
    // Most start at one instant, so the name decides. The rest are spread
    // over instants a database might order badly: the ends of the range,
    // and either side of nought.
    let instants = [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
    let mut all = Vec::new();
    for (place, name) in names.iter().enumerate() {
        let started_at = if place % 9 == 8 {
            instants[(place / 9) % instants.len()]
        } else {
            5_000
        };
        let run = RunId::new(name.clone());
        // The first entry of a run of this name, with the index of a run
        // that started when this test says.
        let first = fold(&[]).entry(
            1,
            Timestamp(started_at),
            match &template.entries[0].event {
                RunEvent::Started {
                    workflow,
                    definition,
                    trigger,
                    input,
                    started_by,
                    run_time_ms,
                    actions,
                    trial,
                    ..
                } => RunEvent::Started {
                    run: run.clone(),
                    workflow: workflow.clone(),
                    definition: *definition,
                    trigger: trigger.clone(),
                    input: input.clone(),
                    started_by: started_by.clone(),
                    run_time_ms: *run_time_ms,
                    actions: actions.clone(),
                    trial: trial.clone(),
                },
                other => panic!("a journal starts with its start, not {other:?}"),
            },
        );
        let index = RunIndex {
            started_at: Some(Timestamp(started_at)),
            ..RunIndex::of(&template.state())
        };
        let trigger = TriggerEventId::new(format!("place-{place}"));
        let claim = store
            .start_run(&definition.id, &trigger, &run, first, index.clone())
            .await
            .unwrap();
        assert_eq!(claim, StartClaim::Started, "{name:?}");
        all.push(RunListing::of(&run, &index).unwrap());
    }
    assert_eq!(
        store.count_runs(&definition.id).await.unwrap(),
        u64::try_from(all.len()).unwrap()
    );

    // The whole list, read in pages of every size from one run to the most
    // the port allows, is the core's own ordering of the same runs.
    let mut in_order = all.clone();
    in_order.sort_by(RunListing::newest_first);
    for size in [1, 2, 3, 7, 50, MAX_RUNS_LISTED] {
        let mut paged: Vec<RunListing> = Vec::new();
        loop {
            let before = paged.last().map(RunListing::cursor);
            let page = store
                .list_runs(&definition.id, size, before.as_ref())
                .await
                .unwrap();
            // Each page is the page the core's rule cuts from all the runs.
            assert_eq!(
                page,
                RunListing::page(all.clone(), size, before.as_ref()),
                "a page of {size} after {before:?}"
            );
            if page.is_empty() {
                break;
            }
            paged.extend(page);
        }
        assert_eq!(paged, in_order, "pages of {size}");
    }

    // A cursor is a place in the order whether or not a run stands there:
    // every name here at every instant, and names no run has.
    let strangers = [
        "",
        "\0\0",
        "a\0\0",
        "run-",
        "\u{10ffff}\u{10ffff}",
        "é\0",
        "~~",
    ];
    for started_at in instants.into_iter().chain([5_000, 4_999, 5_001]) {
        for name in names.iter().map(String::as_str).chain(strangers) {
            let cursor = RunCursor {
                started_at: Timestamp(started_at),
                run: RunId::from(name),
            };
            let page = store
                .list_runs(&definition.id, 4, Some(&cursor))
                .await
                .unwrap();
            assert_eq!(
                page,
                RunListing::page(all.clone(), 4, Some(&cursor)),
                "after {cursor:?}"
            );
            // How many are behind a page that ends there, by the same rule.
            let behind = all
                .iter()
                .filter(|run| cursor.is_before(run.started_at, &run.run))
                .count();
            assert_eq!(
                store
                    .count_runs_after(&definition.id, &cursor)
                    .await
                    .unwrap(),
                u64::try_from(behind).unwrap(),
                "behind {cursor:?}"
            );
        }
    }
}

/// The order the store asks the database for is the order of the keys, and a
/// key is ordered as its name is. This checks the one thing the key leaves to
/// the database: that it orders, and compares, plain hex letters as written.
#[tokio::test]
async fn the_database_orders_a_run_key_as_the_port_orders_the_name() {
    #[derive(Clone, SurrealValue)]
    struct Pair {
        a: String,
        b: String,
    }
    let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
    let names = awkward_names();
    let mut keys: Vec<String> = names.iter().map(|name| order_key(name)).collect();
    // The key is in the same order as the name, for every pair.
    for (a, key_a) in names.iter().zip(&keys) {
        for (b, key_b) in names.iter().zip(&keys) {
            assert_eq!(key_a.cmp(key_b), a.cmp(b), "{a:?} and {b:?}");
        }
    }
    // Every pair of hex digits, alone and before another, so each letter the
    // key can hold meets each other one.
    let digits: Vec<char> = "0123456789abcdef".chars().collect();
    for a in &digits {
        keys.push(a.to_string());
        for b in &digits {
            keys.push(format!("{a}{b}"));
            keys.push(format!("{a}{b}0"));
        }
    }
    keys.sort();
    keys.dedup();

    // Sorted by the database as values.
    let sorted: Vec<String> = store
        .db
        .query("RETURN array::sort($keys);")
        .bind(("keys", keys.iter().rev().cloned().collect::<Vec<_>>()))
        .await
        .unwrap()
        .take(0)
        .unwrap();
    assert_eq!(sorted, keys);
    // Ordered by a query, through the index the list uses and without it.
    store
        .db
        .query(
            "FOR $key IN $keys { CREATE workflow_run CONTENT { workflow: 'w', listed: true, started_at: 0, run_key: $key }; CREATE order_probe CONTENT { run_key: $key }; };",
        )
        .bind(("keys", keys.iter().rev().cloned().collect::<Vec<_>>()))
        .await
        .unwrap()
        .check()
        .unwrap();
    for statement in [
        "SELECT VALUE run_key FROM workflow_run WHERE workflow = 'w' AND listed = true ORDER BY run_key;",
        "SELECT VALUE run_key FROM order_probe ORDER BY run_key;",
    ] {
        let ordered: Vec<String> = store.db.query(statement).await.unwrap().take(0).unwrap();
        assert_eq!(ordered, keys, "{statement}");
    }
    // And the other way round, as the list asks for it.
    let backwards: Vec<String> = store
        .db
        .query("SELECT VALUE run_key FROM workflow_run WHERE workflow = 'w' AND listed = true ORDER BY started_at DESC, run_key DESC;")
        .await
        .unwrap()
        .take(0)
        .unwrap();
    assert_eq!(backwards, keys.iter().rev().cloned().collect::<Vec<_>>());
    // Compared one with another, as a page after a cursor is cut: each key
    // with the next in order, the other way round, and with itself. The
    // order above is the database's own, so the pairs between follow.
    let mut pairs = Vec::new();
    for neighbours in keys.windows(2) {
        let (a, b) = (neighbours[0].clone(), neighbours[1].clone());
        pairs.push(Pair {
            a: a.clone(),
            b: b.clone(),
        });
        pairs.push(Pair { a: b.clone(), b: a });
        pairs.push(Pair { a: b.clone(), b });
    }
    let less: Vec<bool> = store
        .db
        .query("RETURN $pairs.map(|$pair| $pair.a < $pair.b);")
        .bind(("pairs", pairs.clone()))
        .await
        .unwrap()
        .take(0)
        .unwrap();
    assert_eq!(less.len(), pairs.len());
    for (pair, less) in pairs.iter().zip(less) {
        assert_eq!(less, pair.a < pair.b, "{:?} < {:?}", pair.a, pair.b);
    }
}

/// How the engine means to answer each question about the list: through the
/// index made for it, and never by reading a journal.
#[tokio::test]
async fn the_list_is_answered_from_its_index() {
    let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
    keep(
        &store,
        &Journal::started(one_step("notify.show"), "run-1", "p1", 1_000, false),
    )
    .await;
    for (statement, index) in [
        (LIST_RUNS, "workflow_run_listed"),
        (LIST_RUNS_AFTER, "workflow_run_listed"),
        (COUNT_RUNS, "workflow_run"),
        (COUNT_RUNS_AFTER, "workflow_run_listed"),
        (RUNS_STARTED_SINCE, "workflow_run"),
    ] {
        let explained = format!("{} EXPLAIN;", statement.trim_end_matches(';'));
        let response = store
            .db
            .query(explained)
            .bind(("workflow", "one-step"))
            .bind(("limit", 10))
            .bind(("at", 0))
            .bind(("key", "00"))
            .bind(("since", 0))
            .await
            .unwrap()
            .check()
            .unwrap();
        let plan = format!("{response:?}");
        assert!(plan.contains(index), "{statement}: {plan}");
        assert!(!plan.contains("TableScan"), "{statement}: {plan}");
        assert!(!plan.contains("workflow_entry"), "{statement}: {plan}");
        assert!(!statement.contains("workflow_entry"));
    }
}

/// The tables as the adapter defined them before a run's row held what a
/// list needs.
const EARLIER_SCHEMA: &str = "
DEFINE TABLE OVERWRITE workflow_run SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_run_in_progress ON workflow_run FIELDS in_progress;
DEFINE INDEX OVERWRITE workflow_run_started ON workflow_run FIELDS workflow, started_at;

DEFINE TABLE OVERWRITE workflow_entry SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_entry_place ON workflow_entry FIELDS run, position UNIQUE;

DEFINE TABLE OVERWRITE workflow_trigger SCHEMALESS;

DEFINE TABLE OVERWRITE workflow_wait SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_wait_run ON workflow_wait FIELDS run;

DEFINE TABLE OVERWRITE workflow_timer SCHEMALESS;
DEFINE INDEX OVERWRITE workflow_timer_run ON workflow_timer FIELDS run;
DEFINE INDEX OVERWRITE workflow_timer_due ON workflow_timer FIELDS due_at;

DEFINE TABLE OVERWRITE workflow_counter SCHEMALESS;
";

/// The statement that adapter started a run with, letter for letter.
const EARLIER_START_RUN: &str = "BEGIN TRANSACTION;
LET $claim = type::record('workflow_trigger', [$workflow, $trigger]);
IF record::exists($claim) { THROW 'sovra-workflow/already-used'; };
IF $entry_run != $run { THROW 'sovra-workflow/wrong-run'; };
LET $place = type::record('workflow_run', [$run]);
LET $count = (SELECT VALUE count FROM ONLY $place) ?? 0;
IF $count != $seq OR $prev != NONE { THROW string::concat('sovra-workflow/conflict/', <string> $count); };
CREATE $claim CONTENT { workflow: $workflow, trigger: $trigger, run: $run } RETURN NONE;
CREATE $place CONTENT { run: $run, workflow: $workflow, trigger: $trigger, started_at: $started_at, count: 1, last: $hash, owner: $owner, in_progress: $in_progress } RETURN NONE;
CREATE type::record('workflow_entry', [$run, 0]) CONTENT { run: $run, position: 0, owner: $owner, bytes: $bytes, json: $json } RETURN NONE;
FOR $wait IN $waits { UPSERT type::record('workflow_wait', [$run, $wait.key]) CONTENT { run: $run, workflow: $workflow, key: $wait.key, ordinal: $wait.ordinal, json: $wait.json } RETURN NONE; };
FOR $timer IN $timers { CREATE type::record('workflow_timer', [$run, $timer.ordinal]) CONTENT { run: $run, ordinal: $timer.ordinal, due_at: $timer.due_at, json: $timer.json } RETURN NONE; };
COMMIT TRANSACTION;";

/// The statement that adapter appended an entry with, letter for letter.
const EARLIER_APPEND: &str = "BEGIN TRANSACTION;
LET $place = type::record('workflow_run', [$run]);
LET $head = (SELECT count, last, owner, workflow FROM ONLY $place);
IF $head = NONE { THROW 'sovra-workflow/not-found'; };
IF $entry_run != $run { THROW 'sovra-workflow/wrong-run'; };
IF $head.count != $seq OR $head.last != $prev { THROW string::concat('sovra-workflow/conflict/', <string> $head.count); };
IF $head.owner > $owner { THROW 'sovra-workflow/stale-owner'; };
CREATE type::record('workflow_entry', [$run, $seq]) CONTENT { run: $run, position: $seq, owner: $owner, bytes: $bytes, json: $json } RETURN NONE;
UPDATE $place SET count = $seq + 1, last = $hash, owner = $owner, in_progress = $in_progress RETURN NONE;
DELETE workflow_wait WHERE run = $run RETURN NONE;
FOR $wait IN $waits { UPSERT type::record('workflow_wait', [$run, $wait.key]) CONTENT { run: $run, workflow: $head.workflow, key: $wait.key, ordinal: $wait.ordinal, json: $wait.json } RETURN NONE; };
DELETE workflow_timer WHERE run = $run RETURN NONE;
FOR $timer IN $timers { CREATE type::record('workflow_timer', [$run, $timer.ordinal]) CONTENT { run: $run, ordinal: $timer.ordinal, due_at: $timer.due_at, json: $timer.json } RETURN NONE; };
COMMIT TRANSACTION;";

#[derive(SurrealValue)]
struct EarlierWait {
    key: String,
    ordinal: i64,
    json: String,
}

#[derive(SurrealValue)]
struct EarlierTimer {
    ordinal: i64,
    due_at: i64,
    json: String,
}

/// What that adapter bound to a write.
#[derive(SurrealValue)]
struct EarlierWrite {
    run: String,
    entry_run: String,
    workflow: String,
    trigger: String,
    started_at: i64,
    seq: i64,
    prev: Option<String>,
    owner: i64,
    hash: String,
    bytes: i64,
    json: String,
    in_progress: bool,
    waits: Vec<EarlierWait>,
    timers: Vec<EarlierTimer>,
}

/// A store over `directory` with nothing applied to it: the handle the
/// earlier adapter worked through, and a way to look at a folder between two
/// openings.
async fn bare(directory: &Path) -> SurrealStore {
    let config = StoreConfig::on_disk(directory);
    let give_up = Instant::now() + Duration::from_secs(60);
    let db = loop {
        match surrealdb::engine::any::connect(config.address()).await {
            Err(error)
                if error.to_string().contains("already locked") && Instant::now() < give_up =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            connected => break connected.expect("the folder opens"),
        }
    };
    db.use_ns(&config.namespace)
        .use_db(&config.database)
        .await
        .unwrap();
    SurrealStore {
        db,
        config,
        last_fact_ms: Arc::new(AtomicI64::new(0)),
        shown: crate::shown_chats::ShownChats::default(),
        encrypted: None,
    }
}

/// Writes one entry of `journal` exactly as the earlier adapter did.
async fn earlier_write(store: &SurrealStore, journal: &Journal, position: usize) {
    let entry = &journal.entries[position];
    let state = fold(&journal.entries[..=position]);
    let json = serde_json::to_string(entry).unwrap();
    let ordinal = |place: usize| i64::try_from(place).unwrap();
    let write = EarlierWrite {
        run: entry.run.as_str().to_owned(),
        entry_run: entry.run.as_str().to_owned(),
        workflow: journal.definition.id.as_str().to_owned(),
        trigger: state.trigger().unwrap().as_str().to_owned(),
        started_at: entry.at.0,
        seq: i64::try_from(entry.seq).unwrap(),
        prev: entry.prev.map(|prev| prev.to_hex()),
        owner: i64::try_from(entry.owner).unwrap(),
        hash: entry.hash().to_hex(),
        bytes: i64::try_from(json.len()).unwrap(),
        json,
        in_progress: state.is_in_progress(),
        waits: state
            .open_waits()
            .into_iter()
            .enumerate()
            .map(|(place, wait)| EarlierWait {
                key: wait.wait.key(),
                ordinal: ordinal(place),
                json: serde_json::to_string(wait).unwrap(),
            })
            .collect(),
        timers: state
            .pending_timers()
            .iter()
            .enumerate()
            .map(|(place, (timer, due_at))| EarlierTimer {
                ordinal: ordinal(place),
                due_at: due_at.0,
                json: serde_json::to_string(timer).unwrap(),
            })
            .collect(),
    };
    let statements = if position == 0 {
        EARLIER_START_RUN
    } else {
        EARLIER_APPEND
    };
    store
        .db
        .query(statements)
        .bind(write)
        .await
        .unwrap()
        .check()
        .unwrap();
}

/// A folder as the earlier adapter left it: its tables, its fingerprint, and
/// every entry of `journals` written by its statements.
async fn earlier_folder(directory: &Path, journals: &[&Journal]) {
    let store = bare(directory).await;
    store.apply_schema().await.unwrap();
    store
        .db
        .query(format!(
            "BEGIN TRANSACTION;\n{EARLIER_SCHEMA}\nUPSERT meta:workflow_schema SET definitions = $definitions;\nCOMMIT TRANSACTION;"
        ))
        .bind(("definitions", schema::fingerprint(&[EARLIER_SCHEMA])))
        .await
        .unwrap()
        .check()
        .unwrap();
    for journal in journals {
        for position in 0..journal.entries.len() {
            earlier_write(&store, journal, position).await;
        }
    }
}

/// What the folder records of its rows, and how many rows are current.
#[derive(Debug, PartialEq, Eq)]
struct Standing {
    index_form: Option<i64>,
    current: usize,
    stale: usize,
}

async fn standing(store: &SurrealStore) -> Standing {
    let mut response = store
        .db
        .query(
            "SELECT VALUE index_form FROM ONLY meta:workflow_schema;
             SELECT VALUE run FROM workflow_run WHERE index_form = $form AND indexed_count = count;
             SELECT VALUE run FROM workflow_run WHERE index_form != $form OR indexed_count != count;",
        )
        .bind(("form", INDEX_FORM))
        .await
        .unwrap();
    let index_form: Option<i64> = response.take(0).unwrap();
    let current: Vec<String> = response.take(1).unwrap();
    let stale: Vec<String> = response.take(2).unwrap();
    Standing {
        index_form,
        current: current.len(),
        stale: stale.len(),
    }
}

/// The runs an earlier folder holds in these tests: one of each standing, of
/// one workflow, and one run of another.
fn earlier_runs() -> Vec<Journal> {
    let workflow = asked_first("notify.show");
    let mut done = Journal::started(workflow.clone(), "run-a-done", "p1", 1_000, false);
    let question = done.open_wait();
    done.now = 2_000;
    done.answer(&question, Answer::Yes);
    done.now = 3_000;
    done.run_to_its_end();
    let mut asking = Journal::started(workflow.clone(), "run-b-asking", "p2", 1_500, false);
    asking.open_wait();
    let mut working = Journal::started(workflow.clone(), "run-c-working", "p3", 1_500, false);
    let question = working.open_wait();
    working.answer(&question, Answer::Yes);
    working.run_step();
    let mut refused = Journal::started(workflow.clone(), "run-d-refused", "p4", 500, false);
    let question = refused.open_wait();
    refused.now = 900;
    refused.answer(&question, Answer::No);
    refused.run_to_its_end();
    let started = Journal::started(workflow, "run-e-started", "p5", 4_000, false);
    let other = Journal::started(another_workflow(), "other", "p6", 2_500, false);
    vec![done, asking, working, refused, started, other]
}

/// A folder the adapter wrote before a run's row held what a list needs is
/// brought up to date when it is opened: every run's index is worked out
/// again from its journal by the core's own functions, once.
#[tokio::test]
async fn a_folder_written_before_the_list_existed_is_brought_up_to_date_when_opened() {
    let folder = Folder::new("list-earlier");
    let directory = folder.store();
    let journals = earlier_runs();
    earlier_folder(&directory, &journals.iter().collect::<Vec<_>>()).await;
    // As that adapter left it: no row holds a list part.
    let before = bare(&directory).await;
    assert_eq!(
        standing(&before).await,
        Standing {
            index_form: None,
            current: 0,
            stale: journals.len(),
        }
    );
    drop(before);

    let store = open(&directory).await;
    assert_eq!(
        standing(&store).await,
        Standing {
            index_form: Some(INDEX_FORM),
            current: journals.len(),
            stale: 0,
        }
    );
    // Every run's index is the index of its journal, whole: what the list
    // says, and the questions and timers that were already there.
    let workflow = asked_first("notify.show").id;
    let mut expected = Vec::new();
    for journal in &journals {
        let run = journal.run();
        let state = state_of(&store, &run).await;
        assert_eq!(state, journal.state(), "{run}");
        assert_eq!(
            stored_index(&store, &run).await,
            RunIndex::of(&state),
            "{run}"
        );
        if journal.definition.id == workflow {
            expected.push(journal.listing());
        }
    }
    expected.sort_by(RunListing::newest_first);
    assert_eq!(listed(&store, &workflow).await, expected);
    assert_eq!(
        names(&expected),
        [
            "run-e-started",
            "run-c-working",
            "run-b-asking",
            "run-a-done",
            "run-d-refused"
        ]
    );
    assert_eq!(store.count_runs(&workflow).await.unwrap(), 5);
    assert_eq!(store.count_runs(&another_workflow().id).await.unwrap(), 1);
    assert_eq!(
        store
            .runs_started_since(&workflow, Timestamp(1_500))
            .await
            .unwrap(),
        3
    );
    assert_eq!(store.runs_in_progress().await.unwrap().len(), 4);

    // A run that was going is carried on, and the list follows it.
    let run = RunId::from("run-b-asking");
    let mut asking = state_of(&store, &run).await;
    let open_wait = asking.open_waits()[0].clone();
    let answered = asking.entry(
        1,
        Timestamp(5_000),
        RunEvent::WaitAnswered {
            wait: open_wait.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer: Answer::No,
            content: open_wait.content,
        },
    );
    asking.apply(&answered).unwrap();
    store
        .append(&run, answered, RunIndex::of(&asking))
        .await
        .unwrap();
    assert_eq!(stored_index(&store, &run).await, RunIndex::of(&asking));

    // Opened again, nothing is worked out a second time: a row changed by
    // hand since, which a second pass would put right, is left as it is.
    store
        .db
        .query("UPDATE workflow_run SET summary = '\"damaged\"' WHERE run = 'run-a-done';")
        .await
        .unwrap()
        .check()
        .unwrap();
    drop(store);
    let store = open(&directory).await;
    let again = listed(&store, &workflow).await;
    let done = again
        .iter()
        .find(|run| run.run.as_str() == "run-a-done")
        .unwrap();
    assert_eq!(done.summary, RunSummary::Damaged);
    assert_eq!(standing(&store).await.stale, 0);
}

/// A journal that no longer reads back sound cannot be folded into an index.
/// Its run is still listed, as damaged, and it does not stop the folder
/// opening or the other runs being brought up to date.
#[tokio::test]
async fn an_earlier_run_whose_journal_is_damaged_is_listed_as_damaged() {
    let folder = Folder::new("list-damaged");
    let directory = folder.store();
    let workflow = asked_first("notify.show");
    let mut journals = Vec::new();
    for (name, at) in [
        ("cut-short", 1_000),
        ("holed", 2_000),
        ("garbled", 3_000),
        ("gone", 4_000),
        ("head-is-no-hash", 5_000),
        ("sound", 6_000),
    ] {
        let mut journal = Journal::started(workflow.clone(), name, name, at, false);
        let question = journal.open_wait();
        journal.answer(&question, Answer::Yes);
        journal.run_step();
        journals.push(journal);
    }
    earlier_folder(&directory, &journals.iter().collect::<Vec<_>>()).await;
    let before = bare(&directory).await;
    // Each damaged behind the adapter's back, in its own way.
    remove_entry(&before, &RunId::from("cut-short"), 3).await;
    remove_entry(&before, &RunId::from("holed"), 1).await;
    for statement in [
        "UPDATE type::record('workflow_entry', ['garbled', 2]) SET json = 'not an entry';",
        "DELETE workflow_entry WHERE run = 'gone';",
        "UPDATE type::record('workflow_run', ['head-is-no-hash']) SET last = 'zz';",
    ] {
        before.db.query(statement).await.unwrap().check().unwrap();
    }
    drop(before);

    let store = open(&directory).await;
    assert_eq!(
        standing(&store).await,
        Standing {
            index_form: Some(INDEX_FORM),
            current: journals.len(),
            stale: 0,
        }
    );
    let listed = listed(&store, &workflow.id).await;
    assert_eq!(
        names(&listed),
        [
            "sound",
            "head-is-no-hash",
            "gone",
            "garbled",
            "holed",
            "cut-short"
        ]
    );
    for (listing, journal) in listed.iter().zip(journals.iter().rev()) {
        let run = journal.run();
        if run.as_str() == "sound" {
            assert_eq!(*listing, journal.listing());
            assert_eq!(
                stored_index(&store, &run).await,
                RunIndex::of(&journal.state())
            );
            continue;
        }
        // Damaged, in the core's own word, with the event and the start the
        // run had: read from the entries that are left, or from the row. Who
        // started it is in the first entry alone, so it is lost with that one.
        let whole = journal.listing();
        assert_eq!(
            *listing,
            RunListing {
                summary: RunSummary::Damaged,
                started_by: whole.started_by.filter(|_| run.as_str() != "gone"),
                ..journal.listing()
            },
            "{run}"
        );
        // Whether it is going, its questions and its timers are what its
        // last sound write left: nobody can say better.
        let index = stored_index(&store, &run).await;
        let last_sound = RunIndex::of(&journal.state());
        assert_eq!(
            (index.in_progress, index.waits, index.timers),
            (true, last_sound.waits, last_sound.timers),
            "{run}"
        );
        // And nothing is carried on from it.
        assert!(
            store
                .load(&run)
                .await
                .and_then(|journal| journal.state())
                .is_err(),
            "{run}"
        );
    }
    assert_eq!(store.count_runs(&workflow.id).await.unwrap(), 6);
}

/// Bringing a folder up to date can be cut off anywhere. What was done stays
/// done, the folder does not record that it is finished, and the next opening
/// finishes it.
#[tokio::test]
async fn a_folder_left_half_brought_up_to_date_is_finished_at_the_next_opening() {
    let folder = Folder::new("list-half");
    let directory = folder.store();
    let journals = earlier_runs();
    earlier_folder(&directory, &journals.iter().collect::<Vec<_>>()).await;
    // Something stops the work part of the way: the row where one run's first
    // timer belongs is filed under another run, so writing that run's index
    // fails after others have been written.
    let before = bare(&directory).await;
    before
        .db
        .query(
            "UPDATE type::record('workflow_timer', ['run-c-working', 0]) SET run = 'someone-else';",
        )
        .await
        .unwrap()
        .check()
        .unwrap();
    drop(before);

    // The handle above lets go of the folder a moment after it is dropped.
    let give_up = Instant::now() + Duration::from_secs(60);
    let failed = loop {
        match SurrealStore::open(StoreConfig::on_disk(&directory)).await {
            Err(MemoryError::Unavailable(text))
                if text.contains("already locked") && Instant::now() < give_up =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            opened => break opened,
        }
    };
    let Err(why) = failed else {
        panic!("the folder opened over a failed write");
    };
    assert!(
        why.to_string()
            .contains("bringing the list of runs up to date"),
        "{why}"
    );
    let between = bare(&directory).await;
    let half = standing(&between).await;
    assert_eq!(half.index_form, None, "the folder says it is finished");
    assert!(
        half.current > 0,
        "nothing was kept of the work done: {half:?}"
    );
    assert!(half.stale > 0, "nothing was left to do: {half:?}");
    // The run that could not be written is as the earlier adapter left it.
    let untouched: Option<String> = between
        .db
        .query("SELECT VALUE summary FROM ONLY type::record('workflow_run', ['run-c-working']);")
        .await
        .unwrap()
        .take(0)
        .unwrap();
    assert_eq!(untouched, None);
    // What stopped it goes away.
    between
        .db
        .query("UPDATE type::record('workflow_timer', ['run-c-working', 0]) SET run = 'run-c-working';")
        .await
        .unwrap()
        .check()
        .unwrap();
    drop(between);

    let store = open(&directory).await;
    assert_eq!(
        standing(&store).await,
        Standing {
            index_form: Some(INDEX_FORM),
            current: journals.len(),
            stale: 0,
        }
    );
    for journal in &journals {
        let run = journal.run();
        assert_eq!(
            stored_index(&store, &run).await,
            RunIndex::of(&journal.state()),
            "{run}"
        );
    }
    let workflow = asked_first("notify.show").id;
    assert_eq!(listed(&store, &workflow).await.len(), 5);
}

/// An earlier Sovra that opens a folder after this one writes in its own
/// form and leaves its own fingerprint. The next opening by this one sees the
/// fingerprint and brings the rows it wrote up to date.
#[tokio::test]
async fn rows_an_earlier_sovra_wrote_since_are_brought_up_to_date_too() {
    let folder = Folder::new("list-there-and-back");
    let directory = folder.store();
    let workflow = asked_first("notify.show");
    let mut journal = Journal::started(workflow.clone(), "run-1", "p1", 1_000, false);
    let store = open(&directory).await;
    keep(&store, &journal).await;
    assert_eq!(
        listed(&store, &workflow.id).await[0].summary,
        RunSummary::InProgress {
            status: RunProgress::Running
        }
    );
    drop(store);

    // The earlier Sovra opens it, records its own definitions, asks the
    // question and starts a second run, all in its own form.
    let earlier = bare(&directory).await;
    earlier
        .db
        .query(format!(
            "BEGIN TRANSACTION;\n{EARLIER_SCHEMA}\nUPSERT meta:workflow_schema SET definitions = $definitions;\nCOMMIT TRANSACTION;"
        ))
        .bind(("definitions", schema::fingerprint(&[EARLIER_SCHEMA])))
        .await
        .unwrap()
        .check()
        .unwrap();
    journal.now = 2_000;
    journal.open_wait();
    earlier_write(&earlier, &journal, 1).await;
    let second = Journal::started(workflow.clone(), "run-2", "p2", 3_000, false);
    earlier_write(&earlier, &second, 0).await;
    assert_eq!(
        standing(&earlier).await,
        Standing {
            index_form: Some(INDEX_FORM),
            current: 0,
            stale: 2,
        }
    );
    drop(earlier);

    let store = open(&directory).await;
    assert_eq!(
        standing(&store).await,
        Standing {
            index_form: Some(INDEX_FORM),
            current: 2,
            stale: 0,
        }
    );
    assert_eq!(
        listed(&store, &workflow.id).await,
        [second.listing(), journal.listing()]
    );
    assert_eq!(
        journal.listing().summary,
        RunSummary::InProgress {
            status: RunProgress::WaitingForAnswer
        }
    );
    // Nothing of the journal was touched in either direction.
    assert_eq!(
        store.load(&journal.run()).await.unwrap().entries,
        journal.entries
    );
    assert_eq!(
        store.load(&RunId::from("nowhere")).await,
        Err(WorkflowError::NotFound("nowhere".to_owned()))
    );
}

/// The form of a row is written on the row. A folder that records an earlier
/// form has every row of that form worked out again, whatever the row holds.
#[tokio::test]
async fn rows_in_an_earlier_form_are_worked_out_again_when_the_form_changes() {
    let folder = Folder::new("list-form");
    let directory = folder.store();
    let workflow = asked_first("notify.show");
    let mut journal = Journal::started(workflow.clone(), "run-1", "p1", 1_000, false);
    journal.open_wait();
    let store = open(&directory).await;
    keep(&store, &journal).await;
    let other = Journal::started(workflow.clone(), "run-2", "p2", 2_000, false);
    keep(&store, &other).await;
    // As a folder of an earlier form would be: the folder and one row say
    // so, and that row holds something this form would not have written.
    for statement in [
        "UPDATE meta:workflow_schema SET index_form = 1;",
        "UPDATE workflow_run SET index_form = 1, summary = '\"damaged\"', trial = true WHERE run = 'run-1';",
        "UPDATE workflow_run SET summary = '\"damaged\"' WHERE run = 'run-2';",
    ] {
        store.db.query(statement).await.unwrap().check().unwrap();
    }
    drop(store);

    let store = open(&directory).await;
    assert_eq!(
        standing(&store).await,
        Standing {
            index_form: Some(INDEX_FORM),
            current: 2,
            stale: 0,
        }
    );
    let listed = listed(&store, &workflow.id).await;
    // The row of the earlier form is the index of its journal again.
    assert_eq!(listed[1], journal.listing());
    assert_eq!(
        stored_index(&store, &journal.run()).await,
        RunIndex::of(&journal.state())
    );
    // The row already in this form was left alone: only rows that need it
    // are read back.
    assert_eq!(listed[0].summary, RunSummary::Damaged);
}

/// `workflow` under another name, one of many.
fn one_of_many(index: usize) -> Definition {
    let mut definition = one_step("notify.show");
    definition.id = WorkflowId::from(format!("many-{index:03}").as_str());
    definition
}

/// The newest run of every workflow is the first of its list, whoever wrote
/// the rows: a folder in the form before this one, opened by this Sovra,
/// gives the same as one that was always in this form.
#[tokio::test]
async fn the_latest_run_of_every_workflow_is_the_first_of_its_list_in_a_folder_of_any_age() {
    // More than are looked up in one request.
    const MANY: usize = 120;
    let folder = Folder::new("list-latest");
    let directory = folder.store();
    let store = open(&directory).await;
    let mut workflows = Vec::new();
    for index in 0..MANY {
        let definition = one_of_many(index);
        workflows.push(definition.id.clone());
        // One in ten never ran. Of the others, some ended, some are going,
        // and the newest run of every third one is a try.
        if index % 10 == 9 {
            continue;
        }
        let at = i64::try_from(index).unwrap() * 10;
        let mut older = Journal::started(
            definition.clone(),
            &format!("old-{index}"),
            "p1",
            1_000 + at,
            false,
        );
        older.run_to_its_end();
        keep(&store, &older).await;
        let newer = Journal::started(
            definition,
            &format!("new-{index}"),
            "p2",
            5_000 + at,
            index % 3 == 0,
        );
        keep(&store, &newer).await;
    }
    let fresh = store.latest_runs(&workflows).await.unwrap();
    assert_eq!(fresh.len(), MANY - MANY / 10);
    // It is what each list starts with, in the order that was asked for.
    let mut first_of_each = Vec::new();
    for workflow in &workflows {
        let first = store.list_runs(workflow, 1, None).await.unwrap();
        first_of_each.extend(first.into_iter().map(|run| (workflow.clone(), run)));
    }
    assert_eq!(fresh, first_of_each);
    assert!(fresh.iter().all(|(_, run)| run.started_by.is_some()));
    assert!(fresh.iter().any(|(_, run)| run.trial));
    assert_eq!(store.latest_runs(&[]).await.unwrap(), []);

    // As the form before this one left the folder: no row says who started
    // its run, and the folder says which form its rows are in.
    for statement in [
        "UPDATE workflow_run SET started_by = NONE, index_form = 2;",
        "UPDATE meta:workflow_schema SET index_form = 2;",
    ] {
        store.db.query(statement).await.unwrap().check().unwrap();
    }
    assert!(
        store
            .latest_runs(&workflows)
            .await
            .unwrap()
            .iter()
            .all(|(_, run)| run.started_by.is_none())
    );
    drop(store);

    let store = open(&directory).await;
    assert_eq!(store.latest_runs(&workflows).await.unwrap(), fresh);
    // And still after it was closed and opened once more.
    drop(store);
    let store = open(&directory).await;
    assert_eq!(store.latest_runs(&workflows).await.unwrap(), fresh);
}

/// The look-up of many workflows' latest runs reads the index a list is read
/// from, and no journal.
#[tokio::test]
async fn the_latest_runs_are_answered_from_the_lists_index() {
    let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
    let statement = latest_run(7);
    assert!(!statement.contains("workflow_entry"));
    let explained = format!("{} EXPLAIN;", statement.trim().trim_end_matches(';'));
    let response = store
        .db
        .query(explained)
        .bind(("workflow_7", "one-step"))
        .await
        .unwrap()
        .check()
        .unwrap();
    let plan = format!("{response:?}");
    assert!(plan.contains("workflow_run_listed"), "{plan}");
    assert!(!plan.contains("TableScan"), "{plan}");
}

/// How long a folder with as many workflows as there can be takes to open,
/// and how long every workflow's latest run takes to find. Run it by name:
/// it says what it measured and holds nobody to a number.
#[tokio::test]
#[ignore = "a measurement, to be run by name"]
async fn opening_a_folder_with_many_workflows_is_measured() {
    const WORKFLOWS: usize = 500;
    const RUNS: usize = 40;
    const WITH_HISTORY: usize = 2_000;
    let folder = Folder::new("list-measured");
    let directory = folder.store();
    let store = open(&directory).await;
    let template = {
        let mut journal = Journal::started(one_of_many(0), "template", "p", 1_000, false);
        journal.run_to_its_end();
        journal
    };
    // Runs with their whole history, spread over the workflows.
    for index in 0..WITH_HISTORY {
        let mut journal = Journal::started(
            one_of_many(index % WORKFLOWS),
            &format!("run-{index}"),
            &format!("p{index}"),
            1_000 + i64::try_from(index).unwrap(),
            false,
        );
        journal.run_to_its_end();
        keep(&store, &journal).await;
    }
    // Many more rows beside them, as years of runs would leave: a list and a
    // latest run are answered from rows alone.
    let listing = template.listing();
    store
        .db
        .query(
            "FOR $w IN $workflows { FOR $r IN $runs { CREATE workflow_run CONTENT { run: string::concat('row-', $w, '-', <string> $r), run_key: string::concat('00', <string> $r), workflow: $w, count: 1, in_progress: false, trial: false, index_trigger: 'by-hand:p', started_by: $started_by, started_at: $r, ended_at: $r, summary: $summary, listed: true, index_form: $form, indexed_count: 1 } RETURN NONE; }; };",
        )
        .bind((
            "workflows",
            (0..WORKFLOWS)
                .map(|index| one_of_many(index).id.as_str().to_owned())
                .collect::<Vec<_>>(),
        ))
        .bind((
            "runs",
            (0..RUNS)
                .map(|place| i64::try_from(place).unwrap())
                .collect::<Vec<_>>(),
        ))
        .bind((
            "started_by",
            serde_json::to_string(listing.started_by.as_ref().unwrap()).unwrap(),
        ))
        .bind(("summary", serde_json::to_string(&listing.summary).unwrap()))
        .bind(("form", INDEX_FORM))
        .await
        .unwrap()
        .check()
        .unwrap();
    drop(store);

    let ids: Vec<WorkflowId> = (0..WORKFLOWS).map(|index| one_of_many(index).id).collect();
    let started = Instant::now();
    let store = open(&directory).await;
    let opened = started.elapsed();
    let started = Instant::now();
    let latest = store.latest_runs(&ids).await.unwrap();
    let found = started.elapsed();
    assert_eq!(latest.len(), WORKFLOWS);
    let started = Instant::now();
    let going = store.runs_in_progress().await.unwrap();
    let counted = started.elapsed();
    assert_eq!(going, []);

    // The same folder as the form before this one left it.
    for statement in [
        "UPDATE workflow_run SET started_by = NONE, index_form = 2 WHERE string::starts_with(run, 'run-');",
        "UPDATE meta:workflow_schema SET index_form = 2;",
    ] {
        store.db.query(statement).await.unwrap().check().unwrap();
    }
    drop(store);
    let started = Instant::now();
    let store = open(&directory).await;
    let brought_up_to_date = started.elapsed();
    assert_eq!(store.latest_runs(&ids).await.unwrap(), latest);
    println!(
        "{WORKFLOWS} workflows, {} rows: opened in {opened:?}, the latest run of each found in \
         {found:?}, runs in progress in {counted:?}; opened with {WITH_HISTORY} runs in the form \
         before in {brought_up_to_date:?}",
        WORKFLOWS * RUNS + WITH_HISTORY
    );
}
