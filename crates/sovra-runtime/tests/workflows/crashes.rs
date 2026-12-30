//! Sovra is killed at every point of a run, and a new driver carries on.
//!
//! The workflow reads, tells, asks and then does something that cannot be put
//! back. The first driver is stopped dead after every single entry it writes,
//! and just before and just after every call it makes. A second driver on the
//! same store must then bring the run to its end, with the step that cannot be
//! put back done exactly once.

use sovra_core::workflows::{Answer, Asked, Choice, Outcome, RunId};
use sovra_runtime::workflows::WorkflowDriver;

use super::support::{CrashPoint, Life, Rig, count, ended, read_ask_send, say, until};

/// Entries a run of the workflow writes when nothing goes wrong, and calls it
/// makes. The loops below stop the driver at each of them.
const ENTRIES: u64 = 10;
const CALLS: u64 = 3;

/// What a person saw on the way to the end of the run.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    /// "Sovra cannot tell whether this happened."
    cannot_tell: bool,
    /// "This step did not work."
    did_not_work: bool,
}

/// Does what a person would do to get the run to its end, on whichever
/// driver is alive: press **Run** (the same press every time), say yes when
/// asked, and decide about a step Sovra cannot vouch for by looking at what
/// really happened.
async fn see_it_through(rig: &Rig, driver: &WorkflowDriver) -> (RunId, Seen) {
    let run = rig.press(driver, "pay", "press-1").await;
    let mut seen = Seen::default();
    until("the run to end", async || {
        let snapshot = driver.run(&run).await.expect("the run can be read");
        if snapshot.state.outcome().is_some() {
            return Some(());
        }
        let open = driver
            .open_questions()
            .await
            .expect("questions can be read");
        let wait = open.into_iter().find(|open| open.run == run)?.wait;
        let answer = match &wait.asked {
            Asked::Question { .. } => Answer::Yes,
            Asked::CannotTell { action, .. } => {
                assert_eq!(action.as_str(), "test.send");
                assert!(
                    wait.asked
                        .words()
                        .starts_with("Sovra cannot tell whether this happened.")
                );
                seen.cannot_tell = true;
                // Sovra asked instead of calling again.
                assert!(rig.world.calls_of("test.send").len() <= 1);
                let choice = if rig.world.done("test.send") == 1 {
                    Choice::CarryOn
                } else {
                    Choice::TryAgain
                };
                Answer::Decision { choice }
            }
            Asked::Failed { action, .. } => {
                assert_eq!(action.as_str(), "test.send");
                seen.did_not_work = true;
                assert_eq!(rig.world.done("test.send"), 0);
                Answer::Decision {
                    choice: Choice::TryAgain,
                }
            }
        };
        say(driver, &run, &wait, answer)
            .await
            .expect("the answer is taken");
        None
    })
    .await;
    (run, seen)
}

/// Stops the first driver dead at `point`, starts a second on the same store,
/// and sees the run through on it.
async fn killed_at(rig: &Rig, point: CrashPoint) -> (RunId, Seen) {
    let life = Life::until(point);
    {
        let driver = rig.driver_for(&life).await;
        tokio::select! {
            () = life.died() => {}
            _ = see_it_through(rig, &driver) => {
                panic!("the run ended before the driver was stopped at {point:?}")
            }
        }
        // Dropped here, with no warning and nothing written.
    }
    let driver = rig.driver().await;
    let (run, seen) = see_it_through(rig, &driver).await;
    assert_eq!(ended(&driver, &run).await, Outcome::Done, "{point:?}");
    (run, seen)
}

/// What must hold wherever the driver was stopped.
fn check(rig: &Rig, run: &RunId, point: CrashPoint) {
    // The step that cannot be put back was done once, and called once.
    assert_eq!(rig.world.done("test.send"), 1, "{point:?}");
    assert_eq!(rig.world.calls_of("test.send").len(), 1, "{point:?}");
    // A step that is safe to repeat may have been called again, always under
    // the key it was first called with, so it was done once too.
    for action in ["test.read", "test.tell"] {
        let calls = rig.world.calls_of(action);
        assert!((1..=2).contains(&calls.len()), "{point:?} {action}");
        assert!(
            calls.iter().all(|call| call.key == calls[0].key),
            "{point:?} {action}"
        );
        assert_eq!(rig.world.done(action), 1, "{point:?} {action}");
    }
    // One event, one run, and a journal that still reads back whole.
    assert_eq!(rig.disk.runs(), std::slice::from_ref(run), "{point:?}");
    let state = rig.disk.stored(run).state().expect("the journal is whole");
    assert_eq!(state.rejected(), [], "{point:?}");
    let events = rig.disk.events(run);
    assert_eq!(count(&events, "ended"), 1, "{point:?}");
    assert!(count(&events, "answered") >= 1, "{point:?}");
}

