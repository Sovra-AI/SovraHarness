//! A store that fails for a while, and a runner that panics. Neither may make
//! a step run that was not written down, or run twice.

use std::time::Duration;

use sovra_core::workflows::{ActedFrom, Outcome, RunId, Who};
use sovra_runtime::workflows::{DriverError, Notice, Notices, RunChange, WorkflowDriver};

use super::support::{
    Cue, Fault, MINUTE, Rig, ask, count, ended, kinds, read, tell, until, workflow,
};

fn two_steps() -> Rig {
    Rig::with(workflow("two", vec![tell("first"), tell("second")]))
}

#[tokio::test]
async fn an_entry_the_store_failed_on_is_tried_again_and_written_once() {
    let rig = two_steps();
    // The first entry fails twice: once written nowhere, once written although
    // the store said it failed. The one after fails once.
    rig.disk
        .fail_appends([Fault::NotWritten, Fault::WrittenAnyway, Fault::NotWritten]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "two", "press-1").await;

    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    // Every entry is there once, in order, and each step was called once.
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started",
            "planned",
            "finished-step",
            "planned",
            "finished-step",
            "ended"
        ]
    );
    let state = rig.disk.stored(&run).state().unwrap();
    assert_eq!(state.rejected(), []);
    assert_eq!(rig.world.calls_of("test.tell").len(), 2);
}

#[tokio::test]
async fn a_step_that_could_not_be_written_down_is_not_called() {
    let rig = two_steps();
    let driver = rig.driver().await;
    rig.disk.break_appends(true);
    let run = rig.press(&driver, "two", "press-1").await;

    // The driver keeps trying to write the step down, and never calls it.
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started"]);
    assert_eq!(rig.world.calls(), []);
    assert_eq!(driver.report().await.unwrap().runs_known, 1);

    // The store works again, and the run goes on by itself.
    rig.disk.break_appends(false);
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(rig.world.calls_of("test.tell").len(), 2);
    let events = rig.disk.events(&run);
    assert_eq!(count(&events, "planned"), 2);
    assert_eq!(count(&events, "finished-step"), 2);
}

#[tokio::test]
async fn a_runner_that_panics_leaves_the_run_to_be_given_up_on_at_its_deadline() {
    let rig = Rig::with(workflow("reads", vec![read(), tell("tell")]));
    rig.world.cue("test.read", [Cue::Panic]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "reads", "press-1").await;

    // The run's task is gone, and the driver itself is not.
    until("the run's task to go", async || {
        let report = driver.report().await.unwrap();
        (report.run_tasks == 0 && rig.world.calls_of("test.read").len() == 1).then_some(())
    })
    .await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "planned"]);

    // The step is written down as running and nobody will answer for it. At
    // its deadline that is recorded, and a read is then tried again.
    rig.advance(MINUTE);
    driver.look_at_timers().await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(
        kinds(&rig.disk.events(&run))[..4],
        ["started", "planned", "unknown", "planned"]
    );
    let reads = rig.world.calls_of("test.read");
    assert_eq!(reads.len(), 2);
    assert_eq!(reads[0].key, reads[1].key);
}

#[tokio::test]
async fn shutting_down_stops_the_tasks_at_once_and_writes_nothing() {
    let rig = two_steps();
    // The first step is in the middle of its call, and will not come back.
    rig.world.cue("test.tell", [Cue::Hang]);
    let run = {
        let driver = rig.driver().await;
        let run = rig.press(&driver, "two", "press-1").await;
        until("the step to be called", async || {
            (rig.world.calls_of("test.tell").len() == 1).then_some(())
        })
        .await;

        // It does not wait for the call, and nothing is written on the way out.
        tokio::time::timeout(Duration::from_secs(2), driver.shutdown())
            .await
            .expect("shutting down does not wait for a step");
        assert_eq!(kinds(&rig.disk.events(&run)), ["started", "planned"]);
        // Every handle now says the driver has gone.
        assert_eq!(driver.report().await, Err(DriverError::Closed));
        assert_eq!(
            driver
                .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
                .await,
            Err(DriverError::Closed)
        );
        run
    };

    // The step is found unfinished at the next start, as after a crash. It is
    // safe to repeat, so it is, under the key it was first called with.
    let driver = rig.driver().await;
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(
        kinds(&rig.disk.events(&run))[..4],
        ["started", "planned", "resumed", "planned"]
    );
    let calls = rig.world.calls_of("test.tell");
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].key, calls[1].key);
}

