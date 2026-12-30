//! Starting: one event is one run, and a workflow's own limits decide whether
//! a run that is due starts, waits its turn, is skipped or is not run.

use std::collections::BTreeSet;

use sovra_core::workflows::{
    Answer, Choice, Definition, LimitHit, NotRunReason, Outcome, Overlap, RunId, StopReason,
    TriggerEventId, WorkflowError,
};
use sovra_runtime::workflows::{DriverError, NotRunWhy, StartOutcome};

use super::support::{
    CrashPoint, Cue, DAY, Life, Rig, act, all_waiting, ask, ended, question, say, tell, text,
    workflow,
};

/// Asks, then tells: a run of it waits until it is answered.
fn asks(id: &str) -> Definition {
    workflow(id, vec![ask("ask"), tell("tell")])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_event_delivered_twenty_times_at_once_starts_one_run() {
    let rig = Rig::with(workflow("hello", vec![tell("tell")]));
    let driver = rig.driver().await;

    let mut deliveries = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let driver = driver.clone();
        let request = rig.request("hello", "press-1");
        deliveries.spawn(async move { driver.start_run(request).await });
    }
    let mut started = Vec::new();
    let mut already = BTreeSet::new();
    while let Some(outcome) = deliveries.join_next().await {
        match outcome.unwrap().unwrap() {
            StartOutcome::Started { run } => started.push(run),
            StartOutcome::AlreadyStarted { run } => {
                already.insert(run);
            }
            other @ (StartOutcome::Queued { .. }
            | StartOutcome::Skipped
            | StartOutcome::NotRun { .. }) => panic!("a delivery of the same event: {other:?}"),
        }
    }
    // One delivery started the run, and every other was told which run.
    assert_eq!(started.len(), 1);
    assert!(already.iter().all(|run| *run == started[0]));
    assert_eq!(rig.disk.runs(), started);
    assert_eq!(ended(&driver, &started[0]).await, Outcome::Done);
    // One run, one effect.
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
    assert_eq!(rig.world.done("test.tell"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_event_through_two_drivers_at_once_starts_one_run() {
    let rig = Rig::with(asks("hello"));
    let first = rig.driver().await;
    let second = rig.driver().await;

    let mut deliveries = tokio::task::JoinSet::new();
    for delivery in 0..20 {
        let driver = if delivery % 2 == 0 { &first } else { &second }.clone();
        let request = rig.request("hello", "press-1");
        deliveries.spawn(async move { driver.start_run(request).await });
    }
    let mut runs = BTreeSet::new();
    let mut started = 0;
    while let Some(outcome) = deliveries.join_next().await {
        match outcome.unwrap().unwrap() {
            StartOutcome::Started { run } => {
                started += 1;
                runs.insert(run);
            }
            StartOutcome::AlreadyStarted { run } => {
                runs.insert(run);
            }
            other @ (StartOutcome::Queued { .. }
            | StartOutcome::Skipped
            | StartOutcome::NotRun { .. }) => panic!("a delivery of the same event: {other:?}"),
        }
    }
    // The store let one of them claim the event, whichever driver asked.
    assert_eq!(started, 1);
    assert_eq!(runs.len(), 1);
    assert_eq!(rig.disk.runs().len(), 1);
}

#[tokio::test]
async fn a_workflow_that_skips_does_not_start_a_second_run_while_one_is_going() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;
    let first = rig.press(&driver, "hello", "press-1").await;
    let asked = question(&driver, &first).await;

    let second = driver
        .start_run(rig.request("hello", "press-2"))
        .await
        .unwrap();
    assert_eq!(second, StartOutcome::Skipped);
    // The same press again is still the run it started, not a skip.
    let again = driver
        .start_run(rig.request("hello", "press-1"))
        .await
        .unwrap();
    assert_eq!(again, StartOutcome::AlreadyStarted { run: first.clone() });
    assert_eq!(rig.disk.runs(), std::slice::from_ref(&first));
    // The press is on the not-run list, once, with the reason.
    let not_run = driver.report().await.unwrap().not_run;
    let listed: Vec<_> = not_run.iter().map(|one| (&one.trigger, one.why)).collect();
    assert_eq!(
        listed,
        [(&TriggerEventId::by_hand("press-2"), NotRunWhy::StillGoing)]
    );

    say(&driver, &first, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &first).await, Outcome::Done);
    let third = driver
        .start_run(rig.request("hello", "press-3"))
        .await
        .unwrap();
    assert!(matches!(third, StartOutcome::Started { .. }));
}

/// A workflow whose runs wait their turn, two at most.
fn queues() -> Definition {
    let mut definition = asks("line");
    definition.limits.overlap = Overlap::Queue;
    definition.limits.queue_at_most = 2;
    definition
}

async fn press_and_tick(
    rig: &Rig,
    driver: &sovra_runtime::workflows::WorkflowDriver,
    press: &str,
) -> StartOutcome {
    // Each press a moment after the last, so "who waited longest" has an answer.
    rig.advance(1_000);
    driver
        .start_run(rig.request("line", press))
        .await
        .expect("the start is not refused")
}

fn queued(outcome: StartOutcome) -> RunId {
    match outcome {
        StartOutcome::Queued { run } => run,
        other => panic!("expected the run to wait its turn: {other:?}"),
    }
}

#[tokio::test]
async fn runs_wait_their_turn_and_one_too_many_goes_on_the_not_run_list() {
    let rig = Rig::with(queues());
    let driver = rig.driver().await;

    let first = rig.press(&driver, "line", "press-1").await;
    let second = queued(press_and_tick(&rig, &driver, "press-2").await);
    let third = queued(press_and_tick(&rig, &driver, "press-3").await);
    let fourth = press_and_tick(&rig, &driver, "press-4").await;
    let full = NotRunWhy::Limit(NotRunReason::QueueFull);
    assert_eq!(fourth, StartOutcome::NotRun { why: full });

    // The run that did not happen is kept where a person can see it, and it
    // claimed nothing.
    let report = driver.report().await.unwrap();
    assert_eq!(report.queued, [second.clone(), third.clone()]);
    assert_eq!(report.not_run.len(), 1);
    assert_eq!(report.not_run[0].why, full);
    assert_eq!(
        report.not_run[0].trigger,
        TriggerEventId::by_hand("press-4")
    );
    assert_eq!(rig.disk.runs().len(), 3);

    // A run that waits its turn is in the journal and has started nothing.
    all_waiting(&driver).await;
    assert_eq!(rig.disk.events(&second).len(), 1);
    assert_eq!(rig.disk.events(&third).len(), 1);
    // The same press while it waits is still that run.
    let again = driver
        .start_run(rig.request("line", "press-2"))
        .await
        .unwrap();
    assert_eq!(
        again,
        StartOutcome::AlreadyStarted {
            run: second.clone()
        }
    );

    // Each goes when the one before it has ended, oldest first.
    for (run, behind) in [(&first, 2), (&second, 1), (&third, 0)] {
        let asked = question(&driver, run).await;
        all_waiting(&driver).await;
        assert_eq!(driver.report().await.unwrap().queued.len(), behind);
        assert_eq!(driver.open_questions().await.unwrap().len(), 1);
        say(&driver, run, &asked, Answer::Yes).await.unwrap();
        assert_eq!(ended(&driver, run).await, Outcome::Done);
    }
    assert_eq!(rig.world.calls_of("test.tell").len(), 3);
}

#[tokio::test]
async fn runs_that_wait_their_turn_still_wait_after_a_restart() {
    let rig = Rig::with(queues());
    let (first, second, third) = {
        let driver = rig.driver().await;
        let first = rig.press(&driver, "line", "press-1").await;
        let second = queued(press_and_tick(&rig, &driver, "press-2").await);
        let third = queued(press_and_tick(&rig, &driver, "press-3").await);
        question(&driver, &first).await;
        all_waiting(&driver).await;
        (first, second, third)
    };

    let driver = rig.driver().await;
    all_waiting(&driver).await;
    let report = driver.report().await.unwrap();
    assert_eq!(report.runs_known, 3);
    // In the order they were asked for, as before the restart.
    assert_eq!(report.queued, [second.clone(), third.clone()]);
    // Still only the first has asked anything.
    assert_eq!(driver.open_questions().await.unwrap().len(), 1);

    for run in [&first, &second, &third] {
        let asked = question(&driver, run).await;
        say(&driver, run, &asked, Answer::Yes).await.unwrap();
        assert_eq!(ended(&driver, run).await, Outcome::Done);
    }
}

#[tokio::test]
async fn a_restart_gives_a_run_that_had_not_begun_its_turn_when_nothing_else_is_going() {
    let rig = Rig::with(queues());
    // Five entries: both runs started, the first asked, was answered no, and
    // ended. The driver is stopped dead on that last one, before it could
    // tell the second run to go.
    let life = Life::until(CrashPoint::AfterWrite(5));
    let second = {
        let driver = rig.driver_for(&life).await;
        let first = rig.press(&driver, "line", "press-1").await;
        let second = queued(press_and_tick(&rig, &driver, "press-2").await);
        let asked = question(&driver, &first).await;
        tokio::select! {
            () = life.died() => {}
            _ = say(&driver, &first, &asked, Answer::No) => life.died().await,
        }
        second
    };
    assert_eq!(rig.disk.events(&second).len(), 1);

    let driver = rig.driver().await;
    let asked = question(&driver, &second).await;
    say(&driver, &second, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &second).await, Outcome::Done);
}

