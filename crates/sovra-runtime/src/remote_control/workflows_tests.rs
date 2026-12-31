use sovra_core::workflow_desk::Proposer;
use sovra_core::workflows::{
    ActionName, DoStep, Edit, Input, SequenceRef, Slot, StartTime, Step, StepId, Value as Given,
    When,
};

use super::*;

fn press(number: usize) -> Press {
    Press::new(&format!("{number:032x}")).unwrap()
}

fn phone(number: u8) -> DeviceId {
    DeviceId([number; 32])
}

fn off(name: &str) -> WorkflowOperation {
    WorkflowOperation::TurnOff {
        id: WorkflowId::from(name),
    }
}

#[test]
fn a_press_is_new_once_and_belongs_to_one_phone_and_one_request() {
    let mut presses = Presses::default();
    let Pressed::New(say, _) = presses.take(phone(1), &press(1), &off("a")) else {
        panic!("the first of its name")
    };
    let Pressed::Again(answer) = presses.take(phone(1), &press(1), &off("a")) else {
        panic!("it is being done")
    };
    assert!(answer.borrow().is_none(), "nothing has come of it yet");
    say.send(Some(Went::done("It is off.").write(&press(1))))
        .unwrap();
    assert!(answer.borrow().is_some(), "both hear the one answer");
    assert!(matches!(
        presses.take(phone(1), &press(1), &off("b")),
        Pressed::UsedForAnother
    ));
    // Taken back, its name can be used again.
    presses.forget(phone(1), &press(1));
    assert!(matches!(
        presses.take(phone(1), &press(1), &off("b")),
        Pressed::New(..)
    ));
    // Another phone's press of the same name is another press.
    assert!(matches!(
        presses.take(phone(2), &press(1), &off("a")),
        Pressed::New(..)
    ));
}

#[test]
fn only_so_many_presses_are_remembered_and_the_oldest_goes_first() {
    let mut presses = Presses::default();
    for number in 0..=PRESSES_KEPT {
        assert!(matches!(
            presses.take(phone(1), &press(number), &off("a")),
            Pressed::New(..)
        ));
    }
    assert_eq!(presses.0[&phone(1)].len(), PRESSES_KEPT);
    assert!(matches!(
        presses.take(phone(1), &press(PRESSES_KEPT), &off("a")),
        Pressed::Again(_)
    ));
    assert!(matches!(
        presses.take(phone(1), &press(0), &off("a")),
        Pressed::New(..)
    ));
}

#[tokio::test]
async fn an_act_nobody_answers_is_said_to_be_unknown_and_never_done() {
    let (say, answer) = watch::channel(None);
    drop(say);
    assert!(matches!(
        heard(answer).await,
        RemoteResponse::Error {
            code: ErrorCode::OutcomeUnknown,
            ..
        }
    ));
}

#[test]
fn an_answer_given_again_says_so_and_is_otherwise_the_same() {
    let first = Went::refused(WhyNot::Off, "It is off.").write(&press(1));
    let RemoteResponse::Result { value: again } = once_more(first.clone()) else {
        panic!("an outcome")
    };
    let RemoteResponse::Result { value: mut first } = first else {
        panic!("an outcome")
    };
    assert_eq!(first["again"], false);
    first["again"] = true.into();
    assert_eq!(again, first);
    // An error has no place to say it, and stays the error it was.
    let error = Went::Malformed(NOT_THIS_KIND).write(&press(1));
    assert_eq!(once_more(error.clone()), error);
}

/// Turning off is the one thing a phone offers for a workflow whose file
/// cannot be read, and the desk answers it with the list and not with the
/// workflow. This is the desk's own answer, so it is seen here if it changes.
#[tokio::test]
async fn a_workflow_whose_file_cannot_be_read_is_turned_off_and_said_to_be() {
    let folder = tempfile::tempdir().unwrap();
    let (sender, _events) = async_channel::unbounded();
    let artifacts =
        crate::artifacts::ArtifactRuntime::new(None, sender.clone(), folder.path().into(), None);
    let (turned_off, _nobody_listens) = async_channel::unbounded();
    let desk = crate::workflow_desk::WorkflowDesk::start(
        None,
        artifacts.clone(),
        None,
        crate::workflows::LiveActions::fixed(sovra_core::workflows::builtin_actions()),
        crate::workflow_door::WorkflowDoor::open(),
        crate::workflow_desk::DeskTells {
            events: sender,
            turned_off,
            shortcuts: crate::workflow_desk::ShortcutLink::pair().1,
        },
        &Handle::current(),
    );
    let person = desk.person();
    let by = PersonAt::Phone {
        device: "Sam's phone".into(),
    };
    let made = person
        .carry_out(DeskCommand::CreateDraft {
            request_id: 1,
            title: "Good morning".into(),
            description: String::new(),
            by: Proposer::Person,
            chat: None,
        })
        .await;
    let DeskEvent::Created { view, .. } = made else {
        panic!("made: {made:?}")
    };
    let changed = person
        .carry_out(DeskCommand::ApplyEdits {
            id: view.id.clone(),
            edits: vec![
                Edit::AddStep {
                    at: Slot::new(SequenceRef::Top, 0),
                    step: Step::Do(DoStep {
                        id: StepId::from("say"),
                        action: ActionName::from("chat.say"),
                        connection: None,
                        inputs: [("text".to_owned(), Input::Value(Given::text("Good morning")))]
                            .into(),
                    }),
                },
                Edit::SetWhen {
                    when: When::AtATime {
                        cadence: StartTime::Daily { hour: 8, minute: 0 },
                    },
                },
            ],
            by: Proposer::Person,
            from: by.clone(),
        })
        .await;
    let DeskEvent::Changed { view, .. } = changed else {
        panic!("a step is added: {changed:?}")
    };
    let on = person
        .carry_out(DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: by.clone(),
            agreed: true,
        })
        .await;
    assert!(matches!(on, DeskEvent::TurnedOn { .. }), "{on:?}");

    artifacts
        .update(view.id.as_str(), |artifact| {
            artifact.content = "not a workflow".into();
            Ok(())
        })
        .await
        .unwrap();
    let off = person
        .carry_out(DeskCommand::TurnOff {
            id: view.id.clone(),
            by,
        })
        .await;
    let DeskEvent::Listed { workflows } = &off else {
        panic!("the desk answers with the list: {off:?}")
    };
    assert!(!workflows[0].on);
    assert!(matches!(went_off(off), Went::Done { words, .. } if words == "It is off."));
}
