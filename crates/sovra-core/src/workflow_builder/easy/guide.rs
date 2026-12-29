//! How to write a workflow in the easy form, short enough for a small AI.
//!
//! The actions come from the catalogue, a line for each, so a new action is
//! in here without a word written for it. The examples are real steps, and a
//! test reads them.

use serde::Serialize;
use serde_json::{Map, Value as Json, json};

use super::super::guide::{chosen, plain_value};
use super::apps::AppGuide;
use super::read::{NOBODYS_HOME, may_be_left_out, short_name};
use super::short::{SAY, short};
use crate::workflows::{
    ActionCatalogue, ActionName, ActionSpec, BuiltinAction, CallTest, EffectClass, InputSpec,
    PickableAction, Shape, TextRule, Value, in_quotes,
};

/// What a workflow can be built from, in the easy form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EasyGuide {
    /// Every step there is, each written out once.
    pub steps: Vec<EasyLine>,
    /// Said when there are more actions than are described here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more_actions: Option<String>,
    /// What the connected apps can do that this is about.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<AppGuide>,
    /// Said when the person has connected apps, and this was not asked about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more_apps: Option<String>,
    pub how: [&'static str; 3],
    /// Changes to a workflow that is there.
    pub edits: Vec<EasyLine>,
}

/// One thing a workflow can do. A small AI copies what it sees written, so the
/// example stands right beside what it is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EasyLine {
    pub to: String,
    pub write: Json,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl EasyLine {
    fn new(to: &str, write: Json, note: Option<&str>) -> Self {
        Self {
            to: to.to_owned(),
            write: short(write),
            note: note.map(str::to_owned),
        }
    }

    /// "- Wait: {"wait":"10 minutes"}"
    fn words(&self) -> String {
        let note = self.note.as_deref().map(|note| format!(" {note}"));
        format!("- {}: {}{}", self.to, self.write, note.unwrap_or_default())
    }
}

const HOW: [&str; 3] = [
    "\"id\" is a short name for a step. A later text uses what the step gave by that name, like \
     \"There are {list.count} files\".",
    "A folder is its full location, exactly as the person gave it. What the person did not say \
     is {\"blank\":\"the question for them\"}. Never make up a folder.",
    "\"when\" stands beside \"steps\": \"every day at 9:00\", \"every weekday at 9:00\", \
     \"every Monday at 9:00\", \"every 2 hours\", \"every 30 minutes\" or \"by hand\".",
];
/// What starts a workflow, for a plan.
const STARTS: &str = "Start by hand, every few minutes or hours, every day, every weekday or once \
                      a week, at a set time";

/// What the person's own apps add, for a plan. Which ones there are is said with the plan.
const IN_APPS: &str = "Look things up in an app the person has connected, such as Notion, and \
                       change one thing there after they say yes";

/// What the AI is asked where the person wants something they said to be gone on with. It is
/// a request to answer them: "Say more about this." alone got them a report on a text.
pub(super) const EXPAND: &str = "Reply warmly and say more.";

/// What the step for the AI is for. Called "Ask the AI about a text", with nothing in its
/// example, it was never used for a file: the whole letter was said to the person.
const FOR_THE_AI: &str = "Have the AI sum up a text, or find something in it";
/// What comes after it, and what may not stand in it: what the AI is told to do is followed
/// as it stands, so nothing that was read may be there.
const AFTER_THE_AI: [&str; 2] = [
    "Then {\"say\":\"{answer.answer}\"}, or nobody sees it.",
    "What a file, a folder or an app gave goes in \"text\", never in \"question\".",
];

