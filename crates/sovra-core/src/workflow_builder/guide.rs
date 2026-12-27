//! What a workflow can be built from, as data a model can rely on.
//!
//! Nothing here is written out by hand as text that could go stale. Every
//! saved form is a real value of the type, serialised. Every action comes
//! from the catalogue the checker uses. The words beside a kind come from a
//! `match` with no catch-all arm, so a new kind does not compile until it
//! is described, and a test fails until it has an example.

use std::collections::BTreeMap;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{MAX_ACTIONS_NAMED, MAX_ACTIONS_SHOWN};
use crate::Timestamp;
use crate::workflows::{
    ActionCatalogue, ActionName, ActionSpec, AskKind, AskStep, Budgets, CallTest, ClockTime,
    Comparison, DoStep, Edit, EditorOnly, EffectClass, FieldKind, FormField, IfStep, Input, Limits,
    OnExpiry, Overlap, Part, PickableAction, Place, PlaceKind, Reference, SequenceRef, Slot,
    StartDay, StartTime, Step, StepId, StopStep, Template, TextRule, Value, WaitFor, WaitStep,
    When, Who, in_quotes,
};

/// One kind of thing, with what it means and exactly how it is saved.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kind {
    /// The kind's name in the saved form.
    pub kind: String,
    pub means: &'static str,
    /// A real example, saved as Sovra saves it.
    pub saved_form: serde_json::Value,
}

/// One input of an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputGuide {
    pub name: String,
    /// A few words for the input: "Folder to move into".
    pub label: String,
    /// One line on what to give.
    pub help: String,
    /// What kind of value it takes: "text", "a number", "a yes or no".
    pub kind: &'static str,
    pub required: bool,
    /// What the text must be, when it has a meaning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<&'static str>,
    /// What the action does at the place this input names, when it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<&'static str>,
}

/// One action a person may pick for a **Do** step.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionGuide {
    pub name: String,
    pub title: String,
    pub description: String,
    /// Whether it only reads, can be repeated, can be put back, or cannot be
    /// undone.
    pub class: &'static str,
    /// The calls that are stricter than that.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stricter: Vec<String>,
    /// The kind of connection it works through, when it needs one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<&'static str>,
    pub inputs: Vec<InputGuide>,
    /// What it gives back, for a later step to use: each field and its kind.
    pub gives_back: serde_json::Value,
    /// What the person reads for each of those, such as "the number of
    /// files", so that whoever reads this guide calls it the same.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub gives_back_in_words: BTreeMap<String, String>,
}

/// Everything a workflow can be built from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Guide {
    pub how: &'static str,
    /// The kinds of step.
    pub steps: Vec<Kind>,
    /// Where a step can go.
    pub places_for_a_step: Vec<Kind>,
    /// How an input is given.
    pub how_a_value_is_given: Vec<Kind>,
    /// The values that can be typed in.
    pub values: Vec<Kind>,
    /// The pieces of a text with earlier results in it.
    pub text_pieces: Vec<Kind>,
    /// What an **If** can compare.
    pub comparisons: Vec<Kind>,
    /// What starts a workflow.
    pub starts: Vec<Kind>,
    /// The forms a start time takes.
    pub start_times: Vec<Kind>,
    /// The kinds of answer an **Ask me first** takes.
    pub answers: Vec<Kind>,
    /// Who may answer.
    pub who_may_answer: Vec<Kind>,
    /// What happens when nobody answers.
    pub when_nobody_answers: Vec<Kind>,
    /// How long a **Wait** lasts.
    pub waits: Vec<Kind>,
    /// Every edit.
    pub edits: Vec<Kind>,
    /// The actions a **Do** step can use.
    pub actions: Vec<ActionGuide>,
    /// Said when there are more actions than are described here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more_actions: Option<String>,
}

const HOW: &str = "A workflow is made empty with workflow_create and changed only by edits sent \
     to workflow_edit. Each saved_form below is exact: write an edit, a step or a value the same \
     way, with the same names. Anything Sovra does not know is refused. A step is named by its \
     id, which you choose: short, lowercase, unique in its workflow. Leave a blank for anything \
     you do not know. A folder is always the full location the person named, or a blank.";

