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
