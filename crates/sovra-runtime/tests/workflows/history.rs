//! What is kept of runs that are over: a workflow's newest runs up to a
//! number, and nothing of a workflow that was deleted. Never at the cost of a
//! run in progress, of the count for the day, or of a second run from an event
//! that was already used.

use sovra_core::workflows::{Answer, Outcome, RunId, WorkflowError, WorkflowId};
use sovra_runtime::workflows::{
    DriverError, Notice, Notices, RunChange, SetAsideWhy, StartOutcome, WorkflowDriver,
};

use super::support::{
    CrashPoint, DAY, Life, MINUTE, Rig, all_waiting, ask, ended, question, say, tell, until,
    workflow,
};

/// Presses **Run** and waits until that run has ended. The next one starts a
/// minute later.
async fn one_run(rig: &Rig, driver: &WorkflowDriver, workflow: &str, press: &str) -> RunId {
    let run = rig.press(driver, workflow, press).await;
    assert_eq!(ended(driver, &run).await, Outcome::Done);
    rig.advance(MINUTE);
    run
}

/// Presses **Try it** on a workflow that asks one question, says yes to it,
/// and waits until the try has ended.
async fn one_try(rig: &Rig, driver: &WorkflowDriver, workflow: &str, press: &str) -> RunId {
    let run = rig.try_it(driver, workflow, press).await;
    let asked = question(driver, &run).await;
    say(driver, &run, &asked, Answer::Yes)
        .await
        .expect("a try takes its answer");
    ended(driver, &run).await;
    rig.advance(1_000);
    run
}

/// Waits until exactly these runs are kept of `workflow`, whatever their
/// order.
async fn keeps(rig: &Rig, workflow: &str, runs: &[&RunId]) {
    let workflow = WorkflowId::from(workflow);
    let mut wanted: Vec<RunId> = runs.iter().map(|run| (*run).clone()).collect();
    wanted.sort();
    until("the history to be as it should", async || {
        let mut kept: Vec<RunId> = rig
            .disk
            .listed(&workflow)
            .into_iter()
            .map(|listing| listing.run)
            .collect();
        kept.sort();
        (kept == wanted).then_some(())
    })
    .await;
}

/// What was said of runs so far, up to and with the news that `last` was
/// forgotten.
async fn heard_until_forgotten(notices: &mut Notices, last: &RunId) -> Vec<(RunId, RunChange)> {
    let mut heard = Vec::new();
    loop {
        match notices.next().await.expect("the driver is still there") {
            Notice::Run { run, what, .. } => {
                let done = run == *last && what == RunChange::Forgotten;
                heard.push((run, what));
                if done {
                    return heard;
                }
            }
            other @ (Notice::NotRun { .. }
            | Notice::EverythingStopped { .. }
            | Notice::Missed { .. }) => panic!("not a notice about a run: {other:?}"),
        }
    }
}

#[tokio::test]
async fn beyond_the_limit_the_runs_that_started_first_go_and_none_of_today() {
    let rig = Rig::with(workflow("greet", vec![tell("tell")]));
    rig.keep(workflow("other", vec![tell("tell")]));
    rig.keep_only(3);
    let driver = rig.driver().await;
    let mut notices = driver.subscribe();

    // Five runs in one day are kept, although three is the limit: what may
    // still run today is counted from them.
    let mut first_day = Vec::new();
    for press in ["p1", "p2", "p3", "p4", "p5"] {
        first_day.push(one_run(&rig, &driver, "greet", press).await);
    }
    // Deleting a workflow has every history looked at, in the order of their
    // names. So once this one's has gone the other was looked at and let be.
    one_run(&rig, &driver, "other", "p1").await;
    rig.delete("other");
    keeps(&rig, "other", &[]).await;
    keeps(&rig, "greet", &first_day.iter().collect::<Vec<_>>()).await;

    // The day after, the first go until three are left.
    rig.advance(DAY);
    let next_day = one_run(&rig, &driver, "greet", "p6").await;
    keeps(&rig, "greet", &[&first_day[3], &first_day[4], &next_day]).await;
    // Each that went was told of once, the one that started first at the
    // front.
    let went: Vec<RunId> = heard_until_forgotten(&mut notices, &first_day[2])
        .await
        .into_iter()
        .filter(|(run, what)| *what == RunChange::Forgotten && first_day.contains(run))
        .map(|(run, _)| run)
        .collect();
    assert_eq!(went, first_day[..3]);

    // A run that went is not found any more, and its press starts nothing.
    assert_eq!(
        driver.run(&first_day[0]).await.unwrap_err(),
        DriverError::Workflow(WorkflowError::NotFound(first_day[0].to_string()))
    );
    assert_eq!(
        driver.start_run(rig.request("greet", "p1")).await.unwrap(),
        StartOutcome::AlreadyStarted {
            run: first_day[0].clone()
        }
    );
    assert_eq!(rig.world.calls_of("test.tell").len(), 7);
}

