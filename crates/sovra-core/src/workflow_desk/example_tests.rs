//! The example Sovra gives of a task for a workflow can really be built, tried
//! and turned on.
//!
//! [`WORKFLOW_EXAMPLE`] is what a person sends the first time. An example that
//! today's steps cannot do ends in a workflow that waits for something nobody
//! can fill in. Whoever changes the sentence writes the workflow it describes
//! here.

use super::tests::{add, id, kept, view_of};
use super::*;
use crate::skills::WORKFLOW_EXAMPLE;
use crate::workflows::{
    ActedFrom, ActionName, AskKind, AskStep, DoStep, Effect, Input, OnExpiry, Part, Reference,
    RunEvent, RunId, RunState, StartTime, Step, Template, Value, When, Who, Would, builtin_actions,
    next, sentences, start_trial, trial_result,
};

fn folder(name: &str) -> Value {
    Value::text(if cfg!(windows) {
        format!("C:\\Users\\Sam\\{name}")
    } else {
        format!("/home/sam/{name}")
    })
}

fn act<const N: usize>(name: &str, action: &str, inputs: [(&str, Input); N]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .into_iter()
            .map(|(input, given)| (input.to_owned(), given))
            .collect(),
    })
}

/// "Every weekday at nine, count the files in my Invoices folder and tell me
/// how many there are."
fn the_example() -> Definition {
    let count = act(
        "count",
        "files.list",
        [("folder", Input::Value(folder("Invoices")))],
    );
    let tell = act(
        "tell",
        "notify.show",
        [
            ("title", Input::Value(Value::text("Your invoices"))),
            (
                "text",
                Input::Template(Template(vec![
                    Part::Text("Files in your Invoices folder: ".to_owned()),
                    Part::From(Reference::new("count", ["count"])),
                ])),
            ),
        ],
    );
    built(&[
        Edit::SetWhen {
            when: When::AtATime {
                cadence: StartTime::Weekdays { hour: 9, minute: 0 },
            },
        },
        add(0, count),
        add(1, tell),
    ])
}

fn built(edits: &[Edit]) -> Definition {
    let draft = Definition::draft(id(), "Count my invoices");
    let built = apply_edits(&draft, edits, &builtin_actions())
        .expect("Sovra has every step this takes")
        .definition;
    let report = check(&built, &builtin_actions());
    assert_eq!(report.findings, [], "nothing is left to fill in or to fix");
    built
}

#[test]
fn the_example_sovra_gives_can_be_built_tried_and_turned_on() {
    assert_eq!(
        WORKFLOW_EXAMPLE,
        "Every weekday at nine, count the files in my Invoices folder and tell me how many there \
         are.",
        "write the workflow the new sentence describes in `the_example`"
    );
    let example = the_example();
    let read: Vec<String> = sentences(&example, &builtin_actions(), &LocalZone::utc())
        .into_iter()
        .map(|sentence| sentence.text)
        .collect();
    assert!(
        read[0].contains("weekday") && read[0].contains("9:00"),
        "{read:?}"
    );
    assert!(read[1].contains("ist the files in"), "{read:?}");

    // The try really counts, because that reads and stays on this computer,
    // and shows what it would say without saying it.
    let started = start_trial(
        &example,
        &builtin_actions(),
        RunId::from("try-1"),
        "press-1",
        BTreeMap::new(),
        Who::Me,
        ActedFrom::ThisComputer,
    )
    .expect("a workflow the checker passes can be tried");
    let mut state = RunState::default();
    let mut said = None;
    let mut coming = vec![started];
    for _ in 0..20 {
        for event in std::mem::take(&mut coming) {
            let entry = state.entry(1, Timestamp(1_000), event);
            state
                .apply(&entry)
                .expect("the run takes its own next entry");
        }
        for effect in next(&state, &example, Timestamp(1_000)).expect("the run goes on") {
            coming.push(effect.event());
            match &effect {
                Effect::RunStep { planned } => {
                    assert_eq!(planned.step, StepId::from("count"));
                    let found = Value::record([
                        ("files", Value::List(Vec::new())),
                        ("count", Value::number(3)),
                        ("shortened", Value::YesNo(false)),
                    ]);
                    coming.push(RunEvent::finished(planned, found));
                }
                Effect::WouldDo { would } => {
                    let Would::Do(call) = &would.would else {
                        panic!("expected what a step would do, found {would:?}");
                    };
                    said = call.inputs.get("text").cloned();
                }
                other => assert!(matches!(other, Effect::Finish { .. }), "{other:?}"),
            }
        }
    }
    assert_eq!(said, Some(Value::text("Files in your Invoices folder: 3")));
    let result = trial_result(&state, &example).expect("the try ended");
    assert!(result.worked, "{result:?}");

    // After that nothing stands in the way of turning it on.
    let versions = [kept(&example, 5)];
    let mut record = DeskRecord::default();
    assert_eq!(
        view_of(&example, &record, &versions).next,
        Some(NextStep::Try)
    );
    assert!(record.note_try(Tried::of(&result, Timestamp(2_000))));
    let seen = view_of(&example, &record, &versions);
    assert_eq!(seen.turn_on_words(), [""; 0]);
    assert_eq!(seen.next, Some(NextStep::TurnOn));
    record.turn_on(example.hash(), 0, PersonAt::ThisComputer, Timestamp(3_000));
    assert!(view_of(&example, &record, &versions).on);
}

/// The page's welcome gives the same task, and says that a workflow can ask,
/// before it moves a file for one. That can be built too.
#[test]
fn what_the_pages_welcome_says_a_workflow_does_can_be_built() {
    let welcome = crate::TourStep::Workflows.explanation();
    for says in [
        "counting the files in your Invoices folder every weekday at nine and telling you how \
         many there are",
        "stop to ask you, for example before it moves a file",
    ] {
        assert!(welcome.contains(says), "{welcome}");
    }
    let ask = Step::AskMeFirst(AskStep {
        id: StepId::from("ask"),
        question: Template::plain("Shall I move it?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 600_000,
        on_expiry: OnExpiry::Refuse,
    });
    let moves = act(
        "move",
        "files.move",
        [
            ("file", Input::Value(Value::text("January.pdf"))),
            ("from", Input::Value(folder("Invoices"))),
            ("into", Input::Value(folder("Paid"))),
        ],
    );
    built(&[add(0, ask), add(1, moves)]);
}
