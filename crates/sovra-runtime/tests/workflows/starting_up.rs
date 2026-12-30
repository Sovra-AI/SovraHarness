//! While Sovra is still reading back the runs an earlier Sovra left, no start
//! is decided, and no start hangs: after a short stated wait the caller is
//! told to try again.

use std::time::Duration;

use sovra_core::workflows::{Outcome, RunId};
use sovra_runtime::workflows::{DriverError, StartOutcome};

use super::support::{Life, Rig, START_WAIT, all_waiting, ask, question, tell, workflow};

/// A disk with one run of "hello" that waits on its question, and nothing
/// that can read a journal back.
async fn a_run_left_behind_on_a_disk_that_cannot_be_read() -> (Rig, RunId) {
    let rig = Rig::with(workflow("hello", vec![ask("ask"), tell("tell")]));
    let left = {
        let driver = rig.driver().await;
        let left = rig.press(&driver, "hello", "press-1").await;
        question(&driver, &left).await;
        all_waiting(&driver).await;
        left
    };
    rig.disk.break_loads(true);
    (rig, left)
}

#[tokio::test]
async fn a_start_while_sovra_is_still_reading_back_is_told_to_try_again_and_starts_nothing() {
    let (rig, left) = a_run_left_behind_on_a_disk_that_cannot_be_read().await;
    let driver = rig.driver_still_reading_back(&Life::long()).await;

    let asked_at = tokio::time::Instant::now();
    let outcome = driver.start_run(rig.request("hello", "press-2")).await;
    let waited = asked_at.elapsed();
    assert_eq!(outcome, Err(DriverError::Busy));
    // It waited the stated time, and not much longer.
    assert!(waited >= START_WAIT, "{waited:?}");
    assert!(waited < START_WAIT + Duration::from_secs(3), "{waited:?}");

    // Nothing was decided for it: no run, and nothing on the not-run list.
    assert_eq!(rig.disk.runs(), std::slice::from_ref(&left));
    let report = driver.report().await.unwrap();
    assert_eq!(report.recovering, 1);
    assert_eq!(report.not_run, []);
    assert_eq!(rig.world.calls(), []);

    // The disk reads again, and the driver finishes reading back by itself.
    // The same start is now decided, knowing of the run that was left: this
    // workflow skips a run while one is going.
    rig.disk.break_loads(false);
    driver.recovered().await.unwrap();
    assert_eq!(
        driver.start_run(rig.request("hello", "press-2")).await,
        Ok(StartOutcome::Skipped)
    );
    assert_eq!(rig.disk.runs(), [left]);
}

#[tokio::test]
async fn a_start_that_arrives_just_before_reading_back_is_done_is_decided_not_turned_away() {
    let (rig, left) = a_run_left_behind_on_a_disk_that_cannot_be_read().await;
    let driver = rig.driver_still_reading_back(&Life::long()).await;

    // The disk reads again well inside the time a start waits.
    let (outcome, ()) = tokio::join!(driver.start_run(rig.request("hello", "press-2")), async {
        tokio::time::sleep(START_WAIT / 10).await;
        rig.disk.break_loads(false);
    });
    // It waited, and was then decided with the left-behind run counted.
    assert_eq!(outcome, Ok(StartOutcome::Skipped));
    assert_eq!(rig.disk.runs(), std::slice::from_ref(&left));

    // Another workflow would have started: the wait was for knowledge, not a
    // refusal.
    rig.keep(workflow("other", vec![tell("tell")]));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "other", "press-1").await;
    assert_eq!(super::support::ended(&driver, &run).await, Outcome::Done);
}

#[tokio::test]
async fn a_caller_that_gives_up_waiting_is_not_started_a_run_behind_its_back() {
    let (rig, left) = a_run_left_behind_on_a_disk_that_cannot_be_read().await;
    rig.keep(workflow("other", vec![tell("tell")]));
    let driver = rig.driver_still_reading_back(&Life::long()).await;

    // The caller goes away before the driver has an answer for it.
    let gone = tokio::time::timeout(
        START_WAIT / 10,
        driver.start_run(rig.request("other", "press-1")),
    )
    .await;
    assert!(gone.is_err());

    rig.disk.break_loads(false);
    driver.recovered().await.unwrap();
    all_waiting(&driver).await;
    // Nothing was started for a caller nobody could tell about it.
    assert_eq!(rig.disk.runs(), [left]);
    assert_eq!(rig.world.calls(), []);
}
