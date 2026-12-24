//! Workflows and actions the tests in this module share.
//!
//! The actions are made up: the app's real list is built elsewhere. They cover
//! each class once, a call that is stricter than its action, an action that
//! leaves this computer only to look something up, and one nobody declared.

use std::collections::BTreeMap;

use super::definition::{
    AskKind, AskStep, Comparison, ConnectionKind, Definition, DoStep, EditorOnly, IfStep, Input,
    Limits, Number, OnExpiry, Part, Reference, SCHEMA_VERSION, Shape, Step, StepId, StopStep,
    Template, Value, WaitFor, WaitStep, When, Who, WorkflowId,
};
use super::effects::{
    ActionCatalogue, ActionName, ActionSpec, CallTest, EffectClass, InputSpec, Phrase,
    StricterCall, TextRule, UndoDeclaration, UndoSource,
};
use crate::ScheduleCadence;
use crate::connection_catalogue::CatalogueKind;

const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 24 * HOUR_MS;

fn words(text: &str) -> Phrase {
    Phrase::Words(text.to_owned())
}

fn input(name: &str) -> Phrase {
    Phrase::Input(name.to_owned())
}

fn text_inputs<const N: usize>(names: [&str; N]) -> BTreeMap<String, InputSpec> {
    names
        .into_iter()
        .map(|name| (name.to_owned(), InputSpec::required(Shape::Text)))
        .collect()
}

fn shapes<const N: usize>(fields: [(&str, Shape); N]) -> BTreeMap<String, Shape> {
    fields
        .into_iter()
        .map(|(name, shape)| (name.to_owned(), shape))
        .collect()
}

fn undo<const N: usize>(action: &str, inputs: [&str; N]) -> UndoDeclaration {
    UndoDeclaration {
        action: ActionName::from(action),
        inputs: inputs
            .into_iter()
            .map(|name| (name.to_owned(), UndoSource::Input(name.to_owned())))
            .collect(),
    }
}

/// An action that stays on this computer, changes nothing and takes nothing.
fn bare(name: &str, sentence: Vec<Phrase>, touches: &str) -> ActionSpec {
    ActionSpec {
        name: ActionName::from(name),
        sentence,
        touches: touches.to_owned(),
        sends_to: None,
        connection: None,
        inputs: BTreeMap::new(),
        output: BTreeMap::new(),
        declared_class: Some(EffectClass::Reads),
        stricter: Vec::new(),
        undo: None,
    }
}

