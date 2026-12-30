//! A whole workflow by hand: a read, an If, a yes-or-no question and a step
//! that can be put back.

use sovra_core::workflows::{
    ActedFrom, Answer, Definition, Outcome, RunEvent, StepId, StepState, Value, Who,
};
use sovra_runtime::workflows::{Notice, RunChange};

use super::support::{
    MINUTE, Rig, act, all_waiting, ask, count, ended, kinds, question, read, say, tell_the_total,
    text, when_large, workflow,
};

/// Reads a total. A large one is asked about and then saved; a small one is
/// only told.
fn invoice() -> Definition {
    workflow(
        "invoice",
        vec![
            read(),
            when_large(
                vec![
                    ask("approve"),
                    act("save", "test.save", [("text", text("Paid"))]),
                ],
                vec![tell_the_total("tell")],
            ),
        ],
    )
}

#[tokio::test]
async fn a_yes_lets_the_step_it_covers_run_and_the_run_ends_done() {
    let rig = Rig::with(invoice());
    let driver = rig.driver().await;
    let run = rig.press(&driver, "invoice", "press-1").await;

    let asked = question(&driver, &run).await;
    // The question carries the real thing a yes lets through.
    let covers = asked.covers.clone().expect("the question covers the save");
    assert_eq!(covers.action.as_str(), "test.save");
    all_waiting(&driver).await;
    assert_eq!(rig.world.calls_of("test.save"), []);

    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);

    let events = rig.disk.events(&run);
    assert_eq!(
        kinds(&events),
        [
            "started",
            "planned",
            "finished-step",
            "asked",
            "answered",
            "planned",
            "finished-step",
            "ended"
        ]
    );
    // Each step was written down before it was called, with the yes it relies
    // on and the way back its action declares. Nothing puts a step back yet.
    let saved = events
        .iter()
        .find_map(|event| match event {
            RunEvent::StepPlanned(planned) if planned.step.as_str() == "save" => Some(planned),
            _ => None,
        })
        .expect("the save was planned");
    assert_eq!(saved.approved_by.as_ref(), Some(&asked.wait));
    assert_eq!(
        saved.undo.as_ref().map(|undo| undo.action.as_str()),
        Some("test.unsave")
    );
    assert_eq!(count(&events, "undo"), 0);
    assert_eq!(rig.world.calls_of("test.read").len(), 1);
    assert_eq!(rig.world.calls_of("test.save").len(), 1);
    assert_eq!(rig.world.calls_of("test.tell"), []);

    // Read back, every step says where it stands.
    let snapshot = driver.run(&run).await.unwrap();
    assert_eq!(snapshot.damage, None);
    let view = snapshot.view.expect("the workflow is still kept");
    let states: Vec<(&str, StepState)> = view
        .steps
        .iter()
        .map(|step| (step.step.as_str(), step.state))
        .collect();
    assert_eq!(
        states,
        [
            ("read", StepState::Done),
            ("large", StepState::Done),
            ("approve", StepState::Done),
            ("save", StepState::Done),
            ("tell", StepState::Skipped),
        ]
    );
    assert_eq!(driver.runs_in_progress().await.unwrap(), []);
}

#[tokio::test]
async fn a_no_ends_the_run_and_the_step_never_runs() {
    let rig = Rig::with(invoice());
    let driver = rig.driver().await;
    let run = rig.press(&driver, "invoice", "press-1").await;
    let asked = question(&driver, &run).await;

    say(&driver, &run, &asked, Answer::No).await.unwrap();
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::Refused {
            step: StepId::from("approve"),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        }
    );
    assert_eq!(rig.world.calls_of("test.save"), []);
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started",
            "planned",
            "finished-step",
            "asked",
            "answered",
            "ended"
        ]
    );
}

#[tokio::test]
async fn silence_is_a_no_once_the_question_runs_out_of_time() {
    let rig = Rig::with(invoice());
    let driver = rig.driver().await;
    let run = rig.press(&driver, "invoice", "press-1").await;
    question(&driver, &run).await;
    all_waiting(&driver).await;

    // A minute before its time nothing happens.
    rig.advance(9 * MINUTE);
    driver.look_at_timers().await.unwrap();
    all_waiting(&driver).await;
    assert_eq!(count(&rig.disk.events(&run), "expired"), 0);

    rig.advance(MINUTE);
    driver.look_at_timers().await.unwrap();
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::NobodyAnswered {
            step: StepId::from("approve")
        }
    );
    let events = rig.disk.events(&run);
    assert_eq!(count(&events, "expired"), 1);
    assert_eq!(rig.world.calls_of("test.save"), []);
    assert_eq!(driver.open_questions().await.unwrap(), []);
}

#[tokio::test]
async fn the_other_branch_runs_with_what_the_read_gave_back() {
    let rig = Rig::with(invoice());
    rig.world
        .gives("test.read", Value::record([("total", Value::number(100))]));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "invoice", "press-1").await;

    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    let told = rig.world.calls_of("test.tell");
    assert_eq!(told.len(), 1);
    assert_eq!(
        told[0].inputs.get("message"),
        Some(&Value::text("The total is 100"))
    );
    assert_eq!(count(&rig.disk.events(&run), "asked"), 0);
    assert_eq!(rig.world.calls_of("test.save"), []);
}

#[tokio::test]
async fn a_subscriber_hears_of_every_change_in_order() {
    let rig = Rig::with(invoice());
    let driver = rig.driver().await;
    let mut notices = driver.subscribe();
    let run = rig.press(&driver, "invoice", "press-1").await;
    let asked = question(&driver, &run).await;
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    ended(&driver, &run).await;

    // A notice says which run and how far its journal has got, and nothing
    // of what an entry holds.
    let mut heard = Vec::new();
    while heard
        .last()
        .is_none_or(|(_, what)| *what != RunChange::Ended)
    {
        match notices.next().await.expect("the driver is still there") {
            Notice::Run {
                run: of,
                workflow,
                entries,
                what,
            } => {
                assert_eq!(of, run);
                assert_eq!(workflow.as_str(), "invoice");
                heard.push((entries, what));
            }
            other @ (Notice::NotRun { .. }
            | Notice::EverythingStopped { .. }
            | Notice::Missed { .. }) => panic!("not a notice about the run: {other:?}"),
        }
    }
    assert_eq!(
        heard,
        [
            (1, RunChange::Started),
            (2, RunChange::Entry),
            (3, RunChange::Entry),
            (4, RunChange::NeedsYou),
            (5, RunChange::Entry),
            (6, RunChange::Entry),
            (7, RunChange::Entry),
            (8, RunChange::Ended),
        ]
    );
}
