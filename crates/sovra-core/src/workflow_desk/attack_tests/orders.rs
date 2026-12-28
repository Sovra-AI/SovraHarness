//! What a letter says may not become what the AI is told to do, in a workflow an earlier
//! Sovra saved that way either.

use super::*;
use crate::remote_control::workflow_pages::reasons_it_stays_off;

const PUT_RIGHT: &str = "Put that in \"Text to read\", and write in \"Question\" what you want to \
                         know from it.";

/// Saved before Sovra knew the rule, and put to use then.
fn saved_before(when: When) -> Desk {
    let mut does_as_told = ask_ai("reads", "", text("Hello"));
    let Step::Do(step) = &mut does_as_told else {
        unreachable!("it is a step that does something");
    };
    step.inputs
        .insert("question".to_owned(), from("read", "text"));
    let mut desk = Desk::agreed(vec![read_file("read", "a.txt"), does_as_told]);
    desk.working.when = when;
    desk.yes(when != When::ByHand);
    desk
}

#[test]
fn a_workflow_saved_in_that_shape_opens_and_says_what_to_put_right() {
    let desk = saved_before(When::ByHand);
    let seen = desk.view();
    let faults: Vec<_> = seen.report.errors().collect();
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(faults[0].step, Some(StepId::from("reads")));
    assert_eq!(faults[0].input.as_deref(), Some("question"));
    assert_eq!(
        faults[0].message,
        format!(
            "Step 2 gives the AI something from a file, a folder or an app as its \"Question\". \
             {PUT_RIGHT}"
        )
    );
    // Neither a run nor a test run, also with a yes to everything.
    let facts = RunFacts {
        definition: &desk.working,
        report: Some(&seen.report),
        new_to_agree: seen.new_to_agree.as_ref(),
        agreed: true,
        scheduled_too: true,
    };
    let refused = may_run_now(&facts).unwrap_err();
    assert_eq!(refused.kind, WhyNot::NotReady);
    assert_eq!(refused.to_fix, [faults[0].message.clone()]);
    let refused = may_try_now(seen.hash, seen.hash, &seen.report, &[]).unwrap_err();
    assert_eq!(refused.kind, WhyNot::NotReady);
    assert_eq!(refused.to_fix, [faults[0].message.clone()]);
    // A phone says the same.
    let page = desk.on_a_phone();
    assert!(page.to_string().contains("Text to read"), "{page}");
    assert_eq!(page["run"]["can"], false, "{page}");
}

#[test]
fn it_cannot_be_turned_on_or_go_live_before_it_is_put_right() {
    let at_8 = When::AtATime {
        cadence: StartTime::Daily { hour: 8, minute: 0 },
    };
    let mut desk = saved_before(at_8);
    assert!(desk.view().on);
    // The person changes something else in it.
    desk.person(&[gives("read", "file", text("b.txt"))]);
    let seen = desk.view();
    assert!(!seen.goes_live_by_itself());
    let reasons = reasons_it_stays_off(&seen);
    assert!(
        reasons.iter().any(|one| one.reason.contains(PUT_RIGHT)),
        "{reasons:?}"
    );
    // Put right by hand it is ready again.
    desk.person(&[
        gives("reads", "question", text("What does it want?")),
        gives("reads", "text", from("read", "text")),
    ]);
    assert!(desk.view().report.is_ready());
}