/// The steps that are no action.
fn other_steps() -> Vec<EasyLine> {
    vec![
        EasyLine::new(
            "Ask the person, and go on after a yes",
            json!({ "ask": "Shall I copy the letter?" }),
            Some("A no ends the workflow. To show an earlier result, put it in the question."),
        ),
        EasyLine::new(
            "Ask the person, and do other things after a yes than after a no",
            json!({
                "ask": "Are you okay?",
                "yes": [
                    { "do": "chat.say", "text": "Good!" },
                    { "ask": "Why?", "id": "why", "answer": "text" },
                    { "do": "ai.answer", "id": "more", "question": EXPAND, "text": "{why.answer}" },
                    { "do": "chat.say", "text": "{more.answer}" },
                ],
            }),
            Some(
                "With \"answer\":\"text\" they answer in their own words, as for any why, what \
                 or how. \"no\" takes steps as \"yes\" does: write it only when they said what a \
                 no does.",
            ),
        ),
        EasyLine::new(
            "Ask the person to choose",
            json!({ "ask": "Where are you today?", "id": "ask", "choices": ["Home", "Work"] }),
            Some("Gives {ask.choice}."),
        ),
        EasyLine::new(
            "Go one of two ways, depending on an earlier result",
            json!({
                "if": "{read.text}", "contains": "urgent",
                "then": [{ "do": "chat.say", "text": "It is urgent." }],
                "otherwise": [{ "stop": "Nothing is urgent." }],
            }),
            Some(
                "Only where one is asked for, and never for a yes or no. In place of \"contains\" it \
                 can have \"equals\", \"is_more_than\", \"is_one_of\" or \"is_empty\":true.",
            ),
        ),
        EasyLine::new("Wait", json!({ "wait": "10 minutes" }), None),
        EasyLine::new(
            "End early and say why",
            json!({ "stop": "There is nothing to do." }),
            Some("After its last step a workflow ends by itself."),
        ),
    ]
}

fn edits() -> Vec<EasyLine> {
    vec![
        EasyLine::new(
            "Change parts of a step",
            json!({ "change": "list", "ending": ".png" }),
            None,
        ),
        EasyLine::new("Take a step out", json!({ "remove": "wait" }), None),
        EasyLine::new(
            "Move a step",
            json!({ "move": "ask", "before": "list" }),
            None,
        ),
    ]
}

/// What stands for an input in an example, when its kind does not say it well.
const EXAMPLES: [(&str, &str, &str); 4] = [
    ("files.list", "ending", ".pdf"),
    ("files.make_folder", "name", "Letters"),
    ("ai.answer", "question", "Sum it up in one line."),
    ("ai.answer", "text", "{read.text}"),
];
/// The words the examples here have for `input`, which may be left out of the action.
pub(super) fn is_an_examples(action: &ActionName, input: &str, value: &str) -> bool {
    (action.as_str(), input) == ("files.list", "ending") && [".pdf", ".png"].contains(&value)
}

/// What a step gives that says something of the step itself. A small AI takes
/// it for the result.
const OF_ITSELF: [&str; 1] = ["shortened"];

fn example_of(action: &ActionName, name: &str) -> Option<&'static str> {
    EXAMPLES
        .iter()
        .find(|(of, input, _)| action.as_str() == *of && name == *input)
        .map(|(.., example)| *example)
}

/// An example of an input. `folders` is how many places the step has so far.
pub(super) fn example(
    action: &ActionName,
    name: &str,
    spec: &InputSpec,
    folders: &mut usize,
) -> Json {
    if let Some(example) = example_of(action, name) {
        return json!(example);
    }
    match (spec.rule, &spec.shape) {
        (Some(TextRule::FolderLocation), _) => {
            *folders += 1;
            let named = if *folders == 1 { "letters" } else { "backup" };
            json!(format!("{NOBODYS_HOME}/{named}"))
        }
        (Some(TextRule::FileName), _) => json!("letter.txt"),
        (Some(TextRule::EmailAddress), _) => json!("somebody@example.com"),
        (Some(TextRule::OwnForm), _) => json!("{}"),
        (None, Shape::Text) if !spec.choices.is_empty() => json!(spec.choices[0]),
        (None, Shape::YesNo) => json!(true),
        (None, Shape::Number) => json!(10),
        (None, Shape::List(_)) => json!([]),
        (None, Shape::Text | Shape::Record(_)) => json!("…"),
    }
}

/// An input that may be left out: "\"ending\", like .pdf".
fn may_take(action: &ActionName, name: &str, spec: &InputSpec) -> String {
    let like = match (example_of(action, name), spec.rule, &spec.shape) {
        (Some(example), ..) => format!(", like {example}"),
        (None, None, Shape::YesNo) => ", true or false".to_owned(),
        (None, Some(TextRule::FileName), _) => ", for another name".to_owned(),
        (None, Some(TextRule::FolderLocation), _) => ", a folder".to_owned(),
        (None, Some(TextRule::EmailAddress), _) => ", an email address".to_owned(),
        (None, Some(TextRule::OwnForm), _) => ", JSON as text".to_owned(),
        (None, None, Shape::Text) if !spec.choices.is_empty() => {
            format!(", one of {}", spec.choices.join(", "))
        }
        (None, None, Shape::Text) => String::new(),
        (None, None, other) => format!(", {}", other.words()),
    };
    format!("\"{name}\"{like}")
}