pub(super) fn catalogue() -> ActionCatalogue {
    let google = Some(ConnectionKind(CatalogueKind::Google));
    ActionCatalogue::new([
        ActionSpec {
            sends_to: Some("your Google account".to_owned()),
            connection: google,
            inputs: text_inputs(["label"]),
            output: shapes([
                ("total", Shape::Number),
                ("sender", Shape::Text),
                ("subject", Shape::Text),
            ]),
            ..bare(
                "mail.newest_invoice",
                vec![words("read the newest email labelled"), input("label")],
                "email in your Google account",
            )
        },
        ActionSpec {
            inputs: text_inputs(["message"]),
            declared_class: Some(EffectClass::RepeatSafe),
            ..bare(
                "notify.show",
                vec![words("show a notification saying"), input("message")],
                "notifications on this computer",
            )
        },
        ActionSpec {
            sends_to: Some("your Google account".to_owned()),
            connection: google,
            inputs: text_inputs(["subject", "label"]),
            output: shapes([("moved", Shape::YesNo)]),
            declared_class: Some(EffectClass::CanBeUndone),
            undo: Some(undo("mail.move_back", ["subject", "label"])),
            ..bare(
                "mail.move",
                vec![
                    words("move the email called"),
                    input("subject"),
                    words("to the label"),
                    input("label"),
                ],
                "email in your Google account",
            )
        },
        ActionSpec {
            sends_to: Some("your Google account".to_owned()),
            connection: google,
            inputs: text_inputs(["subject", "label"]),
            declared_class: Some(EffectClass::RepeatSafe),
            ..bare(
                "mail.move_back",
                vec![
                    words("move the email called"),
                    input("subject"),
                    words("back out of the label"),
                    input("label"),
                ],
                "email in your Google account",
            )
        },
        ActionSpec {
            sends_to: Some("people you message on WhatsApp".to_owned()),
            connection: Some(ConnectionKind(CatalogueKind::WhatsApp)),
            inputs: text_inputs(["text", "to"]),
            declared_class: Some(EffectClass::Final),
            ..bare(
                "message.send",
                vec![words("send"), input("text"), words("to"), input("to")],
                "messages in your WhatsApp",
            )
        },
        ActionSpec {
            sends_to: Some("the weather service".to_owned()),
            inputs: text_inputs(["place"]),
            output: shapes([
                ("summary", Shape::Text),
                ("rain", Shape::YesNo),
                ("high", Shape::Number),
            ]),
            ..bare(
                "weather.today",
                vec![words("look up today's weather in"), input("place")],
                "the weather forecast",
            )
        },
        // Moving a file can be put back; moving it onto a file that is already
        // there cannot, because the file it replaces is gone.
        ActionSpec {
            inputs: BTreeMap::from([
                (
                    "name".to_owned(),
                    InputSpec::required(Shape::Text).with_rule(TextRule::FileName),
                ),
                ("folder".to_owned(), InputSpec::required(Shape::Text)),
                ("replace".to_owned(), InputSpec::optional(Shape::YesNo)),
            ]),
            output: shapes([("moved", Shape::YesNo)]),
            declared_class: Some(EffectClass::CanBeUndone),
            stricter: vec![StricterCall {
                when: CallTest::InputIs {
                    input: "replace".to_owned(),
                    value: Value::YesNo(true),
                },
                class: EffectClass::Final,
            }],
            undo: Some(undo("files.move_back", ["name", "folder"])),
            ..bare(
                "files.move",
                vec![
                    words("move the file"),
                    input("name"),
                    words("into"),
                    input("folder"),
                ],
                "files on this computer",
            )
        },
        ActionSpec {
            inputs: text_inputs(["name", "folder"]),
            declared_class: Some(EffectClass::RepeatSafe),
            ..bare(
                "files.move_back",
                vec![
                    words("move the file"),
                    input("name"),
                    words("back out of"),
                    input("folder"),
                ],
                "files on this computer",
            )
        },
        // Nobody has said what this one does.
        ActionSpec {
            declared_class: None,
            ..bare(
                "mystery.tool",
                vec![words("use the mystery tool")],
                "something Sovra has not been told about",
            )
        },
    ])
}

fn fixed(text: &str) -> Input {
    Input::Value(Value::text(text))
}

fn from(step: &str, field: &str) -> Reference {
    Reference::new(step, [field])
}

