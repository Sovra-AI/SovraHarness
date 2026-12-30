//! The question about a step that went wrong shows what that step was, in the
//! form an approval uses, and never stands in for an approval.

use super::*;
use crate::time_zone::LocalZone;
use crate::workflows::summary::sentences;

/// The next entry is a question. What it is, before it is written.
fn about_to_ask(sim: &Sim) -> WaitOpened {
    let effects = sim.next();
    let [Effect::OpenWait { wait }] = effects.as_slice() else {
        panic!("expected a question, found {effects:?}");
    };
    wait.clone()
}

/// The words a step's sentence reads out for what it does.
fn does(sim: &Sim, number: &str) -> String {
    let line = sentences(&sim.definition, &catalogue(), &LocalZone::utc())
        .into_iter()
        .find(|line| line.number.as_deref() == Some(number))
        .expect("the step has a sentence");
    line.text
        .trim_start_matches("Do: ")
        .trim_end_matches('.')
        .to_owned()
}

#[test]
fn a_question_about_a_step_nobody_can_vouch_for_shows_what_it_was_going_to_do() {
    let (mut sim, planned) = lost("mail.move");
    let wait = sim.open_wait();
    let shown = wait.covers.clone().expect("the question names the step");
    assert_eq!(shown, Covered::of(&planned));
    assert_eq!(shown.words(&catalogue()), does(&sim, "1"));
    assert_eq!(
        wait.asked.words(),
        "Sovra cannot tell whether this happened. It was started, and Sovra stopped before \
         it heard back. Trying again may do it twice."
    );
    // The try it leads to is asked about in its turn, and shows the same.
    sim.decide(&wait, Choice::TryAgain);
    let second = sim.run_step();
    sim.lose_step(&second);
    let again = sim.open_wait();
    assert_eq!(again.covers, Some(Covered::of(&second)));
}

#[test]
fn a_question_about_a_step_that_did_not_work_shows_what_it_was_going_to_do() {
    let mut sim = at_step("mail.move");
    let planned = sim.run_step();
    sim.fail_step(&planned);
    let wait = sim.open_wait();
    assert!(matches!(wait.asked, Asked::Failed { .. }));
    assert_eq!(wait.covers, Some(Covered::of(&planned)));
    // It certainly did not happen, so nothing is said of doing it twice.
    assert!(!wait.asked.words().contains("twice"));
}

#[test]
fn the_journal_takes_no_such_question_that_shows_something_else() {
    let (mut sim, planned) = lost("mail.move");
    let asks = about_to_ask(&sim);
    assert_eq!(asks.covers, Some(Covered::of(&planned)));
    let mut other = Covered::of(&planned);
    other
        .inputs
        .insert("label".to_owned(), Value::text("Another label"));
    let state = sim.state();
    let shows = |covers: Option<Covered>| {
        WaitOpened::new(
            state.run_id().expect("the run has started"),
            state.definition_hash().expect("it was started from one"),
            asks.wait.clone(),
            asks.asked.clone(),
            asks.who.clone(),
            None,
            covers,
        )
    };
    assert_eq!(
        sim.push(RunEvent::WaitOpened(shows(Some(other)))),
        Err(WorkflowError::OutOfTurn)
    );
    // One an earlier Sovra asked shows nothing, and still counts.
    let asked_before = shows(None);
    sim.push(RunEvent::WaitOpened(asked_before.clone()))
        .unwrap();
    sim.decide(&asked_before, Choice::CarryOn);
    assert_eq!(sim.outcome(), Outcome::Done);
}

#[test]
fn what_such_a_question_shows_is_never_taken_for_a_yes() {
    // A yes, then a try nobody can vouch for, then a person who has it tried
    // again: the second try goes ahead under the yes that was given.
    let (mut sim, first, wait) = silent_send();
    assert_eq!(wait.covers, Some(Covered::of(&first)));
    sim.decide(&wait, Choice::TryAgain);
    let second = sim.run_step();
    assert_eq!(second.attempt, 2);
    assert_eq!(second.key, first.key);
    sim.finish_step(&second, empty());
    assert_eq!(sim.outcome(), Outcome::Done);
}
