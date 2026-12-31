//! Someone who presses **Stop** and then **Run** means both. The start waits
//! until the run that was stopped is over, never begins while a step of it is
//! still being carried out, and is taken away by a second **Stop**.

use sovra_core::workflows::{
    ActedFrom, Definition, Outcome, Overlap, RunId, StopReason, Who, WorkflowId,
};
use sovra_runtime::workflows::{
    DriverError, StartOutcome, StartTrigger, WAITING_ITS_TURN, WorkflowDriver,
};

use super::support::{
    CrashPoint, Cue, Fault, Life, Rig, count, ended, kinds, tell, until, workflow,
};

const HERE: ActedFrom = ActedFrom::ThisComputer;
const WAITS: &str = "It starts when the run that was stopped has finished its last step.";

/// Two steps, by the limits a new workflow has: a run that is due while
/// another is going is skipped, and a step has a minute.
fn two_steps() -> Definition {
    workflow("two", vec![tell("first"), tell("second")])
}

fn stopped_by_me() -> Outcome {
    Outcome::Stopped {
        why: StopReason::ByPerson {
            by: Who::Me,
            from: HERE,
        },
    }
}

/// Waits until the runner has been called this many times, whoever for.
async fn called(rig: &Rig, times: usize) {
    until("the runner to be called", async || {
        (rig.world.calls().len() == times).then_some(())
    })
    .await;
}

/// Whose steps reached the runner, in order.
fn callers(rig: &Rig) -> Vec<RunId> {
    rig.world.calls().into_iter().map(|seen| seen.run).collect()
}

/// A run whose first step is being carried out right now.
async fn in_its_first_step(rig: &Rig, driver: &WorkflowDriver) -> RunId {
    let run = rig.press(driver, "two", "press-1").await;
    called(rig, 1).await;
    run
}

async fn stop(driver: &WorkflowDriver, run: &RunId) {
    driver
        .stop_run(run, Who::Me, HERE)
        .await
        .expect("a run can be stopped");
}

/// Presses **Run** a moment later and gives back the run that waits.
async fn run_and_wait(rig: &Rig, driver: &WorkflowDriver, press: &str) -> RunId {
    rig.advance(1_000);
    match driver.start_run(rig.request("two", press)).await {
        Ok(StartOutcome::Queued { run }) => run,
        other => panic!("the press was to wait for the stopped run: {other:?}"),
    }
}

/// Long enough for a run that may begin to have begun.
async fn a_moment_later(driver: &WorkflowDriver) {
    driver
        .look_at_timers()
        .await
        .expect("the driver is still there");
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
}

#[tokio::test]
async fn run_after_stop_begins_when_the_last_step_is_over_and_not_before() {
    let rig = Rig::with(two_steps());
    rig.world.cue("test.tell", [Cue::Hold, Cue::Hold]);
    let driver = rig.driver().await;
    let first = in_its_first_step(&rig, &driver).await;
    stop(&driver, &first).await;
    let second = run_and_wait(&rig, &driver, "press-2").await;

    // It is recorded at once and says what it waits for.
    let shown = driver.run(&second).await.unwrap();
    assert!(shown.waiting_its_turn && shown.after_a_stopped_run);
    assert_eq!(shown.status_words(), WAITS);
    assert_eq!(kinds(&rig.disk.events(&second)), ["started"]);

    // The same press is still that run. Another one while it waits is
    // skipped, and so is a start that comes by itself.
    assert_eq!(
        driver.start_run(rig.request("two", "press-2")).await,
        Ok(StartOutcome::AlreadyStarted {
            run: second.clone()
        })
    );
    assert_eq!(
        driver.start_run(rig.request("two", "press-3")).await,
        Ok(StartOutcome::Skipped)
    );
    let mut due = rig.request("two", "none");
    due.trigger = StartTrigger::AtATime {
        due_at: rig.now(),
        held: None,
    };
    assert_eq!(driver.start_run(due).await, Ok(StartOutcome::Skipped));

    // The last step takes nearly all the time it has. The start still waits.
    rig.advance(55_000);
    a_moment_later(&driver).await;
    assert_eq!(callers(&rig), std::slice::from_ref(&first));
    assert_eq!(kinds(&rig.disk.events(&second)), ["started"]);

    // Its own first step is held too, so what was true when it began can be
    // seen: the run before it was over, and that is in its history.
    rig.world.let_go();
    called(&rig, 2).await;
    assert_eq!(callers(&rig), [first.clone(), second.clone()]);
    assert_eq!(
        kinds(&rig.disk.events(&first)),
        ["started", "planned", "stopped", "finished-step", "ended"]
    );
    let shown = driver.run(&second).await.unwrap();
    assert!(!shown.waiting_its_turn && !shown.after_a_stopped_run);

    rig.world.let_go();
    assert_eq!(ended(&driver, &first).await, stopped_by_me());
    assert_eq!(ended(&driver, &second).await, Outcome::Done);
    assert_eq!(callers(&rig), [first, second.clone(), second]);
}