/// A workflow on a schedule: read the newest invoice, ask before a large one,
/// say so for a small one, then file it.
pub(super) fn invoices() -> Definition {
    Definition {
        schema_version: SCHEMA_VERSION,
        id: WorkflowId::from("invoices"),
        title: "Check new invoices".to_owned(),
        description: "Reads the newest invoice and asks before a large one is paid.".to_owned(),
        when: When::AtATime {
            cadence: ScheduleCadence::Weekdays { hour: 9, minute: 0 },
        },
        steps: vec![
            Step::Do(DoStep {
                id: StepId::from("read"),
                action: ActionName::from("mail.newest_invoice"),
                connection: Some(ConnectionKind(CatalogueKind::Google)),
                inputs: BTreeMap::from([("label".to_owned(), fixed("Invoices"))]),
            }),
            Step::If(IfStep {
                id: StepId::from("large"),
                left: from("read", "total"),
                test: Comparison::IsMoreThan {
                    value: Input::Value(Value::Number(Number::from(500))),
                },
                then: vec![Step::AskMeFirst(AskStep {
                    id: StepId::from("approve"),
                    question: Template(vec![
                        Part::Text("Pay ".to_owned()),
                        Part::From(from("read", "sender")),
                        Part::Text(" ".to_owned()),
                        Part::From(from("read", "total")),
                        Part::Text("?".to_owned()),
                    ]),
                    answer: AskKind::Approval,
                    who: vec![Who::Me],
                    expires_after_ms: DAY_MS,
                    on_expiry: OnExpiry::Refuse,
                })],
                otherwise: vec![Step::Do(DoStep {
                    id: StepId::from("tell"),
                    action: ActionName::from("notify.show"),
                    connection: None,
                    inputs: BTreeMap::from([(
                        "message".to_owned(),
                        Input::Template(Template(vec![
                            Part::Text("Small invoice from ".to_owned()),
                            Part::From(from("read", "sender")),
                            Part::Text(": ".to_owned()),
                            Part::From(from("read", "total")),
                        ])),
                    )]),
                })],
            }),
            Step::Do(DoStep {
                id: StepId::from("file"),
                action: ActionName::from("mail.move"),
                connection: Some(ConnectionKind(CatalogueKind::Google)),
                inputs: BTreeMap::from([
                    ("subject".to_owned(), Input::From(from("read", "subject"))),
                    ("label".to_owned(), fixed("Paid")),
                ]),
            }),
        ],
        limits: Limits {
            run_time_ms: 2 * DAY_MS,
            ..Limits::starter()
        },
        editor: EditorOnly::default(),
    }
}

/// [`invoices`] as a person might have saved it by hand: its names in another
/// order, and its defaults left out.
pub(super) fn invoice_json() -> &'static str {
    r#"{
  "title": "Check new invoices",
  "id": "invoices",
  "schema_version": 1,
  "description": "Reads the newest invoice and asks before a large one is paid.",
  "when": {"at_a_time": {"cadence": {"weekdays": {"hour": 9, "minute": 0}}}},
  "steps": [
    {"do": {
      "id": "read",
      "action": "mail.newest_invoice",
      "connection": "google",
      "inputs": {"label": {"value": {"text": "Invoices"}}}
    }},
    {"if": {
      "id": "large",
      "left": {"step": "read", "field": ["total"]},
      "test": {"is_more_than": {"value": {"value": {"number": "500.00"}}}},
      "then": [
        {"ask_me_first": {
          "id": "approve",
          "question": [
            {"text": "Pay "},
            {"from": {"step": "read", "field": ["sender"]}},
            {"text": " "},
            {"from": {"field": ["total"], "step": "read"}},
            {"text": "?"}
          ],
          "answer": "approval",
          "who": ["me"],
          "expires_after_ms": 86400000
        }}
      ],
      "otherwise": [
        {"do": {
          "id": "tell",
          "action": "notify.show",
          "inputs": {"message": {"template": [
            {"text": "Small invoice from "},
            {"from": {"step": "read", "field": ["sender"]}},
            {"text": ": "},
            {"from": {"step": "read", "field": ["total"]}}
          ]}}
        }}
      ]
    }},
    {"do": {
      "inputs": {
        "subject": {"from": {"step": "read", "field": ["subject"]}},
        "label": {"value": {"text": "Paid"}}
      },
      "connection": "google",
      "action": "mail.move",
      "id": "file"
    }}
  ],
  "limits": {
    "max_steps": 20,
    "step_time_ms": 60000,
    "run_time_ms": 172800000,
    "tries_per_step": 3,
    "overlap": "skip",
    "queue_at_most": 5,
    "runs_per_day": 50,
    "budgets": {"calls_per_action": 10, "sends_per_run": 3}
  }
}"#
}

