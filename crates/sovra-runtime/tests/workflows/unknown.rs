//! When nobody can say how a call ended: the runner is asked first, a person
//! second, and a step that is not safe to repeat is never called again by
//! itself.

use sovra_core::workflows::{Answer, Asked, Choice, Outcome, StepState, Value};

use super::support::{
    CrashPoint, Cue, Life, Rig, all_waiting, count, ended, kinds, question, read, read_ask_send,
    say, tell, until, workflow,
};

/// Brings a run of "reads, tells, asks, sends" to the point where the send
/// has been called.
async fn sent(
    rig: &Rig,
    driver: &sovra_runtime::workflows::WorkflowDriver,
) -> sovra_core::workflows::RunId {
    let run = rig.press(driver, "pay", "press-1").await;
    let asked = question(driver, &run).await;
    say(driver, &run, &asked, Answer::Yes)
        .await
        .expect("the yes is taken");
    until("the send to be called", async || {
        (rig.world.calls_of("test.send").len() == 1).then_some(())
    })
    .await;
    run
}

#[tokio::test]
async fn a_lost_answer_to_a_step_that_cannot_be_put_back_becomes_a_question() {
    let rig = Rig::with(read_ask_send("pay"));
    rig.world.cue("test.send", [Cue::LoseAnswer]);
    let driver = rig.driver().await;
    let run = sent(&rig, &driver).await;

    let trouble = until("Sovra to ask what happened", async || {
        let open = driver
            .open_questions()
            .await
            .expect("the questions are read");
        open.into_iter()
            .map(|open| open.wait)
            .find(|wait| matches!(wait.asked, Asked::CannotTell { .. }))
    })
    .await;
    all_waiting(&driver).await;
    // The runner was asked once whether that call had happened, with the
    // key of the call, before the person was.
    let asked = rig.world.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0], rig.world.calls_of("test.send")[0]);
    assert_eq!(
        kinds(&rig.disk.events(&run))[7..],
        ["planned", "unknown", "asked"]
    );
    // It was done, once, and it is not called again by itself.
    assert_eq!(rig.world.done("test.send"), 1);
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
    // Why nobody knows is where the person decides.
    assert_eq!(
        trouble.asked.words(),
        "Sovra cannot tell whether this happened. The answer was lost on the way back. Trying \
         again may do it twice."
    );
    // The button to try again says what that risks.
    assert_eq!(
        trouble.asked.label_of(Choice::TryAgain),
        "Try again. If it did happen, it may happen twice"
    );

    let carry_on = Answer::Decision {
        choice: Choice::CarryOn,
    };
    say(&driver, &run, &trouble, carry_on).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
}

/// Sovra was ended in the middle of the call, so nothing is written about how
/// it went. What the runner finds when it is asked is what the person reads.
#[tokio::test]
async fn why_a_runner_cannot_tell_is_on_the_question_about_a_call_that_was_cut_off() {
    let rig = Rig::with(read_ask_send("pay"));
    let life = Life::until(CrashPoint::BeforeCall(3));
    let run = {
        let driver = rig.driver_for(&life).await;
        let run = rig.press(&driver, "pay", "press-1").await;
        let asked = question(&driver, &run).await;
        say(&driver, &run, &asked, Answer::Yes).await.unwrap();
        life.died().await;
        run
    };
    let driver = rig.driver().await;
    let trouble = until("Sovra to ask what happened", async || {
        let open = driver
            .open_questions()
            .await
            .expect("the questions are read");
        open.into_iter()
            .map(|open| open.wait)
            .find(|wait| matches!(wait.asked, Asked::CannotTell { .. }))
    })
    .await;
    assert_eq!(
        trouble.asked.words(),
        "Sovra cannot tell whether this happened. This place cannot be asked. Trying again may \
         do it twice."
    );
    // The step says the same.
    let snapshot = driver.run(&run).await.unwrap();
    let step = snapshot
        .view
        .unwrap()
        .steps
        .into_iter()
        .find(|step| step.state == StepState::CannotTell)
        .unwrap();
    assert_eq!(step.why.as_deref(), Some("This place cannot be asked."));

    // Started once more, there is nothing new to write.
    all_waiting(&driver).await;
    drop(driver);
    let written = kinds(&rig.disk.events(&run)).len();
    let driver = rig.driver().await;
    all_waiting(&driver).await;
    let now = kinds(&rig.disk.events(&run));
    assert!(
        now[written..].iter().all(|kind| *kind == "resumed"),
        "{now:?}"
    );
    let carry_on = Answer::Decision {
        choice: Choice::CarryOn,
    };
    say(&driver, &run, &trouble, carry_on).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
}

/// The question about a step that did not work.
async fn did_not_work(
    driver: &sovra_runtime::workflows::WorkflowDriver,
) -> sovra_core::workflows::WaitOpened {
    until("Sovra to say that the step did not work", async || {
        let open = driver
            .open_questions()
            .await
            .expect("the questions are read");
        open.into_iter()
            .map(|open| open.wait)
            .find(|wait| matches!(wait.asked, Asked::Failed { .. }))
    })
    .await
}

