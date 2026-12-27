//! What a connected service can do, as actions a **Do** step can use.
//!
//! A service describes each of its tools in its own form: a name, a title and a JSON
//! schema of what it takes. A workflow keeps plain values and every step of it reads as
//! a sentence. This file is the translation, both ways:
//!
//! - [`connected_action`] makes a tool an [`ActionSpec`]. Whatever a service leaves
//!   unsaid is taken as the strictest case, and its words are cut down to letters that
//!   cannot pass for Sovra's own.
//! - [`arguments_from`] makes what a step was given what the tool is called with.
//! - [`with_connected`] puts the tools of every connected service into a catalogue. One
//!   that a workflow may not use is in it too, closed, with the reason: a workflow that
//!   uses it still reads as a sentence, and says why it cannot run.
//!
//! Nothing here connects to anything. A service's text is data throughout: nothing in
//! it chooses an address, a class or whether a person is asked.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value as Json, json};

use super::builtin::BuiltinAction;
use super::check::looks_like_a_secret_name;
use super::definition::{Shape, Value};
use super::effects::TextRule;
use super::effects::{ActionCatalogue, ActionName, ActionSpec, EffectClass, InputSpec, Phrase};
use super::shown::{on_one_line, shortened};
use crate::mcp::{McpService, McpToolInfo, ToolKind, app_at};

/// What the name of every such action begins with. No action of Sovra's own does.
const BEGINS: &str = "connected.";
/// The field a step gives back: what the service answered, as text.
pub const ANSWER: &str = "answer";
/// The most of an answer that is kept, in bytes. A longer one is cut and says so.
pub const MAX_ANSWER_BYTES: usize = 64 * 1024;
/// The most inputs of one tool a step can give. What a tool needs comes first.
const MAX_INPUTS: usize = 40;
/// How deep a group inside a group is still opened up.
const MAX_GROUPS: usize = 4;
/// How many times one description may point at another inside a schema.
const MAX_POINTERS: usize = 8;
const MAX_TITLE_CHARS: usize = 60;
const MAX_HELP_CHARS: usize = 240;
const MAX_CHOICES: usize = 40;
/// The most text in an app's own form a step can hold, in bytes.
pub(super) const MAX_OWN_FORM_BYTES: usize = 16 * 1024;

/// The action that is `tool` of the service `service`, by their names.
pub fn connected_name(service: &str, tool: &str) -> ActionName {
    ActionName::new(format!("{BEGINS}{service}.{tool}"))
}

/// The service and the tool that `name` stands for, or `None` for an action of Sovra's
/// own.
pub fn connected_tool(name: &ActionName) -> Option<(&str, &str)> {
    let (service, tool) = name.as_str().strip_prefix(BEGINS)?.split_once('.')?;
    (!service.is_empty() && !tool.is_empty()).then_some((service, tool))
}

/// The app `spec` works in and what it does there, as its sentence says them: "Notion" and
/// "Search". Both are in letters that cannot end a sentence. `None` for an action of
/// Sovra's own.
pub fn connected_words(spec: &ActionSpec) -> Option<(&str, &str)> {
    connected_tool(&spec.name)?;
    match spec.sentence.first()? {
        Phrase::Words(words) => words.strip_prefix("in ")?.split_once(": "),
        Phrase::Input(_) | Phrase::WhenGiven { .. } | Phrase::WhenYes { .. } => None,
    }
}

/// Whether a call of `action` only looks: here, in a connected app, or by asking the AI
/// the person chose. It is the one kind of call a trial run carries out. A look at any
/// other place on another computer is not one, because nothing says where that goes.
pub(super) fn only_looks(action: &ActionName, class: EffectClass, leaves_computer: bool) -> bool {
    let known = || {
        connected_tool(action).is_some()
            || BuiltinAction::named(action).is_some_and(BuiltinAction::asks_the_ai)
    };
    class == EffectClass::Reads && (!leaves_computer || known())
}