/// A workflow started by hand: look up the weather, ask the family what to do
/// when it rains and send their choice, wait, then stop with a message.
pub(super) fn morning() -> Definition {
    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    Definition {
        schema_version: SCHEMA_VERSION,
        id: WorkflowId::from("morning"),
        title: "Morning summary".to_owned(),
        description: String::new(),
        when: When::ByHand,
        steps: vec![
            Step::Do(DoStep {
                id: StepId::from("weather"),
                action: ActionName::from("weather.today"),
                connection: None,
                inputs: BTreeMap::from([("place".to_owned(), fixed("Dubai"))]),
            }),
            Step::If(IfStep {
                id: StepId::from("wet"),
                left: from("weather", "rain"),
                test: Comparison::Equals {
                    value: Input::Value(Value::YesNo(true)),
                },
                then: vec![
                    Step::AskMeFirst(AskStep {
                        id: StepId::from("plan"),
                        question: Template::plain("It will rain. What should the family do?"),
                        answer: AskKind::Choice {
                            options: vec!["Take an umbrella".to_owned(), "Stay in".to_owned()],
                        },
                        who: vec![Who::Me, sam.clone()],
                        expires_after_ms: 2 * HOUR_MS,
                        on_expiry: OnExpiry::AskSomeoneElse {
                            who: vec![sam],
                            expires_after_ms: HOUR_MS,
                        },
                    }),
                    Step::Do(DoStep {
                        id: StepId::from("send"),
                        action: ActionName::from("message.send"),
                        connection: Some(ConnectionKind(CatalogueKind::WhatsApp)),
                        inputs: BTreeMap::from([
                            ("text".to_owned(), Input::From(from("plan", "choice"))),
                            ("to".to_owned(), fixed("Family")),
                        ]),
                    }),
                ],
                otherwise: Vec::new(),
            }),
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Duration { ms: 600_000 },
            }),
            Step::Stop(StopStep {
                id: StepId::from("done"),
                message: Template(vec![
                    Part::Text("Morning summary finished: ".to_owned()),
                    Part::From(from("weather", "summary")),
                ]),
            }),
        ],
        limits: Limits {
            run_time_ms: 6 * HOUR_MS,
            ..Limits::starter()
        },
        editor: EditorOnly::default(),
    }
}

/// The one **Do** step of [`one_step`], called "only".
pub(super) fn only_step(action: &str) -> Step {
    let inputs: &[(&str, &str)] = match action {
        "weather.today" => &[("place", "Dubai")],
        "notify.show" => &[("message", "Hello")],
        "mail.move" | "mail.move_back" => &[("subject", "Invoice 12"), ("label", "Paid")],
        "mail.newest_invoice" => &[("label", "Invoices")],
        "message.send" => &[("text", "Hello"), ("to", "Family")],
        "files.move" | "files.move_back" => &[("name", "a.pdf"), ("folder", "Archive")],
        _ => &[],
    };
    Step::Do(DoStep {
        id: StepId::from("only"),
        action: ActionName::from(action),
        connection: catalogue()
            .get(&ActionName::from(action))
            .and_then(|spec| spec.connection),
        inputs: inputs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), fixed(value)))
            .collect(),
    })
}

/// A workflow started by hand with one step, called "only", built on `action`.
pub(super) fn one_step(action: &str) -> Definition {
    Definition {
        schema_version: SCHEMA_VERSION,
        id: WorkflowId::from("one-step"),
        title: "One step".to_owned(),
        description: String::new(),
        when: When::ByHand,
        steps: vec![only_step(action)],
        limits: Limits::starter(),
        editor: EditorOnly::default(),
    }
}

/// An approval called `id` that waits ten minutes and counts silence as no.
pub(super) fn approval(id: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from(id),
        question: Template::plain("Go ahead?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 600_000,
        on_expiry: OnExpiry::Refuse,
    })
}

/// [`one_step`] with an approval called "ask" directly before the step: the
/// shape the checker demands for a step that cannot be put back.
pub(super) fn asked_first(action: &str) -> Definition {
    let mut definition = one_step(action);
    definition.steps.insert(0, approval("ask"));
    definition
}