/// Part of a file under a working name, say. The next try has a key of its
/// own and would never meet it.
#[tokio::test]
async fn what_a_try_left_is_cleared_away_before_the_next_try_and_when_the_run_ends() {
    for (choice, end) in [
        (Choice::TryAgain, None),
        (
            Choice::LeaveIt,
            Some("The test said this could not be done."),
        ),
    ] {
        let rig = Rig::with(read_ask_send("pay"));
        rig.world.cue("test.send", [Cue::Refuse]);
        let driver = rig.driver().await;
        let run = sent(&rig, &driver).await;
        let trouble = did_not_work(&driver).await;
        let first = rig.world.calls_of("test.send")[0].key;
        let calls = rig.world.calls().len();

        let decision = Answer::Decision { choice };
        say(&driver, &run, &trouble, decision).await.unwrap();
        match (ended(&driver, &run).await, end) {
            (Outcome::Done, None) => {}
            (Outcome::Failed { reason, .. }, Some(words)) => assert_eq!(reason, words),
            (other, _) => panic!("{choice:?}: {other:?}"),
        }
        // Before anything more was called.
        assert!(
            rig.world.cleared().contains(&(first, calls)),
            "{choice:?}: {:?}",
            rig.world.cleared()
        );
        // The try that worked left nothing to clear.
        for call in rig.world.calls_of("test.send").iter().skip(1) {
            assert_ne!(call.key, first);
            assert!(rig.world.cleared().iter().all(|(key, _)| *key != call.key));
        }
    }
}

#[tokio::test]
async fn what_a_try_left_is_cleared_away_when_sovra_starts_again() {
    let rig = Rig::with(read_ask_send("pay"));
    rig.world.cue("test.send", [Cue::Refuse]);
    let driver = rig.driver().await;
    let run = sent(&rig, &driver).await;
    did_not_work(&driver).await;
    all_waiting(&driver).await;
    drop(driver);
    let key = rig.world.calls_of("test.send")[0].key;
    let before = rig.world.cleared().len();

    let driver = rig.driver().await;
    until("the new driver to clear up", async || {
        rig.world.cleared()[before..]
            .iter()
            .any(|(cleared, _)| *cleared == key)
            .then_some(())
    })
    .await;
    // Nothing was called, and the question is still there to answer.
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
    let trouble = did_not_work(&driver).await;
    let leave = Answer::Decision {
        choice: Choice::LeaveIt,
    };
    say(&driver, &run, &trouble, leave).await.unwrap();
    ended(&driver, &run).await;
}

/// A folder on a computer that does not answer holds up no run.
#[tokio::test]
async fn clearing_up_that_never_ends_holds_up_no_run() {
    let rig = Rig::with(read_ask_send("pay"));
    rig.world.cue("test.send", [Cue::Refuse]);
    rig.world.hang_when_clearing();
    let driver = rig.driver().await;
    let run = sent(&rig, &driver).await;
    let trouble = did_not_work(&driver).await;
    let again = Answer::Decision {
        choice: Choice::TryAgain,
    };
    say(&driver, &run, &trouble, again).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_ne!(rig.world.cleared(), []);
    assert_eq!(rig.world.calls_of("test.send").len(), 2);
}

#[tokio::test]
async fn a_runner_that_keeps_its_keys_settles_a_lost_answer_and_nobody_is_asked() {
    let rig = Rig::with(read_ask_send("pay"));
    rig.world.keeps_keys();
    rig.world.cue("test.send", [Cue::LoseAnswer]);
    let driver = rig.driver().await;
    let run = sent(&rig, &driver).await;

    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    // "Cannot tell" is written first, then what the runner said, and no
    // question was ever opened about it.
    assert_eq!(
        kinds(&rig.disk.events(&run))[7..],
        ["planned", "unknown", "finished-step", "ended"]
    );
    assert_eq!(rig.world.asked().len(), 1);
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
    assert_eq!(rig.world.done("test.send"), 1);
}

#[tokio::test]
async fn a_step_that_certainly_did_not_happen_is_tried_again_as_a_new_action() {
    let rig = Rig::with(workflow("hello", vec![tell("tell")]));
    rig.world.cue("test.tell", [Cue::Refuse]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "hello", "press-1").await;

    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started",
            "planned",
            "failed-step",
            "planned",
            "finished-step",
            "ended"
        ]
    );
    // Nothing was done the first time, so the second try is a new action
    // under a new key.
    let calls = rig.world.calls_of("test.tell");
    assert_eq!(calls.len(), 2);
    assert_ne!(calls[0].key, calls[1].key);
    assert_eq!(rig.world.done("test.tell"), 1);
    // Nobody needed to be asked whether it had happened.
    assert_eq!(rig.world.asked(), []);
}

/// What a runner gives back comes from outside. A result that is not what
/// the action declares, or too large to keep, is never written as a result:
/// the action was called, so it is "cannot tell".
#[tokio::test]
async fn a_result_sovra_cannot_keep_is_never_written_as_a_result() {
    let too_large = Value::record([("total", Value::text("9".repeat(400_000)))]);
    let wrong_shape = Value::record([("total", Value::text("a lot"))]);
    for bad in [too_large, wrong_shape] {
        let rig = Rig::with(workflow("reads", vec![read(), tell("tell")]));
        rig.world.gives("test.read", bad);
        let driver = rig.driver().await;
        let run = rig.press(&driver, "reads", "press-1").await;

        // A read is safe to try again, so it is, as often as the workflow
        // allows. Then a person is asked.
        let trouble = question(&driver, &run).await;
        assert!(matches!(trouble.asked, Asked::Failed { .. }));
        all_waiting(&driver).await;
        let events = rig.disk.events(&run);
        assert_eq!(count(&events, "planned"), 3);
        assert_eq!(count(&events, "unknown"), 3);
        assert_eq!(count(&events, "finished-step"), 0);
        assert_eq!(rig.world.calls_of("test.tell"), []);

        let leave = Answer::Decision {
            choice: Choice::LeaveIt,
        };
        say(&driver, &run, &trouble, leave).await.unwrap();
        assert!(matches!(ended(&driver, &run).await, Outcome::Failed { .. }));
        assert_eq!(rig.world.calls_of("test.tell"), []);
    }
}