/// The name a value of one of the workflow's kinds is saved under: the one
/// name around its parts, or the bare name of a kind that has none.
fn kind_of(saved: &serde_json::Value) -> String {
    match saved {
        serde_json::Value::String(name) => name.clone(),
        serde_json::Value::Object(parts) => parts.keys().next().cloned().unwrap_or_default(),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::Array(_) => String::new(),
    }
}

fn kinds<T: Serialize>(examples: Vec<T>, means: impl Fn(&T) -> &'static str) -> Vec<Kind> {
    examples
        .into_iter()
        .filter_map(|example| {
            let saved_form = serde_json::to_value(&example).ok()?;
            Some(Kind {
                kind: kind_of(&saved_form),
                means: means(&example),
                saved_form,
            })
        })
        .collect()
}

/// Every kind a type reads, by the names it is saved under, asked of the
/// type's own reader: it is handed a kind that does not exist and lists the
/// ones that do. So the list is the code's, whatever this file says.
fn kinds_read<T: DeserializeOwned>() -> Vec<String> {
    let mut probe = serde_json::Map::new();
    probe.insert("\u{1}".to_owned(), serde_json::Value::Null);
    let Err(error) = serde_json::from_value::<T>(serde_json::Value::Object(probe)) else {
        return Vec::new();
    };
    let text = error.to_string();
    let Some((_, listed)) = text.split_once("expected") else {
        return Vec::new();
    };
    listed
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// Every kind of edit there is, by the name it is saved under.
pub fn edit_kinds() -> Vec<String> {
    kinds_read::<Edit>()
}

/// Every kind of step there is, by the name it is saved under.
pub fn step_kinds() -> Vec<String> {
    kinds_read::<Step>()
}

// ---------------------------------------------------------------------------
// Examples: real values, so the saved forms are the code's own
// ---------------------------------------------------------------------------

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn blank(ask: &str) -> Input {
    Input::Blank {
        ask: ask.to_owned(),
    }
}

fn list_step() -> Step {
    Step::Do(DoStep {
        id: StepId::from("list"),
        action: ActionName::from("files.list"),
        connection: None,
        inputs: [
            (
                "folder".to_owned(),
                blank("Which folder holds your invoices?"),
            ),
            ("ending".to_owned(), text(".pdf")),
        ]
        .into(),
    })
}

fn ask_step() -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from("ask"),
        question: Template(vec![
            Part::Text("Move ".to_owned()),
            Part::From(Reference::new("list", ["count"])),
            Part::Text(" invoices into Paid?".to_owned()),
        ]),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 1_800_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn stop_step(id: &str, message: &str) -> Step {
    Step::Stop(StopStep {
        id: StepId::from(id),
        message: Template::plain(message),
    })
}

fn step_examples() -> Vec<Step> {
    vec![
        list_step(),
        ask_step(),
        Step::If(IfStep {
            id: StepId::from("many"),
            left: Reference::new("list", ["count"]),
            test: Comparison::IsMoreThan {
                value: Input::Value(Value::number(10)),
            },
            then: vec![stop_step("too-many", "There are too many to move at once.")],
            otherwise: Vec::new(),
        }),
        Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Duration { ms: 60_000 },
        }),
        stop_step("done", "Done"),
    ]
}

const fn step_means(step: &Step) -> &'static str {
    match step {
        Step::Do(_) => {
            "Do: one action with its inputs. \"action\" is a name from \"actions\", and \
             \"inputs\" gives each input by its name."
        }
        Step::AskMeFirst(_) => {
            "Ask me first: a question for the person. With the answer \"approval\" it is the \
             yes-or-no question that a step which cannot be undone needs directly before it. \
             Later steps use its result: \"approved\", \"choice\", or a form field's name. \
             \"expires_after_ms\" is how long it waits for an answer, and may be no longer \
             than one run may take: an hour in a new workflow."
        }
        Step::If(_) => {
            "If / Otherwise: looks at one earlier result (\"left\") and carries on with the \
             steps in \"then\" or the steps in \"otherwise\"."
        }
        Step::Wait(_) => "Wait: for a length of time, or until a moment.",
        Step::Stop(_) => "Stop: ends the run with a message.",
    }
}

