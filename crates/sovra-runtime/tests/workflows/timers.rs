//! Times a run waits for: a Wait step, a question's limit, a step's deadline
//! and the run's own time. The clock is moved by hand; each fires once, and a
//! restart in the middle changes nothing.

use sovra_core::workflows::{
    Answer, Asked, Choice, Definition, LimitHit, Outcome, StepId, StopReason,
};

use super::support::{
    Cue, MINUTE, Rig, act, all_waiting, ask, count, ended, kinds, pause, question, read, say, tell,
    text, until, workflow,
};

/// Waits ten minutes, then tells.
fn waits() -> Definition {
    workflow("later", vec![pause("pause", 600_000), tell("tell")])
}

#[tokio::test]
async fn a_wait_fires_once_when_its_time_comes() {
    let rig = Rig::with(waits());
    let driver = rig.driver().await;
    let run = rig.press(&driver, "later", "press-1").await;
    all_waiting(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "timer"]);

    // Not yet.
    rig.advance(10 * MINUTE - 1);
    driver.look_at_timers().await.unwrap();
    all_waiting(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "timer"]);

    rig.advance(1);
    driver.look_at_timers().await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    // Looked at again and again, it has still fired once.
    for _ in 0..3 {
        driver.look_at_timers().await.unwrap();
    }
    all_waiting(&driver).await;
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started",
            "timer",
            "fired",
            "planned",
            "finished-step",
            "ended"
        ]
    );
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
}

#[tokio::test]
async fn the_timer_notices_the_time_by_itself() {
    let rig = Rig::with(waits());
    let driver = rig.driver().await;
    let run = rig.press(&driver, "later", "press-1").await;
    all_waiting(&driver).await;

    // Nobody rings the timer: it looks again before long.
    rig.advance(10 * MINUTE);
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(count(&rig.disk.events(&run), "fired"), 1);
}

#[tokio::test]
async fn a_wait_that_sovra_restarted_during_fires_once_afterwards() {
    let rig = Rig::with(waits());
    let run = {
        let driver = rig.driver().await;
        let run = rig.press(&driver, "later", "press-1").await;
        all_waiting(&driver).await;
        run
    };
    // The time comes while no Sovra is running.
    rig.advance(11 * MINUTE);

    let driver = rig.driver().await;
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    let events = rig.disk.events(&run);
    assert_eq!(count(&events, "timer"), 1);
    assert_eq!(count(&events, "fired"), 1);
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
}

#[tokio::test]
async fn a_question_that_sovra_restarted_during_runs_out_once_afterwards() {
    let rig = Rig::with(workflow("asks", vec![ask("ask"), tell("tell")]));
    let run = {
        let driver = rig.driver().await;
        let run = rig.press(&driver, "asks", "press-1").await;
        question(&driver, &run).await;
        run
    };

    let driver = rig.driver().await;
    all_waiting(&driver).await;
    // Still open after the restart, and still a minute to go.
    assert_eq!(driver.open_questions().await.unwrap().len(), 1);
    rig.advance(9 * MINUTE);
    driver.look_at_timers().await.unwrap();
    all_waiting(&driver).await;
    assert_eq!(count(&rig.disk.events(&run), "expired"), 0);

    rig.advance(MINUTE);
    driver.look_at_timers().await.unwrap();
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::NobodyAnswered {
            step: StepId::from("ask")
        }
    );
    assert_eq!(count(&rig.disk.events(&run), "expired"), 1);
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_step_that_never_answers_is_given_up_on_at_its_deadline() {
    let rig = Rig::with(workflow("reads", vec![read()]));
    rig.world.cue("test.read", [Cue::Hang]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "reads", "press-1").await;
    until("the read to be called", async || {
        (rig.world.calls_of("test.read").len() == 1).then_some(())
    })
    .await;

    // A step is given one minute. Just short of it, the driver still waits.
    rig.advance(MINUTE - 1);
    driver.look_at_timers().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "planned"]);
    assert_eq!(driver.report().await.unwrap().run_tasks, 1);

    // At the deadline it stops waiting and writes that no answer came. A
    // read is safe to do again, so it is, under the same key.
    rig.advance(1);
    driver.look_at_timers().await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started",
            "planned",
            "unknown",
            "planned",
            "finished-step",
            "ended"
        ]
    );
    let calls = rig.world.calls_of("test.read");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].key, calls[1].key);
}

