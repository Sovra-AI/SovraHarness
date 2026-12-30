//! A stop holds from the moment it is asked for, also when the store cannot
//! take it: the driver keeps it, the run starts nothing, and it is written
//! down as soon as the store works again. Whoever asked is told what is true.

use std::time::Duration;

use sovra_core::workflows::{ActedFrom, Answer, Definition, Outcome, StopReason, Who, WorkflowId};
use sovra_runtime::workflows::{DriverError, NotRunWhy, StartOutcome};

use super::support::{
    Cue, Fault, Rig, all_waiting, ask, count, ended, everything_stopped, kinds, let_run_again,
    question, say, tell, until, workflow,
};

fn asks(id: &str) -> Definition {
    workflow(id, vec![ask("ask"), tell("tell")])
}

const HERE: ActedFrom = ActedFrom::ThisComputer;

fn stopped_from(from: ActedFrom) -> Outcome {
    Outcome::Stopped {
        why: StopReason::ByPerson { by: Who::Me, from },
    }
}

/// Longer than the driver waits, in these tests, before it tries again.
async fn a_few_tries_later() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

#[tokio::test]
async fn a_stop_the_store_does_not_take_is_kept_and_the_run_never_goes_on() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "hello", "press-1").await;
    let asked = question(&driver, &run).await;
    all_waiting(&driver).await;

    rig.disk.break_appends(true);
    let phone = ActedFrom::phone("Sam's phone");
    assert_eq!(
        driver.stop_run(&run, Who::Me, phone.clone()).await,
        Err(DriverError::StopNotSaved)
    );
    assert_eq!(
        DriverError::StopNotSaved.to_string(),
        "Sovra could not write this stop down yet. The run starts nothing more while Sovra is \
         open, and Sovra keeps trying to write it down"
    );
    a_few_tries_later().await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "asked"]);
    assert_eq!(
        driver.report().await.unwrap().stops_not_saved,
        std::slice::from_ref(&run)
    );

    // The store works again at the very moment the question is answered. The
    // stop came first, so the yes starts nothing.
    rig.disk.break_appends(false);
    let answered = say(&driver, &run, &asked, Answer::Yes).await;
    assert!(answered.is_err(), "{answered:?}");
    assert_eq!(ended(&driver, &run).await, stopped_from(phone));
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "stopped", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
    until("the stop to be known as written down", async || {
        let report = driver.report().await.unwrap();
        report.stops_not_saved.is_empty().then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_stop_that_comes_while_a_step_is_written_down_is_taken_before_the_step() {
    let rig = Rig::with(workflow("two", vec![tell("first"), tell("second")]));
    rig.disk.fail_appends([Fault::Held]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "two", "press-1").await;
    until("the step to be on its way to the store", async || {
        rig.disk.is_holding().then_some(())
    })
    .await;
    // The stop has reached the run's task once the driver answers what was
    // asked after it.
    let (stopped, ()) = tokio::join!(driver.stop_run(&run, Who::Me, HERE), async {
        driver.report().await.unwrap();
        rig.disk.let_go();
    });
    assert_eq!(stopped, Ok(()));
    assert_eq!(ended(&driver, &run).await, stopped_from(HERE));
    // It was written down that the step would be done, and it certainly was
    // not: the runner never heard of it.
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "planned", "stopped", "failed-step", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_stop_the_store_does_not_take_is_written_down_with_nobody_asking_again() {
    let rig = Rig::with(workflow("two", vec![tell("first"), tell("second")]));
    // Every step of this run is ready to go: only the stop keeps it.
    rig.disk.break_appends(true);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "two", "press-1").await;
    assert_eq!(
        driver.stop_run(&run, Who::Me, HERE).await,
        Err(DriverError::StopNotSaved)
    );
    rig.disk.break_appends(false);
    assert_eq!(ended(&driver, &run).await, stopped_from(HERE));
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "stopped", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_stop_during_a_step_that_cannot_be_saved_starts_no_other_step() {
    let rig = Rig::with(workflow("two", vec![tell("first"), tell("second")]));
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "two", "press-1").await;
    until("the first step to be called", async || {
        (rig.world.calls_of("test.tell").len() == 1).then_some(())
    })
    .await;
    rig.disk.break_appends(true);
    assert_eq!(
        driver.stop_run(&run, Who::Me, HERE).await,
        Err(DriverError::StopNotSaved)
    );
    rig.disk.break_appends(false);
    rig.world.let_go();
    until("the stop to be written down", async || {
        (count(&rig.disk.events(&run), "stopped") == 1).then_some(())
    })
    .await;
    a_few_tries_later().await;
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
    assert_eq!(count(&rig.disk.events(&run), "planned"), 1);
}

#[tokio::test]
async fn everything_stays_stopped_while_the_store_takes_nothing() {
    let rig = Rig::with(asks("one"));
    rig.keep(asks("two"));
    let (one, two) = {
        let driver = rig.driver().await;
        let one = rig.press(&driver, "one", "press-1").await;
        let two = rig.press(&driver, "two", "press-1").await;
        let asked = question(&driver, &one).await;
        question(&driver, &two).await;
        all_waiting(&driver).await;

        // Nothing can be written: neither the stop of a run, nor that
        // everything is stopped.
        rig.disk.break_appends(true);
        rig.disk.break_starts(true);
        let stopped = driver.stop_everything(Who::Me, HERE).await.unwrap();
        assert!(stopped.remembered.is_err());
        assert_eq!(stopped.runs.len(), 2);
        for (_, how) in &stopped.runs {
            assert_eq!(*how, Err(DriverError::StopNotSaved));
        }
        // It holds all the same: no run goes on and none starts.
        assert_eq!(
            driver
                .start_run(rig.request("two", "press-2"))
                .await
                .unwrap(),
            StartOutcome::NotRun {
                why: NotRunWhy::EverythingStopped
            }
        );
        let answered = say(&driver, &one, &asked, Answer::Yes).await;
        assert!(answered.is_err(), "{answered:?}");
        a_few_tries_later().await;
        assert_eq!(rig.world.calls(), []);

        // The runs can be written again, and the marker still cannot.
        rig.disk.break_appends(false);
        for run in [&one, &two] {
            assert_eq!(ended(&driver, run).await, stopped_from(HERE));
        }
        assert_eq!(rig.world.calls(), []);
        // Then it can, and that is written down with nobody asking again.
        rig.disk.break_starts(false);
        a_few_tries_later().await;
        (one, two)
    };
    // So it holds after a restart.
    let driver = rig.driver().await;
    assert_eq!(
        everything_stopped(&driver).await,
        Some((Who::Me, Some(HERE)))
    );
    for run in [&one, &two] {
        assert_eq!(ended(&driver, run).await, stopped_from(HERE));
    }
    // Once workflows may run again, nothing brings the stop back.
    let_run_again(&driver).await;
    a_few_tries_later().await;
    assert_eq!(driver.report().await.unwrap().everything_stopped, None);
    drop(driver);
    let driver = rig.driver().await;
    assert_eq!(driver.report().await.unwrap().everything_stopped, None);
}

#[tokio::test]
async fn runs_are_stopped_when_the_store_cannot_say_which_there_are() {
    let rig = Rig::with(asks("one"));
    rig.keep(asks("two"));
    let driver = rig.driver().await;
    let first = rig.press(&driver, "one", "press-1").await;
    let second = rig.press(&driver, "two", "press-1").await;
    question(&driver, &first).await;
    question(&driver, &second).await;
    all_waiting(&driver).await;

    // One workflow, by what the driver itself carries.
    rig.disk.break_lists(true);
    let stopped = driver
        .stop_workflow(&WorkflowId::from("one"), Who::Me, HERE)
        .await
        .unwrap();
    assert_eq!(stopped, [(first.clone(), Ok(()))]);
    assert_eq!(ended(&driver, &first).await, stopped_from(HERE));
    all_waiting(&driver).await;
    // With no run of it to name, it is said that the store failed, and never
    // that there was nothing to stop.
    assert!(
        driver
            .stop_workflow(&WorkflowId::from("three"), Who::Me, HERE)
            .await
            .is_err()
    );
    // Everything.
    let stopped = driver.stop_everything(Who::Me, HERE).await.unwrap();
    assert_eq!(stopped.remembered, Ok(()));
    assert_eq!(stopped.runs, [(second.clone(), Ok(()))]);
    rig.disk.break_lists(false);
    assert_eq!(ended(&driver, &second).await, stopped_from(HERE));
    assert_eq!(rig.world.calls(), []);
}
