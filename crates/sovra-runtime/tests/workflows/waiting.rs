//! A run that waits costs a row in the store and a small entry in the driver:
//! no task.

use std::collections::BTreeSet;

use futures::future::join_all;
use sovra_core::workflows::{Answer, Outcome, RunId, WaitOpened};

use super::support::{Rig, all_waiting, ask, ended, say, tell, workflow};

const RUNS: usize = 1_000;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_thousand_runs_waiting_on_a_question_hold_no_task_and_all_wake_when_answered() {
    let rig = Rig::new();
    // A workflow runs one at a time, so a thousand runs at once are a
    // thousand workflows.
    let names: Vec<String> = (0..RUNS).map(|number| format!("wf-{number}")).collect();
    for name in &names {
        rig.keep(workflow(name, vec![ask("ask"), tell("tell")]));
    }
    let driver = rig.driver().await;
    let runs: Vec<RunId> =
        join_all(names.iter().map(|name| rig.press(&driver, name, "press-1"))).await;

    all_waiting(&driver).await;
    let report = driver.report().await.unwrap();
    // The driver's own accounting: every run is known, and none has a task.
    assert_eq!(report.run_tasks, 0);
    assert_eq!(report.runs_known, RUNS);
    assert_eq!(report.queued, []);
    let open = driver.open_questions().await.unwrap();
    assert_eq!(open.len(), RUNS);
    assert_eq!(driver.runs_in_progress().await.unwrap().len(), RUNS);
    assert_eq!(rig.world.calls(), []);

    // Still none after the timer has looked: nothing is due.
    driver.look_at_timers().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(driver.report().await.unwrap().run_tasks, 0);

    let asked: Vec<(RunId, WaitOpened)> =
        open.into_iter().map(|open| (open.run, open.wait)).collect();
    let answered = join_all(
        asked
            .iter()
            .map(|(run, wait)| say(&driver, run, wait, Answer::Yes)),
    )
    .await;
    assert!(answered.iter().all(Result::is_ok));
    for run in &runs {
        assert_eq!(ended(&driver, run).await, Outcome::Done);
    }

    // Every run woke, and each did its step once.
    let told: BTreeSet<RunId> = rig
        .world
        .calls_of("test.tell")
        .into_iter()
        .map(|seen| seen.run)
        .collect();
    assert_eq!(told.len(), RUNS);
    assert_eq!(rig.world.calls().len(), RUNS);
    all_waiting(&driver).await;
    let report = driver.report().await.unwrap();
    assert_eq!(report.run_tasks, 0);
    assert_eq!(report.runs_known, 0);
    assert_eq!(driver.open_questions().await.unwrap(), []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_thousand_waiting_runs_are_taken_over_after_a_restart_and_still_hold_no_task() {
    let rig = Rig::new();
    let names: Vec<String> = (0..RUNS).map(|number| format!("wf-{number}")).collect();
    for name in &names {
        rig.keep(workflow(name, vec![ask("ask"), tell("tell")]));
    }
    {
        let driver = rig.driver().await;
        join_all(names.iter().map(|name| rig.press(&driver, name, "press-1"))).await;
        all_waiting(&driver).await;
    }

    let driver = rig.driver().await;
    all_waiting(&driver).await;
    let report = driver.report().await.unwrap();
    assert_eq!(report.run_tasks, 0);
    assert_eq!(report.runs_known, RUNS);
    assert_eq!(report.set_aside, []);
    assert_eq!(driver.open_questions().await.unwrap().len(), RUNS);
    assert_eq!(rig.world.calls(), []);
}