#[tokio::test]
async fn a_step_that_cannot_be_put_back_and_never_answers_is_asked_about_not_called_again() {
    let rig = Rig::with(workflow(
        "pays",
        vec![
            ask("ask"),
            act("send", "test.send", [("text", text("Paid"))]),
        ],
    ));
    rig.world.cue("test.send", [Cue::Hang]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "pays", "press-1").await;
    let asked = question(&driver, &run).await;
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    until("the send to be called", async || {
        (rig.world.calls_of("test.send").len() == 1).then_some(())
    })
    .await;

    rig.advance(MINUTE);
    driver.look_at_timers().await.unwrap();
    let trouble = until("Sovra to ask what happened", async || {
        let open = driver.open_questions().await.unwrap();
        open.into_iter()
            .map(|open| open.wait)
            .find(|wait| matches!(wait.asked, Asked::CannotTell { .. }))
    })
    .await;
    assert_eq!(
        trouble.asked.words(),
        "Sovra cannot tell whether this happened. No answer came back in the time this step was \
         given. Trying again may do it twice."
    );
    // The question shows what would be sent, as the yes before it did.
    assert_eq!(trouble.covers, asked.covers);
    assert!(trouble.covers.is_some());
    // The runner was asked whether it had happened, with the same key, and
    // never called a second time. The question waits however long it takes.
    assert_eq!(rig.world.asked().len(), 1);
    assert_eq!(
        rig.world.asked()[0].key,
        rig.world.calls_of("test.send")[0].key
    );
    all_waiting(&driver).await;
    rig.advance(100 * 24 * 60 * MINUTE);
    driver.look_at_timers().await.unwrap();
    all_waiting(&driver).await;
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
    assert_eq!(count(&rig.disk.events(&run), "unknown"), 1);

    let leave = Answer::Decision {
        choice: Choice::LeaveIt,
    };
    say(&driver, &run, &trouble, leave).await.unwrap();
    assert!(matches!(ended(&driver, &run).await, Outcome::Failed { .. }));
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
}

#[tokio::test]
async fn a_run_stops_when_its_own_time_is_over() {
    let mut definition = workflow("slow", vec![read()]);
    definition.limits.step_time_ms = 60_000;
    definition.limits.run_time_ms = 90_000;
    let rig = Rig::with(definition);
    rig.world.cue("test.read", [Cue::Hang, Cue::Hang]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "slow", "press-1").await;

    // The first try is given up on after a minute. The second is given what
    // is left of the run's time, and when that is over the run stops.
    for (calls, wait) in [(1, MINUTE), (2, MINUTE / 2)] {
        until("the read to be called", async || {
            (rig.world.calls_of("test.read").len() == calls).then_some(())
        })
        .await;
        rig.advance(wait);
        driver.look_at_timers().await.unwrap();
    }
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::Stopped {
            why: StopReason::Limit {
                limit: LimitHit::RunTime
            }
        }
    );
    let events = rig.disk.events(&run);
    assert_eq!(count(&events, "limit"), 1);
    assert_eq!(count(&events, "unknown"), 2);
    assert_eq!(rig.world.calls_of("test.read").len(), 2);
    // Nothing is left to wake for.
    for _ in 0..3 {
        driver.look_at_timers().await.unwrap();
    }
    all_waiting(&driver).await;
    assert_eq!(rig.disk.events(&run), events);
}

#[tokio::test]
async fn a_run_waiting_on_a_question_stops_when_its_own_time_is_over_after_a_restart() {
    // Two questions of ten minutes each, in a run that has fifteen.
    let mut definition = workflow("brief", vec![ask("first"), ask("second"), tell("tell")]);
    definition.limits.run_time_ms = 15 * 60_000;
    let rig = Rig::with(definition);
    let run = {
        let driver = rig.driver().await;
        let run = rig.press(&driver, "brief", "press-1").await;
        let asked = question(&driver, &run).await;
        rig.advance(9 * MINUTE);
        say(&driver, &run, &asked, Answer::Yes).await.unwrap();
        until("the second question", async || {
            let open = driver.open_questions().await.unwrap();
            open.iter()
                .any(|open| open.wait.wait.step.as_str() == "second")
                .then_some(())
        })
        .await;
        run
    };
    // The second question still has four minutes; the run has none.
    rig.advance(6 * MINUTE);

    let driver = rig.driver().await;
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::Stopped {
            why: StopReason::Limit {
                limit: LimitHit::RunTime
            }
        }
    );
    assert_eq!(count(&rig.disk.events(&run), "limit"), 1);
    assert_eq!(rig.world.calls(), []);
}
