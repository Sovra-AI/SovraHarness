use serde_json::{Value as Json, json};

use super::super::phone_fixtures::is_the_example;
use super::super::{
    DataQuery, ErrorCode, PROTOCOL_VERSION, RemoteOperation, RemoteRequest, RemoteResponse,
    SessionGuard,
};
use super::*;
use crate::group::{DeviceId, PeerAddress};
use crate::workflow_runs::{CoveredRow, DecisionChoice};
use crate::workflows::{FormField, StepId, WaitId, Who};

const GENERATION: DeviceId = DeviceId([1; 32]);
const SESSION: DeviceId = DeviceId([3; 32]);

fn press() -> Press {
    Press::new("4f0c6a1e9d2b47538c1a0e6f7b3d5a92").unwrap()
}

fn seen() -> DefinitionHash {
    DefinitionHash(ContentHash([0x9b; 32]))
}

fn content() -> ContentHash {
    ContentHash([0x41; 32])
}

fn id() -> WorkflowId {
    WorkflowId::from("art-1765350000000-4")
}

const QUESTION: &str = "run-7c21:s2/ask/1";

fn envelope(sequence: u32, request: WorkflowOperation) -> RemoteRequest {
    RemoteRequest {
        version: PROTOCOL_VERSION,
        operation: RemoteOperation::Workflow {
            generation: GENERATION,
            session: SESSION,
            sequence,
            press: press(),
            request: Box::new(request),
        },
    }
}

fn answered(answer: PhoneAnswer) -> WorkflowOperation {
    WorkflowOperation::Answer {
        question: QUESTION.into(),
        content: content(),
        answer,
    }
}

fn filled(field: usize) -> FilledIn {
    FilledIn {
        field,
        ..FilledIn::default()
    }
}

fn form() -> Vec<FilledIn> {
    vec![
        FilledIn {
            text: Some("INV-204".into()),
            ..filled(1)
        },
        FilledIn {
            number: Some("12.50".into()),
            ..filled(2)
        },
        FilledIn {
            yes: Some(true),
            ..filled(3)
        },
    ]
}

/// Every act a phone can send, by the name of its example.
fn every_act() -> Vec<(&'static str, WorkflowOperation)> {
    let run = RunId::from("run-7c21");
    vec![
        (
            "try",
            WorkflowOperation::Try {
                id: id(),
                seen: seen(),
            },
        ),
        (
            "run",
            WorkflowOperation::Run {
                id: id(),
                seen: seen(),
                confirmed: false,
            },
        ),
        ("stop-run", WorkflowOperation::StopRun { run }),
        (
            "turn-on",
            WorkflowOperation::TurnOn {
                id: id(),
                seen: seen(),
                confirmed: true,
            },
        ),
        ("turn-off", WorkflowOperation::TurnOff { id: id() }),
        ("stop-everything", WorkflowOperation::StopEverything {}),
        (
            "let-run-again",
            WorkflowOperation::LetRunAgain {
                stop: "run-stop-1".into(),
            },
        ),
        ("answer-yes", answered(PhoneAnswer::Yes {})),
        ("answer-no", answered(PhoneAnswer::No {})),
        ("answer-choice", answered(PhoneAnswer::Choice { option: 2 })),
        (
            "answer-form",
            answered(PhoneAnswer::Form { values: form() }),
        ),
        (
            "answer-decision",
            answered(PhoneAnswer::Decision {
                choice: Choice::TryAgain,
            }),
        ),
        (
            "move-on",
            WorkflowOperation::MoveOn {
                question: QUESTION.into(),
                content: content(),
            },
        ),
        (
            "approve-plan",
            WorkflowOperation::ApprovePlan {
                chat: "chat-1".into(),
                plan: PlanId::new("plan-1"),
                assumptions: vec![
                    PhoneAssumption::ItWas {},
                    PhoneAssumption::Changed {
                        to: "Paid invoices go into the folder Done".into(),
                    },
                    PhoneAssumption::TakenOut {},
                ],
            },
        ),
        (
            "decline-plan",
            WorkflowOperation::DeclinePlan {
                chat: "chat-1".into(),
                plan: PlanId::new("plan-1"),
            },
        ),
    ]
}

#[test]
fn every_act_is_sent_as_its_example_and_read_back_as_it_was() {
    for (name, act) in every_act() {
        assert!(act.validate().is_ok(), "{name}");
        let request = envelope(7, act);
        let written = serde_json::to_value(&request).unwrap();
        let read: RemoteRequest = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(read, request, "{name}");
        is_the_example(&format!("workflow-act-{name}-request.json"), &written);
    }
}