/// One action, written out as a step.
fn action_line(pick: &PickableAction, spec: &ActionSpec) -> EasyLine {
    const ASK_FIRST: &str =
        "it cannot be undone, so Sovra puts a question for the person before it by itself.";
    let id = short_name(&spec.name);
    let mut write = Map::new();
    write.insert("do".to_owned(), json!(spec.name));
    let mut notes: Vec<String> = Vec::new();
    // Something that only reads is there for what it gives.
    if spec.class() == EffectClass::Reads {
        write.insert("id".to_owned(), json!(id));
        let gives: Vec<String> = spec
            .output
            .iter()
            .filter(|(name, _)| !pick.action.is_a_mark(name) && !OF_ITSELF.contains(&name.as_str()))
            .map(|(name, shape)| match shape {
                Shape::Text => format!("{{{}.{name}}}", id.as_str()),
                other => format!("{{{}.{name}}} ({})", id.as_str(), other.words()),
            })
            .collect();
        notes.push(format!("Gives {}.", gives.join(" and ")));
    }
    let mut folders = 0;
    let (needed, others): (Vec<_>, Vec<_>) = spec
        .inputs
        .iter()
        .partition(|(name, input)| input.required && !may_be_left_out(&spec.name, name));
    for (name, input) in needed {
        write.insert(name.clone(), example(&spec.name, name, input, &mut folders));
    }
    let others: Vec<String> = others
        .into_iter()
        .map(|(name, input)| may_take(&spec.name, name, input))
        .collect();
    if !others.is_empty() {
        notes.push(format!("May take {}.", others.join(" and ")));
    }
    let asks_the_ai = pick.action == BuiltinAction::AiAnswer;
    if asks_the_ai {
        notes = AFTER_THE_AI.map(str::to_owned).to_vec();
    }
    if spec.class() == EffectClass::Final {
        notes.push(format!("Careful: {ASK_FIRST}"));
    }
    for call in &spec.stricter {
        if call.class == EffectClass::Final {
            let when = match &call.when {
                CallTest::InputIs {
                    input,
                    value: Value::YesNo(yes),
                } => format!("With {input} {yes}"),
                CallTest::InputIs { input, value } => {
                    format!("With {input} {}", plain_value(value))
                }
                CallTest::InputGiven { input } => format!("With {input} given"),
            };
            notes.push(format!("{when} {ASK_FIRST}"));
        }
    }
    EasyLine {
        to: if asks_the_ai { FOR_THE_AI } else { pick.title }.to_owned(),
        write: short(Json::Object(write)),
        note: (!notes.is_empty()).then(|| notes.join(" ")),
    }
}

/// How to write a workflow in the easy form. `find` keeps only some actions,
/// as it does for the long guide.
pub fn easy_guide(
    catalogue: &ActionCatalogue,
    pickable: &[PickableAction],
    find: Option<&str>,
) -> EasyGuide {
    let (shown, more_actions) = chosen(catalogue, pickable, find);
    let mut steps: Vec<EasyLine> = shown
        .into_iter()
        .map(|(pick, spec)| action_line(pick, spec))
        .collect();
    steps.extend(other_steps());
    EasyGuide {
        steps,
        more_actions,
        apps: Vec::new(),
        more_apps: None,
        how: HOW,
        edits: edits(),
    }
}

impl EasyGuide {
    #[must_use]
    pub fn with_apps(mut self, apps: Vec<AppGuide>, connected: &[String]) -> Self {
        let told = |name: &&String| apps.iter().any(|app| app.app == **name);
        let others: Vec<String> = connected
            .iter()
            .filter(|name| !told(name))
            .map(|name| in_quotes(name))
            .collect();
        self.more_apps = (!others.is_empty()).then(|| {
            format!(
                "The person has connected {}. To see what one of them can do, call \
                 workflow_actions with its name in \"find\".",
                others.join(", ")
            )
        });
        self.apps = apps;
        self
    }