/// A run's time counts from when its event was claimed. One that waits its
/// turn past its own limit ends without ever starting a step.
#[tokio::test]
async fn a_run_that_waits_its_turn_past_its_own_time_ends_without_starting() {
    let mut definition = workflow("line", vec![tell("tell")]);
    definition.limits.overlap = Overlap::Queue;
    definition.limits.run_time_ms = 60 * 60_000;
    let rig = Rig::with(definition);
    // The first run's step fails every try, so it waits for a person, for
    // as long as that takes.
    rig.world
        .cue("test.tell", [Cue::Refuse, Cue::Refuse, Cue::Refuse]);
    let driver = rig.driver().await;
    let first = rig.press(&driver, "line", "press-1").await;
    let trouble = question(&driver, &first).await;
    let second = queued(press_and_tick(&rig, &driver, "press-2").await);
    all_waiting(&driver).await;

    // An hour is all a run of this workflow has.
    rig.advance(60 * 60_000);
    driver.look_at_timers().await.unwrap();
    assert_eq!(
        ended(&driver, &second).await,
        Outcome::Stopped {
            why: StopReason::Limit {
                limit: LimitHit::RunTime
            }
        }
    );
    assert_eq!(rig.disk.events(&second).len(), 3);
    // Only the first run's three tries ever reached the runner.
    assert_eq!(rig.world.calls().len(), 3);
    assert!(rig.world.calls().iter().all(|seen| seen.run == first));

    // The first run still waits, and can still be decided.
    all_waiting(&driver).await;
    assert_eq!(driver.report().await.unwrap().runs_known, 1);
    let leave = Answer::Decision {
        choice: Choice::LeaveIt,
    };
    say(&driver, &first, &trouble, leave).await.unwrap();
    assert!(matches!(
        ended(&driver, &first).await,
        Outcome::Failed { .. }
    ));
}

