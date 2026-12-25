//! Stopping one run, every run of one workflow, and everything: each is in
//! the journal before the caller hears back, takes effect before the next
//! step, and holds after a restart.

use sovra_core::workflows::{
    ActedFrom, Answer, Definition, Outcome, Overlap, RunId, StopReason, Who, WorkflowError,
};
use sovra_runtime::workflows::{DriverError, NotRunWhy, SetAsideWhy, StartOutcome};

use super::support::{
    CrashPoint, Cue, Life, Rig, all_waiting, ask, count, ended, kinds, question, say, tell, until,
    workflow,
};

fn asks(id: &str) -> Definition {
    workflow(id, vec![ask("ask"), tell("tell")])
}

fn stopped_by_me() -> Outcome {
    Outcome::Stopped {
        why: StopReason::ByPerson {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        },
    }
}

#[tokio::test]
async fn stopping_a_run_that_waits_ends_it_and_nothing_more_runs() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "hello", "press-1").await;
    let asked = question(&driver, &run).await;
    all_waiting(&driver).await;

    driver
        .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    // The stop is in the journal by the time the caller hears back.
    assert!(kinds(&rig.disk.events(&run)).contains(&"stopped"));
    assert_eq!(ended(&driver, &run).await, stopped_by_me());
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "stopped", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
    assert_eq!(driver.open_questions().await.unwrap(), []);

    // A stopped run takes no answer and no second stop.
    assert_eq!(
        say(&driver, &run, &asked, Answer::Yes).await,
        Err(DriverError::Workflow(WorkflowError::RunFinished))
    );
    assert_eq!(
        driver
            .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
            .await,
        Err(DriverError::Workflow(WorkflowError::RunFinished))
    );
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_stop_while_a_step_runs_hears_the_step_out_and_starts_no_other() {
    let rig = Rig::with(workflow("two", vec![tell("first"), tell("second")]));
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "two", "press-1").await;
    until("the first step to be called", async || {
        (rig.world.calls_of("test.tell").len() == 1).then_some(())
    })
    .await;

    // The stop does not wait for the action.
    driver
        .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "planned", "stopped"]
    );

    rig.world.let_go();
    assert_eq!(ended(&driver, &run).await, stopped_by_me());
    // How the running step ended is still written down. The next step is not
    // started.
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "planned", "stopped", "finished-step", "ended"]
    );
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
}

#[tokio::test]
async fn a_stop_that_sovra_died_on_still_holds_after_the_restart() {
    let rig = Rig::with(asks("hello"));
    // Three entries: started, asked, stopped. The driver dies on the third,
    // before it could end the run.
    let life = Life::until(CrashPoint::AfterWrite(3));
    let run = {
        let driver = rig.driver_for(&life).await;
        let run = rig.press(&driver, "hello", "press-1").await;
        question(&driver, &run).await;
        tokio::select! {
            () = life.died() => {}
            _ = driver.stop_run(&run, Who::Me, ActedFrom::ThisComputer) => life.died().await,
        }
        run
    };
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "stopped"]
    );

    let driver = rig.driver().await;
    assert_eq!(ended(&driver, &run).await, stopped_by_me());
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "stopped", "resumed", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
}

/// One run that asks and one that waits behind it, of the workflow "line".
async fn two_in_line(
    rig: &Rig,
    driver: &sovra_runtime::workflows::WorkflowDriver,
) -> (RunId, RunId) {
    let first = rig.press(driver, "line", "press-1").await;
    rig.advance(1_000);
    let second = rig.press(driver, "line", "press-2").await;
    question(driver, &first).await;
    all_waiting(driver).await;
    (first, second)
}

fn line() -> Definition {
    let mut definition = asks("line");
    definition.limits.overlap = Overlap::Queue;
    definition
}

