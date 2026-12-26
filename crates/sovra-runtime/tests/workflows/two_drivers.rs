//! Two drivers on one store. The one that started later owns every run; the
//! earlier one finds out at its next write, stops at once and starts nothing.

use sovra_core::workflows::{
    ActedFrom, Answer, Asked, Choice, Outcome, RunEvent, Who, WorkflowError,
};
use sovra_runtime::workflows::{DriverError, SetAsideWhy};

use super::support::{
    Cue, Rig, all_waiting, count, ended, kinds, question, read_ask_send, say, until,
};

#[tokio::test]
async fn only_the_newer_driver_can_answer_and_the_step_runs_once() {
    let rig = Rig::with(read_ask_send("pay"));
    let older = rig.driver().await;
    let run = rig.press(&older, "pay", "press-1").await;
    let asked = question(&older, &run).await;
    all_waiting(&older).await;

    // A second Sovra starts on the same store and takes the run over.
    let newer = rig.driver().await;
    all_waiting(&newer).await;
    assert!(newer.report().await.unwrap().owner > older.report().await.unwrap().owner);
    let before = rig.disk.journal(&run);
    assert_eq!(count(&rig.disk.events(&run), "resumed"), 1);

    // The older one is told the answer first. It cannot write it, and it
    // does not run the step.
    let turned_away = say(&older, &run, &asked, Answer::Yes).await;
    assert!(
        matches!(
            turned_away,
            Err(DriverError::SetAside {
                why: SetAsideWhy::TakenOver,
                ..
            })
        ),
        "{turned_away:?}"
    );
    all_waiting(&older).await;
    assert_eq!(rig.disk.journal(&run), before);
    assert_eq!(rig.world.calls_of("test.send"), []);
    let report = older.report().await.unwrap();
    assert_eq!(report.set_aside.len(), 1);
    assert_eq!(report.set_aside[0].why, SetAsideWhy::TakenOver);
    assert_eq!(
        report.set_aside[0].reason,
        "Another copy of Sovra has taken over this run."
    );

    // The newer one takes the same answer, and the step runs once.
    say(&newer, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&newer, &run).await, Outcome::Done);
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
    assert_eq!(rig.world.done("test.send"), 1);
    // Every entry after the take-over was written by the newer driver.
    let newer_owner = newer.report().await.unwrap().owner;
    let journal = rig.disk.journal(&run);
    let taken = journal
        .iter()
        .position(|entry| entry.event == RunEvent::Resumed)
        .unwrap();
    assert!(
        journal[taken..]
            .iter()
            .all(|entry| entry.owner == newer_owner)
    );
    assert!(
        journal[..taken]
            .iter()
            .all(|entry| entry.owner < newer_owner)
    );
}

#[tokio::test]
async fn both_drivers_given_the_answer_at_once_run_the_step_once() {
    for _ in 0..20 {
        let rig = Rig::with(read_ask_send("pay"));
        let older = rig.driver().await;
        let run = rig.press(&older, "pay", "press-1").await;
        let asked = question(&older, &run).await;
        all_waiting(&older).await;
        let newer = rig.driver().await;

        let (from_older, from_newer) = tokio::join!(
            say(&older, &run, &asked, Answer::Yes),
            say(&newer, &run, &asked, Answer::Yes),
        );
        assert!(from_older.is_err(), "{from_older:?}");
        assert_eq!(from_newer, Ok(()));
        assert_eq!(ended(&newer, &run).await, Outcome::Done);
        all_waiting(&older).await;
        assert_eq!(rig.world.calls_of("test.send").len(), 1);
        assert_eq!(count(&rig.disk.events(&run), "answered"), 1);
        let state = rig.disk.stored(&run).state().unwrap();
        assert_eq!(state.rejected(), []);
    }
}

#[tokio::test]
async fn a_driver_that_lost_the_run_in_the_middle_of_a_step_stops_and_writes_nothing() {
    let rig = Rig::with(read_ask_send("pay"));
    // The send is in flight on the older driver when the newer one starts.
    rig.world.cue("test.send", [Cue::Hold]);
    let older = rig.driver().await;
    let run = rig.press(&older, "pay", "press-1").await;
    let asked = question(&older, &run).await;
    say(&older, &run, &asked, Answer::Yes).await.unwrap();
    until("the send to be called", async || {
        (rig.world.calls_of("test.send").len() == 1).then_some(())
    })
    .await;

    // The newer driver takes over. The send cannot be put back, so it does
    // not call it again: it asks.
    let newer = rig.driver().await;
    let trouble = until("the newer driver to ask what happened", async || {
        let open = newer.open_questions().await.unwrap();
        open.into_iter()
            .map(|open| open.wait)
            .find(|wait| matches!(wait.asked, Asked::CannotTell { .. }))
    })
    .await;
    all_waiting(&newer).await;
    let before = rig.disk.journal(&run);

    // The older driver's call comes back. Its result is refused by the
    // store, and it stops driving the run.
    rig.world.let_go();
    until("the older driver to let go of the run", async || {
        let report = older.report().await.unwrap();
        (report.run_tasks == 0 && report.set_aside.len() == 1).then_some(())
    })
    .await;
    assert_eq!(
        older.report().await.unwrap().set_aside[0].why,
        SetAsideWhy::TakenOver
    );
    assert_eq!(rig.disk.journal(&run), before);
    assert_eq!(
        older.stop_run(&run, Who::Me, ActedFrom::ThisComputer).await,
        Err(DriverError::SetAside {
            why: SetAsideWhy::TakenOver,
            reason: "Another copy of Sovra has taken over this run.".to_owned(),
        })
    );

    // It did happen, once. The person says so, and the run ends.
    assert_eq!(rig.world.done("test.send"), 1);
    let carry_on = Answer::Decision {
        choice: Choice::CarryOn,
    };
    say(&newer, &run, &trouble, carry_on).await.unwrap();
    assert_eq!(ended(&newer, &run).await, Outcome::Done);
    assert_eq!(rig.world.calls_of("test.send").len(), 1);
    assert_eq!(
        kinds(&rig.disk.events(&run))[7..],
        [
            "planned", "resumed", "unknown", "asked", "answered", "ended"
        ]
    );
}

#[tokio::test]
async fn a_start_through_the_older_driver_still_claims_its_event_once() {
    let rig = Rig::with(read_ask_send("pay"));
    let older = rig.driver().await;
    let newer = rig.driver().await;
    let run = rig.press(&newer, "pay", "press-1").await;
    question(&newer, &run).await;

    // The same press arrives at the older driver too: one event, one run.
    assert_eq!(rig.press(&older, "pay", "press-1").await, run);
    assert_eq!(rig.disk.runs(), std::slice::from_ref(&run));
    // And it cannot stop a run it does not own.
    let stop = older.stop_run(&run, Who::Me, ActedFrom::ThisComputer).await;
    assert!(
        matches!(
            stop,
            Err(DriverError::SetAside { .. } | DriverError::Workflow(WorkflowError::StaleOwner))
        ),
        "{stop:?}"
    );
    assert_eq!(count(&rig.disk.events(&run), "stopped"), 0);
}