#[tokio::test]
async fn a_start_by_itself_is_still_skipped_for_a_run_that_was_stopped() {
    let rig = Rig::with(two_steps());
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let first = in_its_first_step(&rig, &driver).await;
    stop(&driver, &first).await;

    let mut due = rig.request("two", "none");
    due.trigger = StartTrigger::AtATime {
        due_at: rig.now(),
        held: None,
    };
    assert_eq!(driver.start_run(due).await, Ok(StartOutcome::Skipped));
    // It is written down with the workflow's other set times, and takes no
    // room from the presses that are listed here.
    assert_eq!(driver.report().await.unwrap().not_run, []);

    rig.world.let_go();
    assert_eq!(ended(&driver, &first).await, stopped_by_me());
    assert_eq!(rig.disk.runs(), [first]);
}

/// The second press arrives while the stop is still on its way to the disk.
/// The driver has it and lets nothing go on without it, so the press counts.
#[tokio::test]
async fn stop_and_run_at_the_same_moment_are_both_done() {
    let rig = Rig::with(two_steps());
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let first = in_its_first_step(&rig, &driver).await;

    rig.disk.fail_appends([Fault::Held]);
    let (stopped, second) = tokio::join!(driver.stop_run(&first, Who::Me, HERE), async {
        let second = run_and_wait(&rig, &driver, "press-2").await;
        assert_eq!(kinds(&rig.disk.events(&first)), ["started", "planned"]);
        rig.disk.let_go();
        second
    });
    assert_eq!(stopped, Ok(()));

    rig.world.let_go();
    assert_eq!(ended(&driver, &first).await, stopped_by_me());
    assert_eq!(ended(&driver, &second).await, Outcome::Done);
    assert_eq!(callers(&rig), [first, second.clone(), second]);
}

/// The ways to press **Stop** a second time.
#[derive(Debug, Clone, Copy)]
enum Again {
    /// On the run that was stopped, as on a screen that still shows it.
    StoppedRun,
    /// On the one that waits.
    WaitingRun,
    /// On the whole workflow.
    WholeWorkflow,
}

#[tokio::test]
async fn a_second_stop_takes_the_waiting_start_away() {
    for again in [Again::StoppedRun, Again::WaitingRun, Again::WholeWorkflow] {
        let rig = Rig::with(two_steps());
        rig.world.cue("test.tell", [Cue::Hold]);
        let driver = rig.driver().await;
        let first = in_its_first_step(&rig, &driver).await;
        stop(&driver, &first).await;
        let second = run_and_wait(&rig, &driver, "press-2").await;

        match again {
            Again::StoppedRun => stop(&driver, &first).await,
            Again::WaitingRun => stop(&driver, &second).await,
            Again::WholeWorkflow => {
                let stopped = driver
                    .stop_workflow(&WorkflowId::from("two"), Who::Me, HERE)
                    .await
                    .unwrap();
                assert!(stopped.iter().all(|(_, how)| *how == Ok(())), "{stopped:?}");
            }
        }
        // In its history by the time the second press is answered.
        assert_eq!(count(&rig.disk.events(&second), "stopped"), 1, "{again:?}");
        assert_eq!(ended(&driver, &second).await, stopped_by_me(), "{again:?}");
        assert_eq!(
            kinds(&rig.disk.events(&second)),
            ["started", "stopped", "ended"],
            "{again:?}"
        );
        // Stopped once, however often it was pressed.
        assert_eq!(count(&rig.disk.events(&first), "stopped"), 1, "{again:?}");

        // And another Run after that means what it says too.
        let third = run_and_wait(&rig, &driver, "press-3").await;
        rig.world.let_go();
        assert_eq!(ended(&driver, &first).await, stopped_by_me(), "{again:?}");
        assert_eq!(ended(&driver, &third).await, Outcome::Done, "{again:?}");
        assert_eq!(
            callers(&rig),
            [first, third.clone(), third],
            "{again:?}: nothing of the start that was taken away ran"
        );
    }
}

/// Pressing **Stop** twice in a row stops one run. What waited its turn before
/// the first press is another matter, and stays.
#[tokio::test]
async fn a_second_stop_leaves_a_run_that_waited_before_the_first() {
    let mut definition = two_steps();
    definition.limits.overlap = Overlap::Queue;
    let rig = Rig::with(definition);
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let first = in_its_first_step(&rig, &driver).await;
    let earlier = run_and_wait(&rig, &driver, "press-2").await;
    assert_eq!(
        driver.run(&earlier).await.unwrap().status_words(),
        WAITING_ITS_TURN
    );

    stop(&driver, &first).await;
    stop(&driver, &first).await;
    assert_eq!(
        driver.report().await.unwrap().queued,
        std::slice::from_ref(&earlier)
    );
    // Now all it waits for was stopped, and it says so.
    assert_eq!(driver.run(&earlier).await.unwrap().status_words(), WAITS);

    // One that is asked for now goes behind it, so it waits for more than
    // the stopped run. A third press on Stop takes away that one alone.
    let later = run_and_wait(&rig, &driver, "press-3").await;
    assert_eq!(
        driver.run(&later).await.unwrap().status_words(),
        WAITING_ITS_TURN
    );
    stop(&driver, &first).await;
    assert_eq!(ended(&driver, &later).await, stopped_by_me());

    rig.world.let_go();
    assert_eq!(ended(&driver, &first).await, stopped_by_me());
    assert_eq!(ended(&driver, &earlier).await, Outcome::Done);
    assert_eq!(callers(&rig), [first, earlier.clone(), earlier]);
}