fn slot_examples() -> Vec<SequenceRef> {
    vec![
        SequenceRef::Top,
        SequenceRef::Then {
            of: StepId::from("many"),
        },
        SequenceRef::Otherwise {
            of: StepId::from("many"),
        },
    ]
}

const fn slot_means(sequence: &SequenceRef) -> &'static str {
    match sequence {
        SequenceRef::Top => {
            "The workflow's own list of steps. A place for a step is written \
             {\"sequence\": …, \"index\": n}: index 0 is before the first step of that list, \
             and the number of steps in it is after the last."
        }
        SequenceRef::Then { .. } => "The steps under an If that run when it is true.",
        SequenceRef::Otherwise { .. } => "The steps under an If that run when it is false.",
    }
}

fn input_examples() -> Vec<Input> {
    vec![
        text("Paid"),
        Input::From(Reference::new("list", ["count"])),
        Input::Template(Template(vec![
            Part::Text("There are ".to_owned()),
            Part::From(Reference::new("list", ["count"])),
            Part::Text(" invoices.".to_owned()),
        ])),
        blank("Which folder holds your invoices?"),
    ]
}

const fn input_means(input: &Input) -> &'static str {
    match input {
        Input::Value(_) => "A value written in the workflow. See \"values\".",
        Input::From(_) => {
            "Taken from an earlier step: that step's id, and the field of what it gave back. \
             A place, such as a folder, can never be given this way."
        }
        Input::Template(_) => {
            "Text with earlier results dropped in: pieces of fixed text and results, in order. \
             See \"text_pieces\"."
        }
        Input::Blank { .. } => {
            "Left blank, with the question to put to the person. Use it for anything you do \
             not know, and always for a folder the person has not named by its full location. \
             A workflow with a blank cannot be turned on until the person fills it in."
        }
    }
}

fn value_examples() -> Vec<Value> {
    vec![
        Value::text("Paid"),
        Value::number(500),
        Value::YesNo(true),
        Value::List(vec![Value::text("a.pdf"), Value::text("b.pdf")]),
        Value::record([("name", Value::text("a.pdf")), ("size", Value::number(12))]),
    ]
}

const fn value_means(value: &Value) -> &'static str {
    match value {
        Value::Text(_) => "Text.",
        Value::Number(_) => "A number, written as text so it is exact: \"500\", \"499.50\".",
        Value::YesNo(_) => "Yes (true) or no (false).",
        Value::List(_) => "A list of values of one kind.",
        Value::Record(_) => "A group of named values.",
    }
}

fn part_examples() -> Vec<Part> {
    vec![
        Part::Text("There are ".to_owned()),
        Part::From(Reference::new("list", ["count"])),
    ]
}

const fn part_means(part: &Part) -> &'static str {
    match part {
        Part::Text(_) => "Fixed words.",
        Part::From(_) => "An earlier step's result, dropped in at this spot.",
    }
}

fn comparison_examples() -> Vec<Comparison> {
    vec![
        Comparison::Equals {
            value: text("Paid"),
        },
        Comparison::Contains {
            value: text("invoice"),
        },
        Comparison::IsMoreThan {
            value: Input::Value(Value::number(500)),
        },
        Comparison::IsEmpty,
        Comparison::IsOneOf {
            values: vec![Value::text("Paid"), Value::text("Sent")],
        },
    ]
}

const fn comparison_means(comparison: &Comparison) -> &'static str {
    match comparison {
        Comparison::Equals { .. } => "The result is exactly this.",
        Comparison::Contains { .. } => {
            "Text holds these words, whatever their capitals, or a list holds this item."
        }
        Comparison::IsMoreThan { .. } => "A number is more than this one.",
        Comparison::IsEmpty => "There is nothing in it.",
        Comparison::IsOneOf { .. } => "The result is one of these.",
    }
}

fn when_examples() -> Vec<When> {
    vec![
        When::ByHand,
        When::AtATime {
            cadence: StartTime::Weekdays { hour: 9, minute: 0 },
        },
    ]
}

const fn when_means(when: &When) -> &'static str {
    match when {
        When::ByHand => "The person presses Run. A new workflow starts this way.",
        When::AtATime { .. } => "At a time on the clock. \"cadence\" is one of \"start_times\".",
    }
}