/// `tool` as an action a step can use. `Err` when a step cannot give it something it
/// cannot do without.
pub fn connected_action(service: &McpService, tool: &McpToolInfo) -> Result<ActionSpec, String> {
    let app = plain_words(&service.name, MAX_TITLE_CHARS);
    let app = if app.is_empty() {
        "a service".to_owned()
    } else {
        app
    };
    let fields = Fields::of(&tool.input_schema);
    if let Some(missing) = fields.missing {
        return Err(format!(
            "it needs {}, which a workflow cannot give",
            super::shown::in_quotes(&missing)
        ));
    }
    let mut sentence = vec![Phrase::Words(format!(
        "in {app}: {}",
        title_of(service, tool)
    ))];
    for field in fields.all.iter().filter(|field| field.required) {
        sentence.push(Phrase::Words(format!(", with {}", field.said())));
        sentence.push(Phrase::Input(field.name.clone()));
    }
    for field in fields.all.iter().filter(|field| !field.required) {
        sentence.push(Phrase::WhenGiven {
            input: field.name.clone(),
            words: format!(", {}", field.said()),
        });
    }
    let kind = ToolKind::of(tool);
    let (touches, class) = match kind {
        ToolKind::Looks => (format!("what is in {app}"), EffectClass::Reads),
        ToolKind::Changes => (format!("things in {app}"), EffectClass::Final),
    };
    Ok(ActionSpec {
        name: connected_name(&service.id, &tool.name),
        sentence,
        touches,
        sends_to: Some(goes_to(service, &app)),
        connection: None,
        inputs: fields
            .all
            .iter()
            .map(|field| (field.name.clone(), field.spec()))
            .collect(),
        output: BTreeMap::from([(ANSWER.to_owned(), Shape::Text)]),
        declared_class: Some(class),
        stricter: Vec::new(),
        undo: None,
    })
}

/// Where a call goes, for the card a person reads: the app alone when Sovra knows the
/// address for its own, and where it really is otherwise. A name is what somebody typed.
fn goes_to(service: &McpService, app: &str) -> String {
    if app_at(&service.address).is_some_and(|known| known.name.eq_ignore_ascii_case(app)) {
        return app.to_owned();
    }
    match crate::mcp::check_service_address(&service.address) {
        Ok(address) => format!("{app}, at {}", on_one_line(&address.host)),
        Err(_) => format!("{app}, a program on this computer that can send things on"),
    }
}

/// `catalogue` with every tool of `services`.
#[must_use]
pub fn with_connected(catalogue: ActionCatalogue, services: &[McpService]) -> ActionCatalogue {
    let mut open = Vec::new();
    let mut closed = Vec::new();
    for service in services {
        for tool in &service.tools {
            let standing = service.standing_in_workflows(&tool.name);
            match (
                connected_action(service, tool),
                standing.why_not(&service.name),
            ) {
                (Ok(spec), None) => open.push(spec),
                (Ok(spec), Some(why)) => closed.push((spec, on_one_line(&why))),
                // A step nobody can fill in is no step, and one that was written when
                // the tool took something else is told so by the checker.
                (Err(_), _) => {}
            }
        }
    }
    catalogue.with(open).with_closed(closed)
}

/// What a service answered as a step gives it back, cut at what is kept.
pub fn connected_result(answer: &str) -> Value {
    let mut kept = answer.trim().to_owned();
    if kept.len() > MAX_ANSWER_BYTES {
        let mut end = MAX_ANSWER_BYTES;
        while !kept.is_char_boundary(end) {
            end -= 1;
        }
        kept.truncate(end);
        kept.push_str("\n[Sovra kept only the first part of this answer.]");
    }
    Value::Record(BTreeMap::from([(ANSWER.to_owned(), Value::Text(kept))]))
}

/// What `tool` is called with when a step gives it `inputs`. `Err` finishes the
/// sentence "It could not be asked: …", and nothing was sent.
pub fn arguments_from(schema: &Json, inputs: &BTreeMap<String, Value>) -> Result<Json, String> {
    let fields = Fields::of(schema);
    let mut whole = Json::Object(Map::new());
    for (name, value) in inputs {
        let quoted = || super::shown::in_quotes(name);
        let field = fields
            .all
            .iter()
            .find(|field| field.name == *name)
            .ok_or_else(|| format!("it takes no {}", quoted()))?;
        let given = field
            .own_form(value)
            .ok_or_else(|| format!("its {} is not what it takes", quoted()))?;
        put(&mut whole, &field.path, given);
    }
    for field in fields.all.iter().filter(|field| field.required) {
        if !inputs.contains_key(&field.name) {
            return Err(format!(
                "its {} is missing",
                super::shown::in_quotes(&field.name)
            ));
        }
    }
    Ok(whole)
}

