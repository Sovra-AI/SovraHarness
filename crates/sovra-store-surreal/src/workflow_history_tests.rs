//! Forgetting a run, against a real store on disk: that nothing of it is left,
//! that every list and count agrees afterwards, that the event which started
//! it stays used, and that a removal cut short removes nothing.

use sovra_core::Timestamp;
use sovra_core::workflows::{
    Definition, EndedRun, Forget, Forgotten, RunEvent, RunId, RunIndex, RunListing, StartClaim,
    TriggerEventId, WorkflowError, WorkflowId, WorkflowStore,
};

use super::workflow_list_tests::{Journal, keep};
use super::workflows::{ENDED_RUNS, ENDED_RUNS_NOT_LISTED};
use super::workflows_tests::{Folder, asked_first, listed, open, state_of};
use super::{StoreConfig, SurrealStore};

/// The tables that hold something of a run while it is kept.
const TABLES_OF_A_RUN: [&str; 4] = [
    "workflow_run",
    "workflow_entry",
    "workflow_wait",
    "workflow_timer",
];

/// One step that needs no answer, called "only".
fn one_step() -> Definition {
    let mut definition = asked_first("notify.show");
    definition.steps.remove(0);
    definition
}

/// A run of [`one_step`] that is over. Its press is its own name.
fn over(run: &str, at: i64) -> Journal {
    let mut journal = Journal::started(one_step(), run, run, at, false);
    journal.run_to_its_end();
    journal
}

/// A run that waits for an answer: it has an open question and timers.
fn asking(run: &str, at: i64) -> Journal {
    let mut journal = Journal::started(asked_first("notify.show"), run, run, at, false);
    journal.open_wait();
    journal
}

/// How many rows each of [`TABLES_OF_A_RUN`] holds of `run`.
async fn rows_of(store: &SurrealStore, run: &RunId) -> [usize; 4] {
    let mut rows = [0; 4];
    for (count, table) in rows.iter_mut().zip(TABLES_OF_A_RUN) {
        let found: Vec<String> = store
            .db
            .query(format!("SELECT VALUE run FROM {table} WHERE run = $run;"))
            .bind(("run", run.as_str().to_owned()))
            .await
            .expect("the rows are read")
            .take(0)
            .expect("the rows are read");
        *count = found.len();
    }
    rows
}

fn names(runs: &[RunListing]) -> Vec<&str> {
    runs.iter().map(|run| run.run.as_str()).collect()
}

/// What every question about a workflow's runs says while `expected` are kept,
/// the newest first.
async fn holds(store: &SurrealStore, workflow: &WorkflowId, expected: &[&str]) {
    let runs = listed(store, workflow).await;
    assert_eq!(names(&runs), expected);
    let count = u64::try_from(expected.len()).unwrap();
    assert_eq!(store.count_runs(workflow).await.unwrap(), count);
    if let Some(first) = runs.first() {
        assert_eq!(
            store
                .count_runs_after(workflow, &first.cursor())
                .await
                .unwrap(),
            count - 1
        );
    }
    let latest = store
        .latest_runs(std::slice::from_ref(workflow))
        .await
        .unwrap();
    let latest: Vec<&str> = latest.iter().map(|(_, run)| run.run.as_str()).collect();
    assert_eq!(latest, expected.first().copied().as_slice());
    let counted = store.workflows_with_runs().await.unwrap();
    assert_eq!(
        counted
            .iter()
            .find(|(found, _)| found == workflow)
            .map_or(0, |(_, runs)| *runs),
        count
    );
}