#[tokio::test]
async fn the_daily_limit_puts_a_run_on_the_not_run_list_until_the_next_day() {
    let mut definition = workflow("daily", vec![tell("tell")]);
    definition.limits.runs_per_day = 2;
    let rig = Rig::with(definition);
    let driver = rig.driver().await;

    for press in ["press-1", "press-2"] {
        let run = rig.press(&driver, "daily", press).await;
        assert_eq!(ended(&driver, &run).await, Outcome::Done);
    }
    let third = driver
        .start_run(rig.request("daily", "press-3"))
        .await
        .unwrap();
    let limit = NotRunWhy::Limit(NotRunReason::DailyLimit);
    assert_eq!(third, StartOutcome::NotRun { why: limit });
    let report = driver.report().await.unwrap();
    assert_eq!(report.not_run.len(), 1);
    assert_eq!(report.not_run[0].at, rig.now());
    assert_eq!(
        limit.words(),
        "This workflow has reached its limit on runs for today."
    );
    assert_eq!(rig.disk.runs().len(), 2);

    // The count is of the person's own day.
    rig.advance(DAY);
    let run = rig.press(&driver, "daily", "press-3").await;
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(rig.world.calls_of("test.tell").len(), 3);
}

#[tokio::test]
async fn a_version_sovra_does_not_have_and_a_workflow_that_is_not_ready_are_refused() {
    let rig = Rig::with(workflow("hello", vec![tell("tell")]));
    // A step that cannot be put back with no question before it: the checker
    // refuses to let it start.
    rig.keep(workflow(
        "unasked",
        vec![act("send", "test.send", [("text", text("Paid"))])],
    ));
    let driver = rig.driver().await;

    let mut other_version = rig.request("hello", "press-1");
    other_version.definition = rig.request("unasked", "press-1").definition;
    assert_eq!(
        driver.start_run(other_version).await,
        Err(DriverError::UnknownWorkflow)
    );
    let not_ready = driver.start_run(rig.request("unasked", "press-1")).await;
    assert!(
        matches!(
            not_ready,
            Err(DriverError::Workflow(WorkflowError::NotReady(_)))
        ),
        "{not_ready:?}"
    );
    assert_eq!(rig.disk.runs(), []);
    assert_eq!(rig.world.calls(), []);
}