    /// The guide as plain text, for a turn that writes steps. It reads the same in every
    /// such turn, and in every chat.
    pub fn words(&self) -> String {
        let mut said = vec![
            "How to write the steps. Each is one flat JSON object, and \"steps\" is the list of \
             them in the order they happen. These are all there are. Take the one that does what \
             is asked:"
                .to_owned(),
        ];
        said.extend(self.steps.iter().map(EasyLine::words));
        said.extend(self.more_actions.iter().map(|more| format!("- {more}")));
        said.extend(self.how.iter().map(|line| (*line).to_owned()));
        said.join("\n")
    }

    /// How a workflow is changed that is there, where not every step is written again.
    pub fn changes(&self) -> String {
        let mut said = vec![
            "New steps go in \"steps\", with \"after\" or \"before\" beside it and the id of a \
             step that is there. In \"edits\" you can:"
                .to_owned(),
        ];
        said.extend(self.edits.iter().map(EasyLine::words));
        said.join("\n")
    }

    /// Whether this is all there is to know: no action and no app is only named or counted.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.more_actions.is_none() && self.more_apps.is_none() && self.apps.is_empty()
    }

    /// What a workflow can do at all, for a turn that plans one.
    pub fn can_do(&self) -> String {
        let mut said = vec!["What a workflow can do:".to_owned()];
        said.extend(
            self.steps
                .iter()
                .map(|line| line.to.as_str())
                .chain(self.more_actions.as_deref())
                .chain([IN_APPS, STARTS])
                .map(|can| format!("- {can}")),
        );
        said.join("\n")
    }
}

/// A step of the easy form as a JSON schema, so that a model that is held to
/// one, or only reads it, meets the names it may use.
///
/// Kept to what every service takes: no condition between parts, one level of
/// steps, and a type for everything.
pub fn easy_step_schema(
    catalogue: &ActionCatalogue,
    pickable: &[PickableAction],
    apps: &[AppGuide],
) -> Json {
    let specs: Vec<&ActionSpec> = pickable
        .iter()
        .filter_map(|pick| catalogue.get(&ActionName::from(pick.action.name())))
        .collect();
    let mut names: Vec<&str> = specs.iter().map(|spec| spec.name.as_str()).collect();
    names.extend(apps.iter().flat_map(AppGuide::names));
    let mut parts = Map::new();
    let mut say = |name: &str, schema: Json| {
        parts.entry(name.to_owned()).or_insert(schema);
    };
    say(
        "do",
        json!({ "type": "string", "enum": names,
                "description": "One action, with its inputs beside it." }),
    );
    say(
        "id",
        json!({ "type": "string", "description": "A short name for the step." }),
    );
    for (name, input) in specs.iter().flat_map(|spec| &spec.inputs) {
        say(
            name,
            match input.shape {
                Shape::YesNo => json!({ "type": "boolean" }),
                // A text, or {"blank":"…"}.
                Shape::Text | Shape::Number | Shape::List(_) | Shape::Record(_) => {
                    json!({ "type": ["string", "object"] })
                }
            },
        );
    }
    for (name, schema) in apps.iter().flat_map(AppGuide::parts) {
        say(name, schema);
    }
    let text = |what: &str| json!({ "type": "string", "description": what });
    say(SAY, text("Said to the person in the chat."));
    let steps =
        |what: &str| json!({ "type": "array", "items": { "type": "object" }, "description": what });
    say(
        "ask",
        text("A question for the person. Alone, a no ends the workflow."),
    );
    say("yes", steps("The steps after a yes."));
    say("no", steps("The steps after a no."));
    say(
        "answer",
        json!({ "type": "string", "enum": ["text"],
                "description": "For a why, what or how: they type the answer." }),
    );
    say(
        "choices",
        json!({ "type": "array", "items": { "type": "string" },
                "description": "The answers to pick from." }),
    );
    say("if", text("One earlier result, like {list.count}."));
    say("contains", json!({ "type": "string" }));
    say("equals", json!({ "type": ["string", "number", "boolean"] }));
    say("is_more_than", json!({ "type": "number" }));
    say(
        "is_one_of",
        json!({ "type": "array", "items": { "type": "string" } }),
    );
    say("is_empty", json!({ "type": "boolean" }));
    say("then", steps("The steps when it is so."));
    say("otherwise", steps("The steps when it is not."));
    say("wait", text("A length of time, like 5 minutes."));
    say("stop", text("Ends the workflow and says why."));
    json!({ "type": "object", "properties": parts })
}