#[tokio::test]
async fn stopping_a_workflow_stops_each_of_its_runs_and_no_other() {
    let rig = Rig::with(line());
    rig.keep(asks("other"));
    let driver = rig.driver().await;
    let (first, second) = two_in_line(&rig, &driver).await;
    let other = rig.press(&driver, "other", "press-1").await;
    question(&driver, &other).await;

    let mut stopped = driver
        .stop_workflow(&line().id, Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    stopped.sort_by(|one, other| one.0.cmp(&other.0));
    let mut expected = vec![(first.clone(), Ok(())), (second.clone(), Ok(()))];
    expected.sort_by(|one, other| one.0.cmp(&other.0));
    assert_eq!(stopped, expected);
    for run in [&first, &second] {
        assert_eq!(ended(&driver, run).await, stopped_by_me());
    }
    // The run that waited its turn was stopped where it stood.
    assert_eq!(
        kinds(&rig.disk.events(&second)),
        ["started", "stopped", "ended"]
    );

    // The other workflow's run is untouched, and this workflow may start again.
    all_waiting(&driver).await;
    assert_eq!(driver.runs_in_progress().await.unwrap().len(), 1);
    assert_eq!(kinds(&rig.disk.events(&other)), ["started", "asked"]);
    let again = driver
        .start_run(rig.request("line", "press-3"))
        .await
        .unwrap();
    assert!(matches!(again, StartOutcome::Started { .. }));
    assert_eq!(rig.world.calls(), []);

    // After a restart the stopped runs are still stopped, and nothing else is.
    drop(driver);
    let driver = rig.driver().await;
    all_waiting(&driver).await;
    for run in [&first, &second] {
        assert_eq!(ended(&driver, run).await, stopped_by_me());
        assert_eq!(count(&rig.disk.events(run), "resumed"), 0);
    }
    assert_eq!(driver.runs_in_progress().await.unwrap().len(), 2);
    assert_eq!(driver.open_questions().await.unwrap().len(), 2);
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn stopping_everything_stops_every_run_and_refuses_starts_until_resumed() {
    let rig = Rig::with(line());
    rig.keep(asks("other"));
    let (first, second, other) = {
        let driver = rig.driver().await;
        let (first, second) = two_in_line(&rig, &driver).await;
        let other = rig.press(&driver, "other", "press-1").await;
        question(&driver, &other).await;

        let stopped = driver
            .stop_everything(Who::Me, ActedFrom::ThisComputer)
            .await
            .unwrap();
        assert_eq!(stopped.remembered, Ok(()));
        assert_eq!(stopped.runs.len(), 3);
        assert!(stopped.runs.iter().all(|(_, how)| *how == Ok(())));
        for run in [&first, &second, &other] {
            assert_eq!(ended(&driver, run).await, stopped_by_me());
        }
        assert_eq!(driver.runs_in_progress().await.unwrap(), []);

        // Nothing starts, and what did not start is kept where it can be seen.
        let refused = driver
            .start_run(rig.request("other", "press-2"))
            .await
            .unwrap();
        let why = NotRunWhy::EverythingStopped;
        assert_eq!(refused, StartOutcome::NotRun { why });
        let report = driver.report().await.unwrap();
        assert_eq!(report.everything_stopped, Some(Who::Me));
        assert_eq!(report.not_run.len(), 1);
        assert_eq!(report.not_run[0].why, why);
        (first, second, other)
    };

    // It is remembered across a restart.
    {
        let driver = rig.driver().await;
        let report = driver.report().await.unwrap();
        assert_eq!(report.everything_stopped, Some(Who::Me));
        let refused = driver
            .start_run(rig.request("other", "press-3"))
            .await
            .unwrap();
        assert!(matches!(refused, StartOutcome::NotRun { .. }));
        assert_eq!(driver.runs_in_progress().await.unwrap(), []);

        driver.resume_everything().await.unwrap();
        assert_eq!(driver.report().await.unwrap().everything_stopped, None);
        let run = rig.press(&driver, "other", "press-4").await;
        question(&driver, &run).await;
    }

    // And so is letting workflows run again. Runs that were stopped stay so.
    let driver = rig.driver().await;
    assert_eq!(driver.report().await.unwrap().everything_stopped, None);
    assert_eq!(driver.runs_in_progress().await.unwrap().len(), 1);
    for run in [&first, &second, &other] {
        assert_eq!(ended(&driver, run).await, stopped_by_me());
    }
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn stopping_everything_is_finished_by_the_next_sovra_when_this_one_dies_half_way() {
    let rig = Rig::with(asks("one"));
    rig.keep(asks("two"));
    // Four entries bring both runs to their questions. The fifth records
    // that everything is stopped, and the driver dies on it, before any run
    // was told.
    let life = Life::until(CrashPoint::AfterWrite(5));
    let runs = {
        let driver = rig.driver_for(&life).await;
        let one = rig.press(&driver, "one", "press-1").await;
        let two = rig.press(&driver, "two", "press-1").await;
        question(&driver, &one).await;
        question(&driver, &two).await;
        tokio::select! {
            () = life.died() => {}
            _ = driver.stop_everything(Who::Me, ActedFrom::ThisComputer) => life.died().await,
        }
        [one, two]
    };
    for run in &runs {
        assert_eq!(kinds(&rig.disk.events(run)), ["started", "asked"]);
    }

    let driver = rig.driver().await;
    assert_eq!(
        driver.report().await.unwrap().everything_stopped,
        Some(Who::Me)
    );
    for run in &runs {
        assert_eq!(ended(&driver, run).await, stopped_by_me());
        assert_eq!(
            kinds(&rig.disk.events(run)),
            ["started", "asked", "resumed", "stopped", "ended"]
        );
    }
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_run_whose_workflow_is_gone_is_set_aside_and_can_still_be_stopped() {
    let rig = Rig::with(asks("hello"));
    let (run, asked) = {
        let driver = rig.driver().await;
        let run = rig.press(&driver, "hello", "press-1").await;
        let asked = question(&driver, &run).await;
        (run, asked)
    };
    rig.lose_the_workflows();

    let driver = rig.driver().await;
    let report = driver.report().await.unwrap();
    assert_eq!(report.set_aside.len(), 1);
    assert_eq!(report.set_aside[0].run, run);
    assert_eq!(report.set_aside[0].why, SetAsideWhy::NoDefinition);
    // An answer would have nothing to follow it, so it is not used up.
    assert_eq!(
        say(&driver, &run, &asked, Answer::Yes).await,
        Err(DriverError::UnknownWorkflow)
    );
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "resumed"]
    );

    driver
        .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    assert_eq!(ended(&driver, &run).await, stopped_by_me());
    assert_eq!(rig.world.calls(), []);
}