#[test]
fn every_read_is_sent_as_its_example_and_read_back_as_it_was() {
    let view = Some("5f1c0a9b7e3d2146".to_owned());
    for (name, query) in [
        ("workflows", DataQuery::Workflows { view: None }),
        (
            "workflow",
            DataQuery::Workflow {
                id: id().as_str().into(),
                view: view.clone(),
            },
        ),
        (
            "workflow-runs",
            DataQuery::WorkflowRuns {
                id: id().as_str().into(),
                after: Some("1765350000000/run-7c21".into()),
                limit: Some(20),
                view: None,
            },
        ),
        (
            "workflow-run",
            DataQuery::WorkflowRun {
                run: "run-7c21".into(),
                view: None,
            },
        ),
        ("workflow-questions", DataQuery::WorkflowQuestions { view }),
        (
            "workflow-question",
            DataQuery::WorkflowQuestion {
                question: QUESTION.into(),
                view: None,
            },
        ),
    ] {
        assert!(query.validate().is_ok(), "{name}");
        let request = RemoteRequest {
            version: PROTOCOL_VERSION,
            operation: RemoteOperation::Data {
                generation: GENERATION,
                session: SESSION,
                sequence: 4,
                query,
            },
        };
        let written = serde_json::to_value(&request).unwrap();
        let read: RemoteRequest = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(read, request, "{name}");
        is_the_example(&format!("{name}-request.json"), &written);
    }
}

#[test]
fn a_computer_says_what_it_can_be_asked_and_an_older_one_is_recognised() {
    let ready = |features: Vec<String>| RemoteResponse::Ready {
        computer_name: None,
        version: PROTOCOL_VERSION,
        generation: GENERATION,
        session: SESSION,
        max_request_bytes: super::super::MAX_REQUEST_BYTES,
        max_response_bytes: super::super::MAX_RESPONSE_BYTES,
        address: PeerAddress {
            device: DeviceId([2; 32]),
            relay: None,
            addrs: vec!["192.168.1.20:49152".into()],
        },
        features,
    };
    let now = serde_json::to_value(ready(vec![WORKFLOWS_FEATURE.into()])).unwrap();
    assert_eq!(now["features"], json!(["workflows"]));
    is_the_example("ready-features-response.json", &now);

    // One from before the list says nothing of it, and reads as one that can
    // do none of it. A name a phone does not know is only passed over.
    let older = serde_json::to_value(ready(Vec::new())).unwrap();
    assert!(older.get("features").is_none());
    assert_eq!(
        serde_json::from_value::<RemoteResponse>(older).unwrap(),
        ready(Vec::new())
    );
    let mut newer = now;
    newer["features"] = json!(["workflows", "something-later"]);
    assert!(serde_json::from_value::<RemoteResponse>(newer).is_ok());
}