/// What is said of `run` until nothing more is, each with how far the journal
/// had got.
async fn heard(notices: &mut Notices, run: &RunId) -> Vec<(u64, RunChange)> {
    let mut heard = Vec::new();
    while let Ok(notice) = tokio::time::timeout(Duration::from_millis(150), notices.next()).await {
        let Some(Notice::Run {
            run: of,
            entries,
            what,
            ..
        }) = notice
        else {
            panic!("not a notice about a run: {notice:?}");
        };
        assert_eq!(of, *run);
        heard.push((entries, what));
    }
    heard
}

/// Returns once the run's last entry is `kind` and the driver has given up on
/// the store, which says that this entry was not written and hands no journal
/// over. Then the store works again.
async fn lost(rig: &Rig, driver: &WorkflowDriver, run: &RunId, kind: &str) {
    until("the driver to give up on the store", async || {
        let report = driver.report().await.expect("the driver runs");
        let written = kinds(&rig.disk.events(run)).last() == Some(&kind);
        (written && report.run_tasks == 0).then_some(())
    })
    .await;
    rig.disk.break_loads(false);
}

#[tokio::test]
async fn an_end_the_store_kept_and_called_a_fault_is_told_when_it_is_found() {
    let rig = Rig::with(workflow("one", vec![tell("only")]));
    let driver = rig.driver().await;
    let mut notices = driver.subscribe();
    rig.disk.lose_the_next_end();
    let run = rig.press(&driver, "one", "press-1").await;
    lost(&rig, &driver, &run, "ended").await;

    // Once, and as the end it is.
    assert_eq!(
        heard(&mut notices, &run).await,
        [
            (1, RunChange::Started),
            (2, RunChange::Entry),
            (3, RunChange::Entry),
            (4, RunChange::Ended),
        ]
    );
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
    assert_eq!(driver.report().await.unwrap().runs_known, 0);
}

#[tokio::test]
async fn a_question_the_store_kept_and_called_a_fault_is_told_when_it_is_found() {
    let rig = Rig::with(workflow("asks", vec![ask("ask")]));
    let driver = rig.driver().await;
    let mut notices = driver.subscribe();
    rig.disk.lose_the_next_question();
    let run = rig.press(&driver, "asks", "press-1").await;
    lost(&rig, &driver, &run, "asked").await;

    assert_eq!(
        heard(&mut notices, &run).await,
        [(1, RunChange::Started), (2, RunChange::NeedsYou)]
    );
    // It is asked once, however often its run is looked at.
    assert_eq!(count(&rig.disk.events(&run), "asked"), 1);
}

#[tokio::test]
async fn an_entry_the_store_did_not_keep_is_told_when_it_is_written_and_not_before() {
    let rig = Rig::with(workflow("one", vec![tell("only")]));
    let driver = rig.driver().await;
    let mut notices = driver.subscribe();
    rig.disk.break_appends(true);
    let run = rig.press(&driver, "one", "press-1").await;
    // The driver has given up at least once, and read the run back.
    tokio::time::sleep(Duration::from_millis(150)).await;
    rig.disk.break_appends(false);
    assert_eq!(ended(&driver, &run).await, Outcome::Done);

    assert_eq!(
        heard(&mut notices, &run).await,
        [
            (1, RunChange::Started),
            (2, RunChange::Entry),
            (3, RunChange::Entry),
            (4, RunChange::Ended),
        ]
    );
}
