//! A run whose workflow Sovra no longer has: an ending of its own, which
//! blames no step, and the form an earlier Sovra wrote for the same thing.

use serde_json::json;

use super::acted_from::read_as_written;
use super::*;
use crate::time_zone::LocalZone;
use crate::workflows::store::{RunEnding, RunIndex, RunSummary};
use crate::workflows::testing::Trial;
use crate::workflows::trial_report::trial_result;
use crate::workflows::view::run_view;

const TRIAL_WORDS: &str = "Ended before it was finished. Sovra was closed during this test run, \
                           and the copy of the workflow it was made from was not kept. Start it \
                           again. Nothing was changed.";
const PROBLEM: &str = "Sovra was closed before the test run got to the end of the workflow, and \
                       the copy it was made from was not kept.";

/// A trial whose copy was gone, as it was written before there was an ending
/// for it: a step that could not be done, with no step named.
const TRIAL_ENDED_BEFORE: [(&str, &str); 3] = [
    (
        r#"{"run":"try-1","seq":0,"owner":1,"at":1000,"event":{"started":{"run":"try-1","workflow":"one-step","definition":"a3e3442ce601ca46aff83baf2f500de12dd8631fa7b439ec92a2af9a753f526e","trigger":"try:press-1","input":{},"started_by":{"by_hand":{"by":"me"}},"run_time_ms":3600000,"actions":{"notify.show":{"class":"repeat_safe","leaves_computer":false,"undo":null,"inputs":{"message":{"shape":"text","required":true}}}},"trial":{"actions":{"notify.show":{"sentence":[{"words":"show a notification saying"},{"input":"message"}]}}}}}}"#,
        "bd20aa8d258e41bbcde2a0c6d5082b9391b8ca8ba9b868d89088cc58bc9bec0d",
    ),
    (
        r#"{"run":"try-1","seq":1,"prev":"bd20aa8d258e41bbcde2a0c6d5082b9391b8ca8ba9b868d89088cc58bc9bec0d","owner":2,"at":1000,"event":"resumed"}"#,
        "a2640fa62d6eef18be6ad975087f660c1eb29aa15dd0419714bba8c55e66ff9f",
    ),
    (
        r#"{"run":"try-1","seq":2,"prev":"a2640fa62d6eef18be6ad975087f660c1eb29aa15dd0419714bba8c55e66ff9f","owner":2,"at":1000,"event":{"finished":{"outcome":{"trial":{"end":{"failed":{"step":"","reason":"Sovra was closed while this was being tried, and the copy of the workflow it was trying was not kept. Try it again."}}}}}}}"#,
        "ea7de21387414020f155f4167582be3d796f76ff1b3a461a9c63130eaac558a8",
    ),
];

fn gone_trial() -> Outcome {
    Outcome::Trial {
        end: Box::new(Outcome::WorkflowGone),
        would_stop_at: 0,
    }
}

/// Everything that says how a trial in `state` ended must say that its
/// workflow was gone.
fn says_the_workflow_was_gone(state: &RunState, definition: &Definition) {
    assert_eq!(
        run_view(state, definition, &LocalZone::utc()).status,
        TRIAL_WORDS
    );
    assert_eq!(
        RunIndex::of(state).summary,
        RunSummary::Ended {
            outcome: RunEnding::WorkflowGone,
            words: TRIAL_WORDS.to_owned(),
        }
    );
    let result = trial_result(state, definition).unwrap();
    assert!(!result.worked);
    assert_eq!(result.problems, [PROBLEM]);
}

#[test]
fn a_trial_whose_copy_is_gone_ends_as_that_and_blames_no_step() {
    let definition = one_step("notify.show");
    let first = start_trial(
        &definition,
        &catalogue(),
        RunId::from("try-1"),
        "press-1",
        BTreeMap::new(),
        Who::Me,
        ActedFrom::ThisComputer,
    )
    .unwrap();
    let mut tried = Trial {
        definition,
        entries: Vec::new(),
        owner: 1,
        now: 1_000,
    };
    tried.write(first);
    tried.crash();
    let end = tried.state().ending(Outcome::WorkflowGone);
    assert_eq!(
        end,
        RunEvent::Finished {
            outcome: gone_trial()
        }
    );
    // A trial ends as a trial, here as anywhere.
    let real = tried.state().entry(
        2,
        Timestamp(1_000),
        RunEvent::Finished {
            outcome: Outcome::WorkflowGone,
        },
    );
    assert_eq!(
        tried.state().check(&real),
        Err(WorkflowError::NotATrialEnding)
    );
    tried.write(end);
    says_the_workflow_was_gone(&tried.state(), &tried.definition);
}

#[test]
fn the_ending_an_earlier_sovra_wrote_still_reads_and_says_the_same() {
    let (_, state) = read_as_written(&TRIAL_ENDED_BEFORE);
    // What was written is kept as it was written.
    assert!(matches!(
        state.outcome().map(Outcome::without_trial),
        Some(Outcome::Failed { step, .. }) if step.as_str().is_empty()
    ));
    says_the_workflow_was_gone(&state, &one_step("notify.show"));
    // A step that failed is still a step that failed, whatever its reason
    // says, and so is a reason with no step that is not this one.
    for (step, reason) in [("only", TRIAL_COPY_GONE), ("", "It was not there.")] {
        let failed = Outcome::Failed {
            step: StepId::from(step),
            reason: reason.to_owned(),
        };
        assert!(!failed.is_workflow_gone());
        assert_eq!(RunEnding::of(&failed), RunEnding::Failed);
    }
}

#[test]
fn a_real_run_may_end_so_only_with_nothing_running_and_nothing_stopped() {
    let gone = || RunEvent::Finished {
        outcome: Outcome::WorkflowGone,
    };
    // Its own driver is in the middle of an action.
    let mut run = Trial::new(one_step("mail.move"));
    run.run_step();
    let early = run.state().entry(1, Timestamp(run.now), gone());
    assert_eq!(
        run.state().check(&early),
        Err(WorkflowError::StepStillRunning)
    );
    // Another driver took over: nothing runs under its number.
    run.crash();
    run.write(gone());
    let state = run.state();
    assert_eq!(state.outcome(), Some(&Outcome::WorkflowGone));
    assert_eq!(
        run_view(&state, &run.definition, &LocalZone::utc()).status,
        "It ended because Sovra no longer has the version of the workflow it started with."
    );
    assert_eq!(
        RunEnding::of(state.outcome().unwrap()),
        RunEnding::WorkflowGone
    );
    // The history still says that nobody knows whether the step happened.
    assert_eq!(state.cannot_tell(), [&StepId::from("only")]);

    // A run that was stopped ends as stopped.
    let mut run = Trial::new(one_step("notify.show"));
    run.write(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    });
    let late = run.state().entry(1, Timestamp(run.now), gone());
    assert_eq!(run.state().check(&late), Err(WorkflowError::OutOfTurn));
}

#[test]
fn the_saved_form_of_the_ending_is_pinned() {
    assert_eq!(
        serde_json::to_value(Outcome::WorkflowGone).unwrap(),
        json!("workflow_gone")
    );
    assert_eq!(
        serde_json::to_value(gone_trial()).unwrap(),
        json!({"trial": {"end": "workflow_gone"}})
    );
    assert_eq!(
        serde_json::from_value::<Outcome>(json!({"trial": {"end": "workflow_gone"}})).unwrap(),
        gone_trial()
    );
    assert_eq!(
        serde_json::to_value(RunEnding::WorkflowGone).unwrap(),
        json!("workflow_gone")
    );
}