fn put(whole: &mut Json, path: &[Part], given: Json) {
    let Some((first, rest)) = path.split_first() else {
        *whole = given;
        return;
    };
    match first {
        Part::Named(name) => {
            if !whole.is_object() {
                *whole = Json::Object(Map::new());
            }
            if let Some(parts) = whole.as_object_mut() {
                put(parts.entry(name.clone()).or_insert(Json::Null), rest, given);
            }
        }
        Part::TheOne => {
            if !whole.is_array() {
                *whole = json!([null]);
            }
            if let Some(one) = whole.as_array_mut().and_then(|list| list.first_mut()) {
                put(one, rest, given);
            }
        }
    }
}

/// One step on the way to where a value goes in what a tool is called with.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Named(String),
    /// The only item of a list of groups: a step says one thing.
    TheOne,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Text,
    Number,
    WholeNumber,
    YesNo,
    /// A list of plain text.
    Texts,
    /// Anything else, written as the app itself writes it.
    OwnForm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    /// The name a workflow keeps it under: `query`, `filters.created_by`.
    name: String,
    path: Vec<Part>,
    takes: Takes,
    required: bool,
    help: String,
    choices: Vec<String>,
}

impl Field {
    /// The field's name as words in a sentence: "created by".
    fn said(&self) -> String {
        let words: Vec<String> = self
            .path
            .iter()
            .filter_map(|part| match part {
                Part::Named(name) => Some(as_words(name)),
                Part::TheOne => None,
            })
            .collect();
        shortened(&words.join(" "), MAX_TITLE_CHARS)
    }

    fn spec(&self) -> InputSpec {
        let shape = match self.takes {
            Takes::Text | Takes::OwnForm => Shape::Text,
            Takes::Number | Takes::WholeNumber => Shape::Number,
            Takes::YesNo => Shape::YesNo,
            Takes::Texts => Shape::List(Box::new(Shape::Text)),
        };
        let mut spec = if self.required {
            InputSpec::required(shape)
        } else {
            InputSpec::optional(shape)
        }
        .described(&capitalised(&self.said()), &self.help);
        match self.takes {
            Takes::Text if self.choices.is_empty() => spec = spec.with_several_lines(),
            Takes::OwnForm => spec = spec.with_rule(TextRule::OwnForm).with_several_lines(),
            Takes::Text | Takes::Number | Takes::WholeNumber | Takes::YesNo | Takes::Texts => {}
        }
        spec.choices.clone_from(&self.choices);
        spec
    }

    /// `value` as the tool takes it, or `None` when it cannot.
    fn own_form(&self, value: &Value) -> Option<Json> {
        match (self.takes, value) {
            (Takes::Text, Value::Text(text)) => {
                let fits = self.choices.is_empty() || self.choices.contains(text);
                fits.then(|| json!(text))
            }
            (Takes::Number, Value::Number(number)) => serde_json::from_str(&number.words()).ok(),
            (Takes::WholeNumber, Value::Number(number)) => {
                number.words().parse::<i64>().ok().map(Json::from)
            }
            (Takes::YesNo, Value::YesNo(yes)) => Some(json!(yes)),
            (Takes::Texts, Value::List(items)) => items
                .iter()
                .map(|item| match item {
                    Value::Text(text) => Some(json!(text)),
                    Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_) => None,
                })
                .collect::<Option<Vec<Json>>>()
                .map(Json::Array),
            (Takes::OwnForm, Value::Text(text)) => {
                TextRule::OwnForm.check(text).ok()?;
                serde_json::from_str(text).ok()
            }
            (
                Takes::Text
                | Takes::Number
                | Takes::WholeNumber
                | Takes::YesNo
                | Takes::Texts
                | Takes::OwnForm,
                Value::Text(_)
                | Value::Number(_)
                | Value::YesNo(_)
                | Value::List(_)
                | Value::Record(_),
            ) => None,
        }
    }
}

