//! What was in a file when a person was asked about it: a part of the
//! question, and handed to the step together with the yes.

use super::*;
use crate::workflows::actions::ActionCall;
use crate::workflows::seen::{FileSeen, FilesSeen};

fn only() -> StepId {
    StepId::from("only")
}

/// The files of a step whose file had this content.
fn found(mark: &str) -> FilesSeen {
    FilesSeen {
        file: Some(FileSeen::There {
            mark: mark.to_owned(),
        }),
        replaces: None,
    }
}

/// The next entry is a question. What it is, before it is written.
fn about_to_ask(sim: &Sim) -> WaitOpened {
    let effects = sim.next();
    let [Effect::OpenWait { wait }] = effects.as_slice() else {
        panic!("expected a question, found {effects:?}");
    };
    wait.clone()
}

/// Asks the next question as a driver does that has found `files`.
fn ask_having_found(sim: &mut Sim, files: FilesSeen) -> WaitOpened {
    let wait = about_to_ask(sim);
    let state = sim.state();
    assert_eq!(state.to_look_at(&wait), wait.covers.as_ref());
    let wait = state.with_files(wait, files).unwrap();
    sim.push(RunEvent::WaitOpened(wait.clone())).unwrap();
    wait
}

/// What the step `planned` starts is held to.
fn held_to(sim: &Sim, planned: &StepPlanned) -> Option<FilesSeen> {
    ActionCall::for_step(&sim.state(), planned)
        .unwrap()
        .asked_about
}

#[test]
fn a_yes_hands_the_step_what_was_in_the_file_when_it_was_asked() {
    let mut sim = Sim::new(asked_first("files.move"));
    let wait = ask_having_found(&mut sim, found("first"));
    assert_eq!(wait.files, Some(found("first")));
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    let planned = sim.run_step();
    assert_eq!(held_to(&sim, &planned), Some(found("first")));
}

#[test]
fn a_yes_to_one_file_is_no_yes_to_another() {
    let mut sim = Sim::new(asked_first("files.move"));
    let bare = about_to_ask(&sim);
    let state = sim.state();
    let one = state.with_files(bare.clone(), found("one")).unwrap();
    let other = state.with_files(bare.clone(), found("other")).unwrap();
    // What was found is part of what an answer names.
    assert_ne!(one.content, other.content);
    assert_ne!(one.content, bare.content);
    // A question whose files were changed after it was made is refused.
    let forged = WaitOpened {
        files: other.files.clone(),
        ..one.clone()
    };
    assert_eq!(
        sim.state().check(&sim.entry(RunEvent::WaitOpened(forged))),
        Err(WorkflowError::ContentChanged)
    );
    sim.push(RunEvent::WaitOpened(one.clone())).unwrap();
    for not_asked in [&other, &bare] {
        let answer = RunEvent::WaitAnswered {
            wait: not_asked.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer: Answer::Yes,
            content: not_asked.content,
        };
        assert_eq!(
            sim.state().check(&sim.entry(answer)),
            Err(WorkflowError::ContentChanged)
        );
    }
    sim.answer(&one, Who::Me, Answer::Yes).unwrap();
}

#[test]
fn trying_again_is_a_yes_to_the_file_as_it_is_then() {
    let mut sim = Sim::new(asked_first("files.move"));
    let wait = ask_having_found(&mut sim, found("first"));
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    let first = sim.run_step();
    sim.fail_step(&first);

    // The person is asked again, about the file as it is now.
    let asked = ask_having_found(&mut sim, found("second"));
    sim.decide(&asked, Choice::TryAgain);
    let second = sim.run_step();
    assert_eq!(held_to(&sim, &second), Some(found("second")));
    // The first try is still held to what it was started on.
    assert_eq!(held_to(&sim, &first), Some(found("first")));
    sim.fail_step(&second);

    // There was no file to look at, and the question said so: the one that
    // is put there now is the one that is meant.
    let none = FilesSeen {
        file: Some(FileSeen::NotThere),
        replaces: Some(FileSeen::NotThere),
    };
    let asked = ask_having_found(&mut sim, none);
    sim.decide(&asked, Choice::TryAgain);
    let third = sim.run_step();
    assert_eq!(
        held_to(&sim, &third),
        Some(FilesSeen {
            file: None,
            replaces: Some(FileSeen::NotThere),
        })
    );
    sim.fail_step(&third);

    // A question an earlier Sovra asked holds nothing of its own, so the
    // last one that does still counts.
    let asked = sim.open_wait();
    assert_eq!(asked.files, None);
    sim.decide(&asked, Choice::TryAgain);
    let fourth = sim.run_step();
    assert_eq!(held_to(&sim, &fourth), held_to(&sim, &third));
}