#[tokio::test]
async fn a_forgotten_run_leaves_nothing_but_the_event_it_used() {
    let folder = Folder::new("forget");
    let store = open(&folder.store()).await;
    let workflow = one_step().id;
    for (run, at) in [("run-a", 1_000), ("run-b", 2_000), ("run-c", 3_000)] {
        keep(&store, &over(run, at)).await;
    }
    keep(&store, &asking("run-d", 500)).await;
    let mut other = one_step();
    other.id = WorkflowId::from("another");
    keep(
        &store,
        &Journal::started(other.clone(), "other", "other", 100, false),
    )
    .await;
    holds(&store, &workflow, &["run-c", "run-b", "run-a", "run-d"]).await;
    let waits = store.open_waits().await.unwrap();
    let timers = store.due_timers(Timestamp(i64::MAX)).await.unwrap();

    let first = RunId::from("run-a");
    let [runs, entries, ..] = rows_of(&store, &first).await;
    assert_eq!(runs, 1);
    assert!(entries > 1);
    // Twice: the second time there is nothing left, as when Sovra closed
    // after the removal and before anybody heard of it.
    for _ in 0..2 {
        assert_eq!(
            store.forget_run(&first, Forget::OnlyEnded).await.unwrap(),
            Forgotten::Gone
        );
        assert_eq!(rows_of(&store, &first).await, [0; 4]);
        assert_eq!(
            store.load(&first).await,
            Err(WorkflowError::NotFound("run-a".to_owned()))
        );
        holds(&store, &workflow, &["run-c", "run-b", "run-d"]).await;
    }
    // Nothing else moved: the other workflow's run, and the question and the
    // timers of the run that waits.
    holds(&store, &other.id, &["other"]).await;
    assert_eq!(store.open_waits().await.unwrap(), waits);
    assert_eq!(store.due_timers(Timestamp(i64::MAX)).await.unwrap(), timers);

    // The event starts nothing more, now and after Sovra was closed.
    drop(store);
    let store = open(&folder.store()).await;
    holds(&store, &workflow, &["run-c", "run-b", "run-d"]).await;
    let again = Journal::started(one_step(), "run-z", "run-a", 9_000, false);
    let claim = store
        .start_run(
            &workflow,
            &TriggerEventId::by_hand("run-a"),
            &again.run(),
            again.entries[0].clone(),
            RunIndex::of(&again.state()),
        )
        .await
        .unwrap();
    assert_eq!(claim, StartClaim::AlreadyUsed { run: first });
    assert_eq!(rows_of(&store, &again.run()).await, [0; 4]);
}

#[tokio::test]
async fn a_run_in_progress_is_only_forgotten_when_unfinished_ones_may_go_too() {
    let folder = Folder::new("forget-going");
    let store = open(&folder.store()).await;
    let journal = asking("run-1", 1_000);
    let (run, workflow) = (journal.run(), journal.definition.id.clone());
    keep(&store, &journal).await;
    let before = rows_of(&store, &run).await;
    assert!(before.iter().all(|rows| *rows > 0), "{before:?}");

    assert_eq!(
        store.forget_run(&run, Forget::OnlyEnded).await.unwrap(),
        Forgotten::InProgress
    );
    assert_eq!(rows_of(&store, &run).await, before);
    assert_eq!(state_of(&store, &run).await, journal.state());

    assert_eq!(
        store
            .forget_run(&run, Forget::EvenUnfinished)
            .await
            .unwrap(),
        Forgotten::Gone
    );
    assert_eq!(rows_of(&store, &run).await, [0; 4]);
    assert_eq!(store.open_waits().await.unwrap(), []);
    assert_eq!(store.due_timers(Timestamp(i64::MAX)).await.unwrap(), []);
    assert_eq!(store.runs_in_progress().await.unwrap(), []);
    holds(&store, &workflow, &[]).await;

    // Whoever still carried it finds that it is gone and writes nothing.
    let mut state = journal.state();
    let late = state.entry(2, Timestamp(2_000), RunEvent::Resumed);
    state.apply(&late).unwrap();
    assert_eq!(
        store.append(&run, late, RunIndex::of(&state)).await,
        Err(WorkflowError::NotFound("run-1".to_owned()))
    );
    assert_eq!(rows_of(&store, &run).await, [0; 4]);
}