#[tokio::test]
async fn a_last_step_that_never_answers_is_given_up_on_and_then_the_start_begins() {
    let rig = Rig::with(two_steps());
    rig.world.cue("test.tell", [Cue::Hang]);
    let driver = rig.driver().await;
    let first = in_its_first_step(&rig, &driver).await;
    stop(&driver, &first).await;
    let second = run_and_wait(&rig, &driver, "press-2").await;
    a_moment_later(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&second)), ["started"]);

    rig.advance(60_000);
    driver.look_at_timers().await.unwrap();
    assert_eq!(ended(&driver, &first).await, stopped_by_me());
    assert_eq!(ended(&driver, &second).await, Outcome::Done);
    assert_eq!(callers(&rig), [first, second.clone(), second]);
}

/// The disk fails while a step is carried out, so the stop is not written
/// down at once and nobody hears how the step ended. The run is over only
/// when that step's time is, and the start waits for that as well.
#[tokio::test]
async fn a_start_waits_for_a_stopped_run_whose_step_nobody_heard_the_end_of() {
    let rig = Rig::with(two_steps());
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let first = in_its_first_step(&rig, &driver).await;

    rig.disk.break_appends(true);
    assert_eq!(
        driver.stop_run(&first, Who::Me, HERE).await,
        Err(DriverError::StopNotSaved)
    );
    let second = run_and_wait(&rig, &driver, "press-2").await;
    rig.disk.break_appends(false);
    until("the stop to be written down", async || {
        let report = driver.report().await.unwrap();
        report.stops_not_saved.is_empty().then_some(())
    })
    .await;

    // The driver asks for no stop any more. That the run was stopped is in
    // its history, and it is still in the way.
    a_moment_later(&driver).await;
    assert_eq!(count(&rig.disk.events(&first), "stopped"), 1);
    assert_eq!(count(&rig.disk.events(&first), "ended"), 0);
    assert_eq!(kinds(&rig.disk.events(&second)), ["started"]);
    assert_eq!(driver.run(&second).await.unwrap().status_words(), WAITS);
    assert_eq!(
        driver.start_run(rig.request("two", "press-3")).await,
        Ok(StartOutcome::Skipped)
    );

    rig.advance(60_000);
    driver.look_at_timers().await.unwrap();
    assert_eq!(ended(&driver, &first).await, stopped_by_me());
    assert_eq!(ended(&driver, &second).await, Outcome::Done);
    assert_eq!(callers(&rig), [first, second.clone(), second]);
}

/// Sovra dies on the very entry that records the waiting start, while the
/// last step of the stopped run is being carried out.
#[tokio::test]
async fn a_restart_ends_the_stopped_run_and_then_the_start_begins() {
    let rig = Rig::with(two_steps());
    rig.world.cue("test.tell", [Cue::Hold]);
    // Started, planned, stopped, and the second run's start.
    let life = Life::until(CrashPoint::AfterWrite(4));
    let first = {
        let driver = rig.driver_for(&life).await;
        let first = in_its_first_step(&rig, &driver).await;
        stop(&driver, &first).await;
        tokio::select! {
            () = life.died() => {}
            answered = driver.start_run(rig.request("two", "press-2")) => {
                panic!("a dead driver answered: {answered:?}")
            }
        }
        first
    };
    let second = rig
        .disk
        .runs()
        .into_iter()
        .find(|run| *run != first)
        .expect("the start was recorded");
    assert_eq!(kinds(&rig.disk.events(&second)), ["started"]);

    let driver = rig.driver().await;
    assert_eq!(ended(&driver, &first).await, stopped_by_me());
    assert_eq!(ended(&driver, &second).await, Outcome::Done);
    // The step that was cut off is not done again, and nothing of the second
    // run came before the first was over.
    assert_eq!(callers(&rig), [first, second.clone(), second.clone()]);
    // The press nobody was answered for is that run, and starts no other.
    assert_eq!(
        driver.start_run(rig.request("two", "press-2")).await,
        Ok(StartOutcome::AlreadyStarted { run: second })
    );
    assert_eq!(rig.disk.runs().len(), 2);
}
