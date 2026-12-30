//! Workflows and actions the tests in this module share.
//!
//! The actions are made up: the app's real list is built elsewhere. They cover
//! each class once, a call that is stricter than its action, an action that
//! leaves this computer only to look something up, and one nobody declared.

use std::collections::BTreeMap;

use super::acted_from::ActedFrom;
use super::definition::{
    AskKind, AskStep, Comparison, ConnectionKind, Definition, DoStep, EditorOnly, IfStep, Input,
    Limits, Number, OnExpiry, Part, Reference, SCHEMA_VERSION, Shape, Step, StepId, StopStep,
    Template, Value, WaitFor, WaitStep, When, Who, WorkflowId,
};
use super::effects::{
    ActionCatalogue, ActionName, ActionSpec, CallTest, EffectClass, InputSpec, Phrase, PlaceKind,
    StricterCall, TextRule, UndoDeclaration, UndoSource,
};
use super::run::{
    Answer, Effect, JournalEntry, RunEvent, RunId, RunState, StartedBy, StepPlanned,
    TriggerEventId, WaitOpened, fold, next, start,
};
use super::start_time::StartTime;
use crate::Timestamp;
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
    let all = every_action();
    // The two that exist only to put a step back.
    let undo_only = ["mail.move_back", "files.move_back"].map(|name| {
        all.get(&ActionName::from(name))
            .expect("both are listed below")
            .clone()
    });
    all.with_undo_only(undo_only)
}

fn every_action() -> ActionCatalogue {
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
            // Who it goes to is a place; what it says is not.
            inputs: BTreeMap::from([
                ("text".to_owned(), InputSpec::required(Shape::Text)),
                (
                    "to".to_owned(),
                    InputSpec::required(Shape::Text).with_place(PlaceKind::SendsTo),
                ),
            ]),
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
                (
                    "folder".to_owned(),
                    InputSpec::required(Shape::Text).with_place(PlaceKind::Changes),
                ),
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
                    Phrase::WhenYes {
                        input: "replace".to_owned(),
                        words: ", replacing any file of that name already there".to_owned(),
                    },
                ],
                "files on this computer",
            )
        },
        ActionSpec {
            inputs: BTreeMap::from([
                ("name".to_owned(), InputSpec::required(Shape::Text)),
                (
                    "folder".to_owned(),
                    InputSpec::required(Shape::Text).with_place(PlaceKind::Changes),
                ),
            ]),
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
            cadence: StartTime::Weekdays { hour: 9, minute: 0 },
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
///
/// It is kept exactly as it was first drawn, because the tests of the picture
/// are written against its shape. The checker refuses it: the question before
/// the message asks for a choice, and only a yes lets a message go. A test that
/// needs a workflow that may be turned on uses [`morning_with_a_yes`].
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

/// [`morning`] with a yes-or-no question called "go" directly before the
/// message: the choice says what to send, and the yes lets it go.
pub(super) fn morning_with_a_yes() -> Definition {
    let mut definition = morning();
    let Some(Step::If(wet)) = definition.steps.get_mut(1) else {
        panic!("the morning workflow has an If second");
    };
    wet.then.insert(1, approval("go"));
    definition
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
        limits: Limits {
            // An hour, so that waits are quick to add up past it, and so that
            // the saved examples stay what they are.
            run_time_ms: 3_600_000,
            ..Limits::starter()
        },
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

/// A driver with no IO, for tests: it keeps the journal in memory, does what
/// [`next`] says and writes only what the fold accepts.
pub(super) struct Trial {
    pub(super) definition: Definition,
    pub(super) entries: Vec<JournalEntry>,
    pub(super) owner: u64,
    pub(super) now: i64,
}

impl Trial {
    pub(super) fn new(definition: Definition) -> Self {
        let first = start(
            &definition,
            &catalogue(),
            RunId::from("run-1"),
            TriggerEventId::by_hand("press-1"),
            BTreeMap::new(),
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        )
        .expect("the checker lets this workflow start");
        let mut trial = Self {
            definition,
            entries: Vec::new(),
            owner: 1,
            now: 1_000,
        };
        trial.write(first);
        trial
    }

    pub(super) fn state(&self) -> RunState {
        fold(&self.entries)
    }

    /// Appends `event`, which the fold must accept.
    pub(super) fn write(&mut self, event: RunEvent) {
        let state = self.state();
        let entry = state.entry(self.owner, Timestamp(self.now), event);
        state
            .check(&entry)
            .unwrap_or_else(|why| panic!("{:?} was refused: {why}", entry.event));
        self.entries.push(entry);
    }

    /// Asks what to do and writes down the entry each effect starts with.
    pub(super) fn act(&mut self) -> Vec<Effect> {
        let effects = next(&self.state(), &self.definition, Timestamp(self.now)).unwrap();
        for effect in &effects {
            self.write(effect.event());
        }
        effects
    }

    pub(super) fn run_step(&mut self) -> StepPlanned {
        match self.act().as_slice() {
            [Effect::RunStep { planned }] => planned.clone(),
            other => panic!("expected one step to run, got {other:?}"),
        }
    }

    pub(super) fn open_wait(&mut self) -> WaitOpened {
        match self.act().as_slice() {
            [Effect::OpenWait { wait }] => wait.clone(),
            other => panic!("expected one question, got {other:?}"),
        }
    }

    pub(super) fn answer(&mut self, wait: &WaitOpened, answer: Answer) {
        self.write(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer,
            content: wait.content,
        });
    }

    /// The driver dies and a new one takes the run over.
    pub(super) fn crash(&mut self) {
        self.owner += 1;
        self.write(RunEvent::Resumed);
    }
}