#[test]
fn a_step_nobody_was_asked_about_is_held_to_no_file() {
    let mut sim = Sim::new(one_step("files.move"));
    let planned = sim.run_step();
    assert_eq!(held_to(&sim, &planned), None);
    sim.fail_step(&planned);
    // The person said yes to no file, and is only asked about the failure.
    let wait = about_to_ask(&sim);
    assert!(wait.covers.is_some());
    let state = sim.state();
    assert_eq!(state.to_look_at(&wait), None);
    let with_files = state.with_files(wait, found("any")).unwrap();
    assert_eq!(
        state.check(&sim.entry(RunEvent::WaitOpened(with_files))),
        Err(WorkflowError::OutOfTurn)
    );
    let asked = sim.open_wait();
    sim.decide(&asked, Choice::TryAgain);
    let again = sim.run_step();
    assert_eq!(held_to(&sim, &again), None);
}

#[test]
fn silence_holds_a_step_to_no_file() {
    let mut definition = asked_first("files.move");
    let Step::AskMeFirst(step) = &mut definition.steps[0] else {
        panic!("expected a question first");
    };
    step.on_expiry = OnExpiry::Skip;
    let mut sim = Sim::new(definition);
    let wait = ask_having_found(&mut sim, found("first"));
    sim.now = wait.expires_at().unwrap().0;
    sim.act();
    let planned = sim.run_step();
    assert_eq!(planned.approved_by, None);
    assert_eq!(held_to(&sim, &planned), None);
}

#[test]
fn a_question_that_lets_nothing_through_has_no_file_to_look_at() {
    // The first question of this workflow is a choice.
    let mut definition = asked_first("files.move");
    let Step::AskMeFirst(step) = &mut definition.steps[0] else {
        panic!("expected a question first");
    };
    step.answer = AskKind::Choice {
        options: vec!["Red".to_owned(), "Blue".to_owned()],
    };
    let sim = unchecked(definition);
    let wait = about_to_ask(&sim);
    let state = sim.state();
    assert_eq!(state.to_look_at(&wait), None);
    let with_files = state.with_files(wait, found("any")).unwrap();
    assert_eq!(
        state.check(&sim.entry(RunEvent::WaitOpened(with_files))),
        Err(WorkflowError::OutOfTurn)
    );
}

#[test]
fn a_trial_looks_at_no_file_and_takes_no_question_that_did() {
    let definition = asked_first("files.move");
    let started = start_trial(
        &definition,
        &catalogue(),
        RunId::from("try-1"),
        "press-1",
        BTreeMap::new(),
        Who::Me,
        ActedFrom::ThisComputer,
    )
    .unwrap();
    let mut sim = Sim {
        definition,
        entries: Vec::new(),
        owner: 1,
        now: 1_000,
        folded: RefCell::default(),
    };
    sim.push(started).unwrap();
    let wait = about_to_ask(&sim);
    assert!(wait.covers.is_some());
    let state = sim.state();
    assert_eq!(state.to_look_at(&wait), None);
    let with_files = state.with_files(wait, found("any")).unwrap();
    assert_eq!(
        state.check(&sim.entry(RunEvent::WaitOpened(with_files))),
        Err(WorkflowError::OutOfTurn)
    );
}

#[test]
fn a_question_from_before_files_were_looked_at_still_reads() {
    let mut sim = Sim::new(asked_first("files.move"));
    let wait = sim.open_wait();
    let kept = serde_json::to_value(&wait).unwrap();
    assert!(kept.get("files").is_none(), "{kept}");
    assert_eq!(serde_json::from_value::<WaitOpened>(kept).unwrap(), wait);
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    let planned = sim.run_step();
    assert_eq!(held_to(&sim, &planned), None);
    assert_eq!(planned.step, only());
}