#[tokio::test]
async fn a_run_in_progress_stays_however_old_it_is() {
    let mut asks = workflow("asks", vec![ask("ask"), tell("after")]);
    // Its question is still open the next day.
    asks.limits.run_time_ms = 7 * 24 * 60 * 60_000;
    if let Some(sovra_core::workflows::Step::AskMeFirst(step)) = asks.steps.first_mut() {
        step.expires_after_ms = 3 * 24 * 60 * 60_000;
    }
    let rig = Rig::with(asks);
    rig.keep_only(1);
    let driver = rig.driver().await;
    let waits = rig.press(&driver, "asks", "p1").await;
    let asked = question(&driver, &waits).await;
    rig.advance(1_000);
    // Tries count among a workflow's runs, and do not wait for the one that
    // is going.
    for press in ["t1", "t2", "t3"] {
        one_try(&rig, &driver, "asks", press).await;
    }
    rig.advance(DAY);
    let latest = one_try(&rig, &driver, "asks", "t4").await;

    // Yesterday's tries go. The run that waits is older than all of them and
    // is still there to be answered.
    keeps(&rig, "asks", &[&waits, &latest]).await;
    assert_eq!(driver.open_questions().await.unwrap().len(), 1);
    say(&driver, &waits, &asked, Answer::Yes).await.unwrap();
    // Once it is over it is an old run like any other.
    keeps(&rig, "asks", &[&latest]).await;
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
}

#[tokio::test]
async fn a_deleted_workflow_leaves_no_run_behind_and_no_other_is_touched() {
    let mut gone = workflow("gone", vec![ask("ask"), tell("after")]);
    gone.limits.overlap = sovra_core::workflows::Overlap::Queue;
    let rig = Rig::with(gone);
    rig.keep(workflow("stays", vec![tell("tell")]));
    let driver = rig.driver().await;
    let over = rig.press(&driver, "gone", "p1").await;
    let asked = question(&driver, &over).await;
    say(&driver, &over, &asked, Answer::Yes).await.unwrap();
    ended(&driver, &over).await;
    // One waits for an answer, and another for its turn.
    let waits = rig.press(&driver, "gone", "p2").await;
    question(&driver, &waits).await;
    let behind = rig.press(&driver, "gone", "p3").await;
    let other = one_run(&rig, &driver, "stays", "p1").await;
    keeps(&rig, "gone", &[&over, &waits, &behind]).await;

    rig.delete("gone");
    keeps(&rig, "gone", &[]).await;
    keeps(&rig, "stays", &[&other]).await;
    // Nothing waits for the person any more, and nothing more was done.
    assert_eq!(driver.open_questions().await.unwrap(), []);
    all_waiting(&driver).await;
    assert_eq!(driver.report().await.unwrap().runs_known, 0);
    assert_eq!(rig.world.calls_of("test.tell").len(), 2);
    // The events of its runs stay used.
    for (press, run) in [("p1", over), ("p2", waits), ("p3", behind)] {
        assert_eq!(
            rig.disk.used_by(&WorkflowId::from("gone"), press),
            Some(run)
        );
    }
}