/// What a tool takes, as one flat list.
#[derive(Debug, Default)]
struct Fields {
    all: Vec<Field>,
    /// Something it cannot do without and a step cannot give.
    missing: Option<String>,
}

impl Fields {
    fn of(schema: &Json) -> Self {
        let mut found = Self::default();
        let mut path = Vec::new();
        found.group(schema, schema, &mut path, true, 0);
        // What it needs first, and otherwise as the service lists them.
        found.all.sort_by_key(|field| !field.required);
        let mut names = BTreeSet::new();
        found.all.retain(|field| names.insert(field.name.clone()));
        if found.all.iter().filter(|field| field.required).count() > MAX_INPUTS {
            found.missing = Some("so many things".to_owned());
        }
        found.all.truncate(MAX_INPUTS);
        found
    }

    fn group(&mut self, whole: &Json, group: &Json, path: &mut Vec<Part>, sure: bool, deep: usize) {
        let Some(parts) = group.get("properties").and_then(Json::as_object) else {
            return;
        };
        let needed: Vec<&str> = group
            .get("required")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .collect();
        for (name, one) in parts {
            let required = sure && needed.contains(&name.as_str());
            // A workflow never holds a key, so what is called one is never given.
            if !is_a_name(name) || looks_like_a_secret_name(name) {
                if required {
                    self.missing.get_or_insert_with(|| name.clone());
                }
                continue;
            }
            path.push(Part::Named(name.clone()));
            self.one(whole, one, path, required, deep);
            path.pop();
        }
    }

    fn one(&mut self, whole: &Json, one: &Json, path: &mut Vec<Part>, required: bool, deep: usize) {
        let said = described(one);
        let one = pointed_at(whole, one);
        let help = if said.is_empty() {
            described(one)
        } else {
            said
        };
        let choices = choices_of(one);
        let opens = deep < MAX_GROUPS;
        let has_parts = |group: &Json| {
            group
                .get("properties")
                .and_then(Json::as_object)
                .is_some_and(|parts| !parts.is_empty())
        };
        let takes = match kind_of(one) {
            Some("string") => Takes::Text,
            Some("number") => Takes::Number,
            Some("integer") => Takes::WholeNumber,
            Some("boolean") => Takes::YesNo,
            Some("array") => {
                let item = pointed_at(whole, one.get("items").unwrap_or(&Json::Null));
                match kind_of(item) {
                    Some("string") => Takes::Texts,
                    Some("object") if opens && has_parts(item) => {
                        path.push(Part::TheOne);
                        self.group(whole, item, path, required, deep + 1);
                        path.pop();
                        return;
                    }
                    _ => Takes::OwnForm,
                }
            }
            Some("object") if opens && has_parts(one) => {
                self.group(whole, one, path, required, deep + 1);
                return;
            }
            _ => Takes::OwnForm,
        };
        let name = path
            .iter()
            .filter_map(|part| match part {
                Part::Named(name) => Some(name.as_str()),
                Part::TheOne => None,
            })
            .collect::<Vec<_>>()
            .join(".");
        let help = match takes {
            Takes::OwnForm if help.is_empty() => "In the app's own form (JSON).".to_owned(),
            Takes::OwnForm => format!("{help} In the app's own form (JSON)."),
            Takes::Text | Takes::Number | Takes::WholeNumber | Takes::YesNo | Takes::Texts => help,
        };
        self.all.push(Field {
            name,
            path: path.clone(),
            takes,
            required,
            help,
            choices: if takes == Takes::Text {
                choices
            } else {
                Vec::new()
            },
        });
    }
}

/// Whether a workflow can keep something under this name and a person can read it.
fn is_a_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