fn start_time_examples() -> Vec<StartTime> {
    let mut examples = vec![
        StartTime::Daily { hour: 9, minute: 0 },
        StartTime::Weekdays { hour: 9, minute: 0 },
        StartTime::Weekly {
            weekday: StartDay::Monday,
            hour: 9,
            minute: 0,
        },
        StartTime::EveryHours { hours: 2 },
        StartTime::EveryMinutes { minutes: 30 },
        StartTime::EveryFor {
            every_ms: 600_000,
            window_ms: 3_600_000,
        },
        StartTime::Once {
            delay_ms: 3_600_000,
        },
    ];
    // A date that is not in range gives no example, and the test that every
    // form has one then fails.
    if let Some(at) = ClockTime::new(2030, 1, 7, 9, 0) {
        examples.push(StartTime::OnceAt { at });
    }
    examples
}

const fn start_time_means(start: &StartTime) -> &'static str {
    match start {
        StartTime::Daily { .. } => "Every day at this time, on the person's own clock.",
        StartTime::Weekdays { .. } => "Monday to Friday at this time.",
        StartTime::Weekly { .. } => "Once a week, on this day at this time.",
        StartTime::EveryHours { .. } => "Every so many hours.",
        StartTime::EveryMinutes { .. } => "Every so many minutes.",
        StartTime::EveryFor { .. } => {
            "Every \"every_ms\" from the moment the workflow is turned on, for \"window_ms\"."
        }
        StartTime::Once { .. } => "Once, this long after the workflow is turned on.",
        StartTime::OnceAt { .. } => "Once, at this date and time on the person's own clock.",
    }
}

fn answer_examples() -> Vec<AskKind> {
    vec![
        AskKind::Approval,
        AskKind::Choice {
            options: vec!["File it".to_owned(), "Leave it".to_owned()],
        },
        AskKind::Form {
            fields: vec![FormField {
                name: "amount".to_owned(),
                label: "How much is it for?".to_owned(),
                kind: FieldKind::Number,
            }],
        },
    ]
}

const fn answer_means(answer: &AskKind) -> &'static str {
    match answer {
        AskKind::Approval => {
            "Yes or no. The only kind that lets a step which cannot be undone go ahead."
        }
        AskKind::Choice { .. } => "One of a few choices.",
        AskKind::Form { .. } => {
            "A few things to fill in. A field's kind is \"text\", \"number\" or \"yes_no\". Its \
             label is the question the person reads beside the box, and every sentence calls the \
             answer by it."
        }
    }
}

fn who_examples() -> Vec<Who> {
    vec![
        Who::Me,
        Who::Person {
            name: "Sam".to_owned(),
        },
    ]
}

const fn who_means(who: &Who) -> &'static str {
    match who {
        Who::Me => "The person this Sovra belongs to.",
        Who::Person { .. } => "Someone else, by the name the person knows them by.",
    }
}

fn expiry_examples() -> Vec<OnExpiry> {
    vec![
        OnExpiry::Refuse,
        OnExpiry::Skip,
        OnExpiry::AskSomeoneElse {
            who: vec![Who::Person {
                name: "Sam".to_owned(),
            }],
            expires_after_ms: 900_000,
        },
    ]
}

const fn expiry_means(expiry: &OnExpiry) -> &'static str {
    match expiry {
        OnExpiry::Refuse => {
            "The answer is no and the run stops. This is what happens when \"on_expiry\" is \
             left out, and the only one allowed before a step that cannot be undone."
        }
        OnExpiry::Skip => "The run carries on without an answer.",
        OnExpiry::AskSomeoneElse { .. } => {
            "The question goes to someone else once. If they do not answer, the answer is no."
        }
    }
}

fn wait_examples() -> Vec<WaitFor> {
    vec![
        WaitFor::Duration { ms: 60_000 },
        WaitFor::Until {
            at: Timestamp(1_893_456_000_000),
            at_most_ms: 86_400_000,
        },
    ]
}

const fn wait_means(wait: &WaitFor) -> &'static str {
    match wait {
        WaitFor::Duration { .. } => "For this long, in thousandths of a second.",
        WaitFor::Until { .. } => "Until this moment, and never longer than \"at_most_ms\".",
    }
}