/// The first runs to go are the ones that started first, whatever their order
/// on the disk, and never one that is going or another workflow's.
#[tokio::test]
async fn the_runs_that_are_over_are_named_from_the_first() {
    let folder = Folder::new("forget-order");
    let store = open(&folder.store()).await;
    let workflow = one_step().id;
    for (run, at) in [
        ("run-e", 5_000),
        ("run-c", 2_000),
        ("run-a", 9_000),
        ("run-b", 2_000),
    ] {
        keep(&store, &over(run, at)).await;
    }
    keep(&store, &asking("run-d", 1)).await;
    let mut tried = Journal::started(one_step(), "run-t", "run-t", 1_500, true);
    tried.run_to_its_end();
    keep(&store, &tried).await;
    let mut other = over("other", 3);
    other.definition.id = WorkflowId::from("another");
    keep(&store, &other).await;

    let named = |runs: Vec<EndedRun>| -> Vec<(String, Option<i64>)> {
        runs.into_iter()
            .map(|run| (run.run.to_string(), run.started_at.map(|at| at.0)))
            .collect()
    };
    let expected = [
        ("run-t", 1_500),
        ("run-b", 2_000),
        ("run-c", 2_000),
        ("run-e", 5_000),
        ("run-a", 9_000),
    ]
    .map(|(run, at)| (run.to_owned(), Some(at)));
    assert_eq!(
        named(store.ended_runs(&workflow, 100).await.unwrap()),
        expected
    );
    assert_eq!(
        named(store.ended_runs(&workflow, 2).await.unwrap()),
        expected[..2]
    );
    assert_eq!(store.ended_runs(&workflow, 0).await.unwrap(), []);
    assert_eq!(
        store
            .ended_runs(&WorkflowId::from("nothing"), 10)
            .await
            .unwrap(),
        []
    );
    assert_eq!(
        store.workflows_with_runs().await.unwrap(),
        [(WorkflowId::from("another"), 1), (workflow.clone(), 6)]
    );

    // A run that is over and whose start is not known is on no list. It is
    // named before every other, so a deleted workflow leaves none behind.
    store
        .db
        .query(
            "UPDATE type::record('workflow_run', ['run-a']) SET started_at = NONE, listed = false;",
        )
        .await
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(
        named(store.ended_runs(&workflow, 2).await.unwrap()),
        [("run-a".to_owned(), None), expected[0].clone()]
    );
    for run in store.ended_runs(&workflow, 100).await.unwrap() {
        assert_eq!(
            store.forget_run(&run.run, Forget::OnlyEnded).await.unwrap(),
            Forgotten::Gone
        );
    }
    holds(&store, &workflow, &["run-d"]).await;
}

/// A removal that breaks off removes nothing: the last statement fails here,
/// after the entries, the questions and the timers have gone inside the
/// transaction. Asked again, it removes the run whole.
#[tokio::test]
async fn a_removal_that_breaks_off_leaves_the_run_whole() {
    let folder = Folder::new("forget-half-way");
    let store = open(&folder.store()).await;
    let journal = asking("run-1", 1_000);
    let run = journal.run();
    keep(&store, &journal).await;
    let before = rows_of(&store, &run).await;
    store
        .db
        .query("DEFINE EVENT breaks_off ON workflow_run WHEN $event = 'DELETE' THEN { THROW 'broken off'; };")
        .await
        .unwrap()
        .check()
        .unwrap();

    let failed = store
        .forget_run(&run, Forget::EvenUnfinished)
        .await
        .unwrap_err();
    assert!(
        matches!(&failed, WorkflowError::Backend(why) if why.starts_with("removing a run: ")),
        "{failed:?}"
    );
    assert_eq!(rows_of(&store, &run).await, before);
    assert_eq!(state_of(&store, &run).await, journal.state());

    store
        .db
        .query("REMOVE EVENT breaks_off ON workflow_run;")
        .await
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(
        store
            .forget_run(&run, Forget::EvenUnfinished)
            .await
            .unwrap(),
        Forgotten::Gone
    );
    assert_eq!(rows_of(&store, &run).await, [0; 4]);
}

/// The runs to let go of are found through the index the list is read from,
/// and without reading a journal.
#[tokio::test]
async fn the_first_runs_are_found_through_the_lists_index() {
    let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
    keep(&store, &over("run-1", 1_000)).await;
    for statement in [ENDED_RUNS, ENDED_RUNS_NOT_LISTED] {
        let explained = format!("{} EXPLAIN;", statement.trim_end_matches(';'));
        let response = store
            .db
            .query(explained)
            .bind(("workflow", "one-step"))
            .bind(("limit", 10))
            .await
            .unwrap()
            .check()
            .unwrap();
        let plan = format!("{response:?}");
        assert!(plan.contains("workflow_run_listed"), "{statement}: {plan}");
        assert!(!plan.contains("TableScan"), "{statement}: {plan}");
        assert!(!plan.contains("workflow_entry"), "{statement}: {plan}");
    }
}