#[tokio::test]
async fn nothing_goes_wrong_and_the_run_writes_what_the_loops_below_count() {
    let rig = Rig::with(read_ask_send("pay"));
    let life = Life::long();
    let driver = rig.driver_for(&life).await;
    let (run, seen) = see_it_through(&rig, &driver).await;

    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(seen, Seen::default());
    assert_eq!(life.writes(), ENTRIES);
    assert_eq!(life.calls(), CALLS);
    assert_eq!(count(&rig.disk.events(&run), "resumed"), 0);
    check(&rig, &run, CrashPoint::Never);
}

#[tokio::test]
async fn killed_after_every_entry_the_run_still_ends_with_one_send() {
    for entry in 1..=ENTRIES {
        let point = CrashPoint::AfterWrite(entry);
        let rig = Rig::with(read_ask_send("pay"));
        let (run, seen) = killed_at(&rig, point).await;
        check(&rig, &run, point);
        // Entry 8 is the send, written down before it is called. Killed
        // there, nobody can say whether it was called.
        assert_eq!(seen.cannot_tell, entry == 8, "{point:?}");
        assert!(!seen.did_not_work, "{point:?}");
        // The new driver took the run over once, unless it had already ended.
        let taken_over = count(&rig.disk.events(&run), "resumed");
        assert_eq!(taken_over, usize::from(entry < ENTRIES), "{point:?}");
    }
}

#[tokio::test]
async fn killed_just_before_every_call_the_run_still_ends_with_one_send() {
    for call in 1..=CALLS {
        let point = CrashPoint::BeforeCall(call);
        let rig = Rig::with(read_ask_send("pay"));
        let (run, seen) = killed_at(&rig, point).await;
        check(&rig, &run, point);
        // Call 3 is the send.
        assert_eq!(seen.cannot_tell, call == 3, "{point:?}");
    }
}

#[tokio::test]
async fn killed_just_after_every_call_the_run_still_ends_with_one_send() {
    for call in 1..=CALLS {
        let point = CrashPoint::AfterCall(call);
        let rig = Rig::with(read_ask_send("pay"));
        let (run, seen) = killed_at(&rig, point).await;
        check(&rig, &run, point);
        assert_eq!(seen.cannot_tell, call == 3, "{point:?}");
        // The send was done before the driver died: it was never called
        // again, and the person said it did happen.
        if call == 3 {
            let events = rig.disk.events(&run);
            assert_eq!(count(&events, "planned"), 3, "{point:?}");
        }
    }
}

/// Where the place a call went to keeps a record of the keys it has seen, the
/// new driver asks it before it asks a person, and nobody is asked "cannot
/// tell" at all.
#[tokio::test]
async fn a_runner_that_can_be_asked_settles_a_lost_send_without_a_person() {
    let points = (1..=ENTRIES)
        .map(CrashPoint::AfterWrite)
        .chain((1..=CALLS).map(CrashPoint::BeforeCall))
        .chain((1..=CALLS).map(CrashPoint::AfterCall));
    for point in points {
        let rig = Rig::with(read_ask_send("pay"));
        rig.world.keeps_keys();
        let (run, seen) = killed_at(&rig, point).await;
        assert!(!seen.cannot_tell, "{point:?}");
        assert_eq!(rig.world.done("test.send"), 1, "{point:?}");
        assert_eq!(rig.world.calls_of("test.send").len(), 1, "{point:?}");
        let lost_before_it_was_called =
            matches!(point, CrashPoint::AfterWrite(8) | CrashPoint::BeforeCall(3));
        // "It never arrived" is a step that did not work: the person is told
        // so, and trying again is then a new action.
        assert_eq!(seen.did_not_work, lost_before_it_was_called, "{point:?}");
        let state = rig.disk.stored(&run).state().expect("the journal is whole");
        assert_eq!(state.rejected(), [], "{point:?}");
    }
}