fn edit_examples() -> Vec<Edit> {
    let read = || StepId::from("list");
    vec![
        Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: list_step(),
        },
        Edit::RemoveStep {
            step: StepId::from("pause"),
        },
        Edit::MoveStep {
            step: StepId::from("pause"),
            to: Slot::new(
                SequenceRef::Then {
                    of: StepId::from("many"),
                },
                1,
            ),
        },
        Edit::ReplaceStep {
            step: StepId::from("pause"),
            with: stop_step("pause", "Done"),
        },
        Edit::SetInput {
            step: read(),
            input: "folder".to_owned(),
            give: blank("Which folder holds your invoices?"),
        },
        Edit::ClearInput {
            step: read(),
            input: "ending".to_owned(),
        },
        Edit::SetWhen {
            when: When::AtATime {
                cadence: StartTime::Weekdays { hour: 9, minute: 0 },
            },
        },
        Edit::SetLimits {
            limits: Limits {
                max_steps: 20,
                step_time_ms: 60_000,
                run_time_ms: 86_400_000,
                tries_per_step: 3,
                overlap: Overlap::Skip,
                queue_at_most: 5,
                runs_per_day: 50,
                budgets: Budgets {
                    calls_per_action: 10,
                    sends_per_run: 3,
                },
            },
        },
        Edit::Rename {
            title: Some("File my invoices".to_owned()),
            description: Some("Moves each new invoice into Paid.".to_owned()),
        },
        Edit::PlaceBox {
            step: read(),
            place: Place { x: 4, y: -2 },
        },
        Edit::ClearPlace { step: read() },
        Edit::Tidy,
        Edit::SetLabel {
            step: read(),
            label: "Find the invoices".to_owned(),
        },
        Edit::ClearLabel { step: read() },
        Edit::SetNote {
            step: read(),
            note: "Only PDF files".to_owned(),
        },
        Edit::ClearNote { step: read() },
        Edit::SetEditor {
            editor: EditorOnly {
                places: [(read(), Place { x: 1, y: 2 })].into(),
                labels: [(read(), "Find the invoices".to_owned())].into(),
                notes: BTreeMap::new(),
            },
        },
    ]
}

const fn edit_means(edit: &Edit) -> &'static str {
    match edit {
        Edit::AddStep { .. } => {
            "Puts a new step into a gap. Every id in it must be new. A step that cannot be \
             undone is added together with its yes-or-no question, in the same change."
        }
        Edit::RemoveStep { .. } => "Takes a step out. An If takes the steps under it with it.",
        Edit::MoveStep { .. } => {
            "Moves a step to a gap, counted as the lists stand before the move."
        }
        Edit::ReplaceStep { .. } => {
            "Changes what a step is and does. The new step carries the same id."
        }
        Edit::SetInput { .. } => "Gives a Do step one of its inputs.",
        Edit::ClearInput { .. } => "Takes one input away from a Do step.",
        Edit::SetWhen { .. } => "Changes what starts the workflow.",
        Edit::SetLimits { .. } => {
            "Sets every limit at once. Leave the limits alone unless the person asks."
        }
        Edit::Rename { .. } => {
            "Changes the name, the description, or both. A part left out stays as it is."
        }
        Edit::PlaceBox { .. } => "Puts a step's box somewhere in the picture.",
        Edit::ClearPlace { .. } => "Lets one box go back to its tidy place.",
        Edit::Tidy => "Lets every box go back to its tidy place.",
        Edit::SetLabel { .. } => "Pins a short label to a step.",
        Edit::ClearLabel { .. } => "Takes a step's label away.",
        Edit::SetNote { .. } => "Pins a note to a step.",
        Edit::ClearNote { .. } => "Takes a step's note away.",
        Edit::SetEditor { .. } => {
            "Sets every place, label and note at once. Sovra writes this itself; you rarely \
             need it."
        }
    }
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

const fn class_words(class: EffectClass) -> &'static str {
    match class {
        EffectClass::Reads => "Only reads. It changes nothing.",
        EffectClass::RepeatSafe => "Changes something, and doing it twice is the same as once.",
        EffectClass::CanBeUndone => {
            "Changes something. There is a way back, but Sovra cannot do it for the person yet."
        }
        EffectClass::Final => {
            "Cannot be undone. It needs a yes-or-no Ask me first directly before it, one that \
             stops the workflow when nobody answers."
        }
    }
}