/// What an older computer does with a request it does not know, and this one
/// with one from a later phone: it cannot be read, so nothing is done.
#[test]
fn a_request_of_another_form_cannot_be_read_at_all() {
    let good = serde_json::to_value(envelope(
        1,
        WorkflowOperation::Run {
            id: id(),
            seen: seen(),
            confirmed: false,
        },
    ))
    .unwrap();
    let with = |path: &[&str], value: Json| {
        let mut bad = good.clone();
        let mut at = &mut bad;
        for name in path {
            at = &mut at[*name];
        }
        *at = value;
        bad
    };
    let request = ["operation", "request"];
    for bad in [
        with(
            &["operation", "press"],
            json!("4F0C6A1E9D2B47538C1A0E6F7B3D5A92"),
        ),
        with(&["operation", "press"], json!("4f0c")),
        with(&["operation", "press"], Json::Null),
        with(&["operation", "phone"], json!("Sam's phone")),
        with(&[request[0], request[1], "act"], json!("edit")),
        with(&[request[0], request[1], "act"], json!("delete")),
        with(&[request[0], request[1], "seen"], json!("9b")),
        with(&[request[0], request[1], "by"], json!("this_computer")),
        with(&["operation", "op"], json!("workflows")),
    ] {
        assert!(
            serde_json::from_value::<RemoteRequest>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn names_and_texts_are_bounded_before_anything_is_looked_up() {
    let long = "x".repeat(MAX_NAME_BYTES + 1);
    let plan = |assumptions| WorkflowOperation::ApprovePlan {
        chat: "chat-1".into(),
        plan: PlanId::new("plan-1"),
        assumptions,
    };
    let to = |to: &str| PhoneAssumption::Changed { to: to.into() };
    let text = |text: String| {
        answered(PhoneAnswer::Form {
            values: vec![FilledIn {
                text: Some(text),
                ..filled(1)
            }],
        })
    };
    for (bad, what) in [
        (
            WorkflowOperation::TurnOff {
                id: WorkflowId::from(""),
            },
            "no name",
        ),
        (
            WorkflowOperation::TurnOff {
                id: WorkflowId::from(long.as_str()),
            },
            "a long name",
        ),
        (
            WorkflowOperation::StopRun {
                run: RunId::from("a\nb"),
            },
            "a broken name",
        ),
        (
            WorkflowOperation::LetRunAgain { stop: long.clone() },
            "a long stop",
        ),
        (text("é".repeat(MAX_FORM_TEXT_CHARS + 1)), "a long text"),
        (
            answered(PhoneAnswer::Form {
                values: vec![filled(1)],
            }),
            "an empty box",
        ),
        (
            answered(PhoneAnswer::Form {
                values: vec![FilledIn {
                    text: Some("a".into()),
                    yes: Some(true),
                    ..filled(1)
                }],
            }),
            "a box filled twice",
        ),
        (
            plan(vec![PhoneAssumption::ItWas {}; MAX_ASSUMPTIONS + 1]),
            "too many",
        ),
        (plan(vec![to("  ")]), "an empty change"),
        (plan(vec![to("a\nb")]), "a change on two lines"),
        (
            plan(vec![to(&"é".repeat(MAX_LEFT_ASSUMPTION_CHARS + 1))]),
            "a long change",
        ),
    ] {
        assert!(bad.validate().is_err(), "{what}");
    }
    assert!(text("é".repeat(MAX_FORM_TEXT_CHARS)).validate().is_ok());
    assert!(
        plan(vec![to(&"é".repeat(MAX_LEFT_ASSUMPTION_CHARS))])
            .validate()
            .is_ok()
    );

    for (bad, what) in [
        (
            DataQuery::Workflow {
                id: String::new(),
                view: None,
            },
            "no name",
        ),
        (
            DataQuery::WorkflowRun {
                run: long.clone(),
                view: None,
            },
            "a long name",
        ),
        (
            DataQuery::Workflows {
                view: Some(long.clone()),
            },
            "a long view",
        ),
        (
            DataQuery::WorkflowRuns {
                id: "a".into(),
                after: None,
                limit: Some(crate::workflow_runs::MAX_RUNS_SHOWN + 1),
                view: None,
            },
            "a long page",
        ),
        (
            DataQuery::WorkflowRuns {
                id: "a".into(),
                after: None,
                limit: Some(0),
                view: None,
            },
            "an empty page",
        ),
    ] {
        assert!(bad.validate().is_err(), "{what}");
    }
}

#[test]
fn an_act_takes_its_place_in_the_connections_one_count() {
    let mut guard = SessionGuard::new(GENERATION, SESSION);
    let off = || WorkflowOperation::TurnOff { id: id() };
    assert_eq!(
        guard.admit_workflow(&envelope(2, off())),
        Err(ErrorCode::StaleSession),
        "a gap"
    );
    assert_eq!(
        guard.admit_workflow(&envelope(1, off())),
        Ok((&press(), &off()))
    );
    assert_eq!(
        guard.admit_workflow(&envelope(1, off())),
        Err(ErrorCode::StaleSession),
        "sent twice"
    );
    // One that is refused for its content has used its number all the same.
    let bad = WorkflowOperation::TurnOff {
        id: WorkflowId::from(""),
    };
    assert_eq!(
        guard.admit_workflow(&envelope(2, bad)),
        Err(ErrorCode::InvalidRequest)
    );
    assert!(guard.admit_workflow(&envelope(3, off())).is_ok());
}

// ---------------------------------------------------------------------------
// An answer, set against the question
// ---------------------------------------------------------------------------

fn question(kind: QuestionKind) -> QuestionRow {
    QuestionRow {
        run: RunId::from("run-7c21"),
        workflow: id(),
        title: "File my invoices".into(),
        wait: WaitId::question(&StepId::from("s2"), 1),
        words: "Is this invoice paid?".into(),
        kind,
        covers: Some(CoveredRow {
            words: "move \"a.pdf\" from \"Invoices\" into \"Paid\"".into(),
            places: Vec::new(),
            cannot_be_undone: false,
            leaves_computer: false,
        }),
        expires_at: None,
        when_expired: None,
        content: content(),
        trial: false,
        who: vec![Who::Me],
        asked_next: Vec::new(),
    }
}

fn field(name: &str, kind: FieldKind) -> FormField {
    FormField {
        name: name.into(),
        label: format!("The {name}"),
        kind,
    }
}

#[test]
fn an_answer_is_given_by_number_and_only_to_a_question_it_fits() {
    let yes_or_no = question(QuestionKind::YesOrNo);
    let choice = question(QuestionKind::Choice {
        options: vec!["Paid".into(), "Not paid".into()],
    });
    let boxes = question(QuestionKind::Form {
        fields: vec![
            field("number", FieldKind::Text),
            field("total", FieldKind::Number),
            field("paid", FieldKind::YesNo),
        ],
    });
    let trouble = question(QuestionKind::Decision {
        choices: vec![DecisionChoice {
            choice: Choice::LeaveIt,
            label: "Leave it".into(),
        }],
    });
    assert_eq!(PhoneAnswer::Yes {}.given_to(&yes_or_no), Ok(Answer::Yes));
    assert_eq!(
        PhoneAnswer::Choice { option: 2 }.given_to(&choice),
        Ok(Answer::Choice {
            option: "Not paid".into()
        })
    );
    assert_eq!(
        PhoneAnswer::Form { values: form() }.given_to(&boxes),
        Ok(Answer::Form {
            values: BTreeMap::from([
                ("number".to_owned(), Value::Text("INV-204".into())),
                ("paid".to_owned(), Value::YesNo(true)),
                (
                    "total".to_owned(),
                    Value::Number(Number::parse("12.5").unwrap())
                ),
            ])
        })
    );
    assert_eq!(
        PhoneAnswer::Decision {
            choice: Choice::LeaveIt
        }
        .given_to(&trouble),
        Ok(Answer::Decision {
            choice: Choice::LeaveIt
        })
    );
    for asked in [&yes_or_no, &choice, &boxes] {
        assert_eq!(PhoneAnswer::No {}.given_to(asked), Ok(Answer::No));
    }

    // What cannot be an answer to this question is the phone's mistake.
    let mut short = form();
    short.pop();
    let mut twice = form();
    twice[2] = twice[0].clone();
    let mut more = form();
    more.push(FilledIn {
        yes: Some(true),
        ..filled(4)
    });
    for (answer, asked) in [
        (PhoneAnswer::Yes {}, &choice),
        (PhoneAnswer::Yes {}, &trouble),
        (PhoneAnswer::No {}, &trouble),
        (PhoneAnswer::Choice { option: 0 }, &choice),
        (PhoneAnswer::Choice { option: 3 }, &choice),
        (
            PhoneAnswer::Decision {
                choice: Choice::TryAgain,
            },
            &trouble,
        ),
        (PhoneAnswer::Form { values: short }, &boxes),
        (PhoneAnswer::Form { values: twice }, &boxes),
        (PhoneAnswer::Form { values: more }, &boxes),
    ] {
        assert_eq!(
            answer.given_to(asked),
            Err(Unfit::NotThisKind),
            "{answer:?}"
        );
    }

    // What the person typed is theirs to put right, and is told so without
    // the workflow's own words.
    let mut typed = form();
    typed[1].number = Some("12,50".into());
    let Err(Unfit::Typed(why)) = (PhoneAnswer::Form { values: typed }).given_to(&boxes) else {
        panic!("a comma is not taken for a point");
    };
    assert!(
        why.starts_with("What is in box 2 is not a number."),
        "{why}"
    );
}

#[test]
fn only_a_plan_is_built_through_the_window_and_only_a_plan_is_answered_as_one() {
    for (name, act) in every_act() {
        assert_eq!(act.needs_the_window(), name == "approve-plan", "{name}");
        assert_eq!(
            act.plan_command().is_some(),
            name.ends_with("-plan"),
            "{name}"
        );
    }
    let (_, approve) = every_act().remove(13);
    assert_eq!(
        approve.plan_command(),
        Some(PlanCommand::Build {
            session_id: "chat-1".into(),
            plan: PlanId::new("plan-1"),
            assumptions: vec![
                AssumptionAnswer::AsItWas,
                AssumptionAnswer::Changed {
                    to: "Paid invoices go into the folder Done".into()
                },
                AssumptionAnswer::TakenOut,
            ],
        })
    );
}
