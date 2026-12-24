//! What a run is started with and what a step is given are bounded by the
//! core. Too much is refused in words a person can act on, before anything is
//! written for it or called because of it.

use sovra_core::workflows::{Input, Outcome, Reference, Value, WorkflowError};
use sovra_runtime::workflows::DriverError;

use super::support::{Rig, act, ended, kinds, tell, workflow};

/// More text than a run's history keeps for one step: 200,000 letters fit as
/// what a step gives back, and twice that does not fit as what one is given.
const A_LOT: usize = 200_000;

#[tokio::test]
async fn a_step_given_too_much_ends_the_run_before_its_action_is_called() {
    let words = || Input::From(Reference::new("words", ["words"]));
    let rig = Rig::with(workflow(
        "long",
        vec![
            act("words", "test.words", []),
            act(
                "pair",
                "test.pair",
                [("first", words()), ("second", words())],
            ),
            tell("after"),
        ],
    ));
    rig.world.gives(
        "test.words",
        Value::record([("words", Value::text("w".repeat(A_LOT)))]),
    );
    let driver = rig.driver().await;
    let run = rig.press(&driver, "long", "press-1").await;

    let Outcome::Failed { step, reason } = ended(&driver, &run).await else {
        panic!("the run was to end because a step could not be done");
    };
    assert_eq!(step.as_str(), "pair");
    assert!(
        reason.contains("is given more than Sovra can keep in a run's history"),
        "{reason}"
    );
    // The step was never written down as planned, and never called. Nothing
    // after it ran either.
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "planned", "finished-step", "ended"]
    );
    assert_eq!(rig.world.calls_of("test.pair"), []);
    assert_eq!(rig.world.calls_of("test.tell"), []);
    assert_eq!(rig.world.calls().len(), 1);
    // The journal took in everything that was written.
    let state = rig.disk.stored(&run).state().unwrap();
    assert_eq!(state.rejected(), []);
}

#[tokio::test]
async fn a_start_with_too_much_run_input_is_refused_and_writes_nothing() {
    let rig = Rig::with(workflow("hello", vec![tell("tell")]));
    let driver = rig.driver().await;

    let mut too_much = rig.request("hello", "press-1");
    too_much
        .input
        .insert("pasted".to_owned(), Value::text("p".repeat(2 * A_LOT)));
    assert_eq!(
        driver.start_run(too_much).await,
        Err(DriverError::Workflow(WorkflowError::RunInputTooLarge))
    );
    // No run, no entry, nothing called, and nothing on the not-run list: the
    // caller was told why.
    assert_eq!(rig.disk.runs(), []);
    assert_eq!(rig.world.calls(), []);
    let report = driver.report().await.unwrap();
    assert_eq!(report.not_run, []);
    assert_eq!(report.runs_known, 0);

    // The event was not used up: the same press, with less, starts its run.
    let mut less = rig.request("hello", "press-1");
    less.input
        .insert("pasted".to_owned(), Value::text("a few words"));
    let started = driver.start_run(less).await.unwrap();
    let sovra_runtime::workflows::StartOutcome::Started { run } = started else {
        panic!("the smaller start was to go ahead: {started:?}");
    };
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(rig.disk.runs(), [run]);
}