const fn stricter_words(class: EffectClass) -> &'static str {
    match class {
        EffectClass::Reads => "it only reads",
        EffectClass::RepeatSafe => "it changes something and is safe to repeat",
        EffectClass::CanBeUndone => "it changes something and has a way back",
        EffectClass::Final => {
            "it cannot be undone, and needs a yes-or-no Ask me first directly before it"
        }
    }
}

const fn rule_words(rule: TextRule) -> &'static str {
    match rule {
        TextRule::FileName => "One file name, with no folder in it.",
        TextRule::EmailAddress => "One email address.",
        TextRule::OwnForm => {
            "A list or a group in JSON, as text, exactly as the app describes it. Written here, \
             never taken from an earlier step."
        }
        TextRule::FolderLocation => {
            "The full location of one folder on this computer, which the person chose. Never \
             make one up or guess it from a name: when the person has not given the full \
             location, leave a blank with a question."
        }
    }
}

const fn place_words(place: PlaceKind) -> &'static str {
    match place {
        PlaceKind::ReadsFrom => {
            "A place this reads from. It is written in the workflow or left blank; it cannot \
             come from an earlier step."
        }
        PlaceKind::Changes => {
            "A place this changes things in. It is written in the workflow or left blank; it \
             cannot come from an earlier step."
        }
        PlaceKind::SendsTo => {
            "A place this sends to. It is written in the workflow or left blank; it cannot \
             come from an earlier step."
        }
    }
}

pub(super) fn plain_value(value: &Value) -> String {
    match value {
        Value::Text(text) => in_quotes(text),
        Value::Number(number) => number.words(),
        Value::YesNo(true) => "yes".to_owned(),
        Value::YesNo(false) => "no".to_owned(),
        Value::List(_) | Value::Record(_) => "a certain value".to_owned(),
    }
}

fn action_guide(pick: &PickableAction, spec: &ActionSpec) -> ActionGuide {
    let stricter = spec
        .stricter
        .iter()
        .map(|call| {
            let then = stricter_words(call.class);
            match &call.when {
                CallTest::InputIs { input, value } => {
                    format!(
                        "When {} is {}, {then}.",
                        in_quotes(input),
                        plain_value(value)
                    )
                }
                CallTest::InputGiven { input } => {
                    format!("When {} is given, {then}.", in_quotes(input))
                }
            }
        })
        .collect();
    let inputs = spec
        .inputs
        .iter()
        .map(|(name, input)| InputGuide {
            name: name.clone(),
            label: input.label.clone(),
            help: input.help.clone(),
            kind: input.shape.words(),
            required: input.required,
            rule: input.rule.map(rule_words),
            place: input.place.map(place_words),
        })
        .collect();
    ActionGuide {
        name: spec.name.as_str().to_owned(),
        title: pick.title.to_owned(),
        description: pick.description.to_owned(),
        class: class_words(spec.class()),
        stricter,
        needs: spec.connection.map(crate::workflows::ConnectionKind::words),
        inputs,
        gives_back: serde_json::to_value(&spec.output).unwrap_or(serde_json::Value::Null),
        gives_back_in_words: spec
            .output
            .keys()
            .filter_map(|field| Some((field.clone(), pick.action.output_label(field)?.words())))
            .collect(),
    }
}