/// What `one` really is: a description can point at another in the same schema, and
/// "this or nothing" is this.
fn pointed_at<'a>(whole: &'a Json, one: &'a Json) -> &'a Json {
    let mut one = one;
    for _ in 0..MAX_POINTERS {
        if let Some(place) = one.get("$ref").and_then(Json::as_str) {
            // Only inside the same schema. Nothing is ever fetched.
            let Some(there) = place
                .strip_prefix('#')
                .and_then(|place| whole.pointer(place))
            else {
                return one;
            };
            one = there;
            continue;
        }
        let either = ["anyOf", "oneOf"]
            .iter()
            .find_map(|either| one.get(either).and_then(Json::as_array));
        let mut real = either
            .into_iter()
            .flatten()
            .filter(|one| kind_of(one) != Some("null"));
        match (real.next(), real.next()) {
            (Some(only), None) => one = only,
            (Some(_) | None, _) => return one,
        }
    }
    one
}

/// The kind of value a description names. "Text or nothing" is text.
fn kind_of(one: &Json) -> Option<&str> {
    match one.get("type") {
        Some(Json::String(kind)) => Some(kind),
        Some(Json::Array(kinds)) => {
            let mut real = kinds
                .iter()
                .filter_map(Json::as_str)
                .filter(|kind| *kind != "null");
            match (real.next(), real.next()) {
                (Some(only), None) => Some(only),
                (Some(_) | None, _) => None,
            }
        }
        _ if one.get("properties").is_some() => Some("object"),
        _ if !choices_of(one).is_empty() => Some("string"),
        _ => None,
    }
}

/// The only texts it takes, when it names them.
fn choices_of(one: &Json) -> Vec<String> {
    let named = one.get("enum").and_then(Json::as_array);
    let only = one.get("const").into_iter();
    let choices: Vec<&Json> = named.into_iter().flatten().chain(only).collect();
    let texts: Vec<String> = choices
        .iter()
        .filter_map(|choice| choice.as_str())
        .map(str::to_owned)
        .collect();
    let plain = |text: &String| on_one_line(text) == *text && text.len() <= 100;
    let all = texts.len() == choices.len() && texts.len() <= MAX_CHOICES;
    if all && texts.iter().all(plain) {
        texts
    } else {
        Vec::new()
    }
}

fn described(one: &Json) -> String {
    let text = one
        .get("description")
        .and_then(Json::as_str)
        .unwrap_or_default();
    shortened(on_one_line(text.trim()).trim(), MAX_HELP_CHARS)
}

/// What the tool is called in a sentence: the title its maker gave, or its name in
/// words without the app's own in front ("notion-search" is "Search").
fn title_of(service: &McpService, tool: &McpToolInfo) -> String {
    let title = plain_words(&tool.title, MAX_TITLE_CHARS);
    if !title.is_empty() {
        return capitalised(&title);
    }
    let words = as_words(&tool.name);
    let app = format!("{} ", service.name.to_lowercase());
    let own = words.strip_prefix(app.as_str()).unwrap_or(&words);
    let own = plain_words(own, MAX_TITLE_CHARS);
    if own.is_empty() {
        "Do something".to_owned()
    } else {
        capitalised(&own)
    }
}

/// `text` with nothing left in it but letters, digits and a few marks inside a word, so
/// that a name somebody else chose cannot end Sovra's sentence and begin one of its own.
fn plain_words(text: &str, most: usize) -> String {
    let kept: String = text
        .chars()
        .map(|letter| match letter {
            letter if letter.is_alphanumeric() => letter,
            '-' | '\'' | '&' | '.' => letter,
            _ => ' ',
        })
        .collect();
    let words: Vec<&str> = kept
        .split_whitespace()
        .map(|word| word.trim_end_matches('.'))
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .collect();
    shortened(&words.join(" "), most)
}

/// `created_by`, `createdBy` and `created-by` as "created by".
fn as_words(name: &str) -> String {
    let mut words = String::new();
    let mut before = ' ';
    for letter in name.chars() {
        if matches!(letter, '_' | '-' | ' ') {
            if !words.ends_with(' ') && !words.is_empty() {
                words.push(' ');
            }
        } else {
            if letter.is_uppercase() && before.is_lowercase() {
                words.push(' ');
            }
            words.extend(letter.to_lowercase());
        }
        before = letter;
    }
    words.trim_end().to_owned()
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

#[cfg(test)]
mod tests;