/// Nobody can end a run whose journal is damaged. It goes with its workflow
/// all the same.
#[tokio::test]
async fn a_damaged_run_goes_with_its_workflow() {
    let rig = Rig::with(workflow("hurt", vec![ask("ask"), tell("after")]));
    let hurt = {
        let driver = rig.driver().await;
        let hurt = rig.press(&driver, "hurt", "p1").await;
        question(&driver, &hurt).await;
        all_waiting(&driver).await;
        hurt
    };
    rig.disk.change_entry(&hurt, 0);
    let driver = rig.driver().await;
    let report = driver.report().await.unwrap();
    assert_eq!(report.set_aside.len(), 1);
    assert_eq!(report.set_aside[0].why, SetAsideWhy::Damaged);
    assert_eq!(rig.disk.runs(), std::slice::from_ref(&hurt));

    rig.delete("hurt");
    until("the damaged run to go", async || {
        let report = driver.report().await.unwrap();
        (rig.disk.runs().is_empty() && report.set_aside.is_empty()).then_some(())
    })
    .await;
}

/// Sovra closes after two of five runs have gone. The next one finds the
/// other three, and that their workflow was deleted.
#[tokio::test]
async fn a_history_that_was_half_removed_is_finished_at_the_next_start() {
    let rig = Rig::with(workflow("gone", vec![tell("tell")]));
    {
        let driver = rig.driver().await;
        for press in ["p1", "p2", "p3", "p4", "p5"] {
            one_run(&rig, &driver, "gone", press).await;
        }
    }
    let life = Life::until(CrashPoint::AfterWrite(2));
    let driver = rig.driver_for(&life).await;
    rig.delete("gone");
    life.died().await;
    assert_eq!(rig.disk.runs().len(), 3);
    drop(driver);

    let _driver = rig.driver().await;
    keeps(&rig, "gone", &[]).await;
}

/// A workflow Sovra cannot find is not a workflow a person deleted. Its
/// history stays, and is held to the limit like any other's, also for runs
/// from before there was one.
#[tokio::test]
async fn a_workflow_that_is_only_missing_keeps_its_history() {
    let rig = Rig::with(workflow("a-missing", vec![tell("tell")]));
    rig.keep(workflow("b-long", vec![tell("tell")]));
    let (missing, long) = {
        let driver = rig.driver().await;
        let mut missing = Vec::new();
        let mut long = Vec::new();
        for press in ["p1", "p2"] {
            missing.push(one_run(&rig, &driver, "a-missing", press).await);
        }
        for press in ["p1", "p2", "p3"] {
            long.push(one_run(&rig, &driver, "b-long", press).await);
        }
        (missing, long)
    };
    rig.lose_the_workflows();
    rig.keep_only(2);
    rig.advance(DAY);
    let _driver = rig.driver().await;
    // Workflows are looked at in the order of their names, so once this one
    // is done the one before it was.
    keeps(&rig, "b-long", &[&long[1], &long[2]]).await;
    keeps(&rig, "a-missing", &[&missing[0], &missing[1]]).await;
}

/// A store that fails is asked again, and loses nothing in between.
#[tokio::test]
async fn a_store_that_fails_is_asked_again() {
    let rig = Rig::with(workflow("gone", vec![tell("tell")]));
    let driver = rig.driver().await;
    let run = one_run(&rig, &driver, "gone", "p1").await;
    rig.disk.break_forgetting(true);
    rig.delete("gone");
    until("the store to be asked twice", async || {
        (rig.disk.times_asked_to_forget() >= 2).then_some(())
    })
    .await;
    keeps(&rig, "gone", &[&run]).await;
    rig.disk.break_forgetting(false);
    keeps(&rig, "gone", &[]).await;
}