/// The actions a guide describes, and what is said of those it has no room
/// for.
///
/// `find` keeps only the actions whose name, title or description holds it,
/// whatever its capitals. At most [`MAX_ACTIONS_SHOWN`] are described; the
/// next [`MAX_ACTIONS_NAMED`] are named, and the rest counted.
pub(super) fn chosen<'a>(
    catalogue: &'a ActionCatalogue,
    pickable: &'a [PickableAction],
    find: Option<&str>,
) -> (Vec<(&'a PickableAction, &'a ActionSpec)>, Option<String>) {
    // An empty term finds everything.
    let wanted = crate::text_search::Needle::new(find.unwrap_or_default());
    let mut matching: Vec<(&PickableAction, &ActionSpec)> = pickable
        .iter()
        .filter_map(|pick| {
            let spec = catalogue.get(&ActionName::from(pick.action.name()))?;
            [spec.name.as_str(), pick.title, pick.description]
                .into_iter()
                .any(|words| wanted.found_in(words))
                .then_some((pick, spec))
        })
        .collect();
    let more = matching.len().saturating_sub(MAX_ACTIONS_SHOWN);
    let more_actions = (more > 0).then(|| {
        let named: Vec<&str> = matching
            .iter()
            .skip(MAX_ACTIONS_SHOWN)
            .take(MAX_ACTIONS_NAMED)
            .map(|(_, spec)| spec.name.as_str())
            .collect();
        let unnamed = more.saturating_sub(named.len());
        let rest = if unnamed == 0 {
            String::new()
        } else {
            format!(", and {unnamed} others")
        };
        format!(
            "and {more} more: {}{rest}. Ask for workflow_actions again with \"find\" set to a \
             word from the one you need.",
            named.join(", ")
        )
    });
    matching.truncate(MAX_ACTIONS_SHOWN);
    (matching, more_actions)
}

/// Everything a workflow can be built from: the kinds of step and edit with
/// their exact saved forms, and the actions a person may pick.
pub fn guide(
    catalogue: &ActionCatalogue,
    pickable: &[PickableAction],
    find: Option<&str>,
) -> Guide {
    let (shown, more_actions) = chosen(catalogue, pickable, find);
    Guide {
        how: HOW,
        steps: kinds(step_examples(), step_means),
        places_for_a_step: kinds(slot_examples(), slot_means),
        how_a_value_is_given: kinds(input_examples(), input_means),
        values: kinds(value_examples(), value_means),
        text_pieces: kinds(part_examples(), part_means),
        comparisons: kinds(comparison_examples(), comparison_means),
        starts: kinds(when_examples(), when_means),
        start_times: kinds(start_time_examples(), start_time_means),
        answers: kinds(answer_examples(), answer_means),
        who_may_answer: kinds(who_examples(), who_means),
        when_nobody_answers: kinds(expiry_examples(), expiry_means),
        waits: kinds(wait_examples(), wait_means),
        edits: kinds(edit_examples(), edit_means),
        actions: shown
            .into_iter()
            .map(|(pick, spec)| action_guide(pick, spec))
            .collect(),
        more_actions,
    }
}

/// The saved form of one kind of edit, for telling a model how to write the
/// one it got wrong.
pub(super) fn edit_example(kind: &str) -> Option<serde_json::Value> {
    kinds(edit_examples(), edit_means)
        .into_iter()
        .find(|example| example.kind == kind)
        .map(|example| example.saved_form)
}

#[cfg(test)]
pub(super) mod drift {
    //! Every kind the code reads has an example here, and nothing else does.

    use std::collections::BTreeSet;

    use super::*;

    fn named(kinds: &[Kind]) -> BTreeSet<String> {
        kinds.iter().map(|kind| kind.kind.clone()).collect()
    }

    fn read<T: DeserializeOwned>() -> BTreeSet<String> {
        let kinds: BTreeSet<String> = kinds_read::<T>().into_iter().collect();
        assert!(!kinds.is_empty(), "the reader lists its kinds");
        kinds
    }

    /// Every list of kinds in a guide, beside the kinds its type reads.
    pub(in super::super) fn every_kind(guide: &Guide) -> Vec<(BTreeSet<String>, BTreeSet<String>)> {
        vec![
            (named(&guide.steps), read::<Step>()),
            (named(&guide.places_for_a_step), read::<SequenceRef>()),
            (named(&guide.how_a_value_is_given), read::<Input>()),
            (named(&guide.values), read::<Value>()),
            (named(&guide.text_pieces), read::<Part>()),
            (named(&guide.comparisons), read::<Comparison>()),
            (named(&guide.starts), read::<When>()),
            (named(&guide.start_times), read::<StartTime>()),
            (named(&guide.answers), read::<AskKind>()),
            (named(&guide.who_may_answer), read::<Who>()),
            (named(&guide.when_nobody_answers), read::<OnExpiry>()),
            (named(&guide.waits), read::<WaitFor>()),
            (named(&guide.edits), read::<Edit>()),
        ]
    }
}
