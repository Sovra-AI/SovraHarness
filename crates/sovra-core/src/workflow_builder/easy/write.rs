//! Writing a workflow's steps in the easy form.
//!
//! Every step is read back as it is written. One that would not come back
//! exactly as it was, because this form has no words for a part of it, is
//! given in the form Sovra saves, which is read as well. So nothing a person
//! put into a workflow is lost by a helper that reads it and writes it again.

use serde::Serialize;
use serde_json::{Map, Value as Json, json};

use super::apps::as_part;
use super::read::{Known, PATHS, Reader, is_a_fork, name_of_paths, own_answer};
use super::short::short;
use super::words::{braced, length_words, name_of, plain, start_words};
use crate::Timestamp;
use crate::time_zone::LocalZone;
use crate::workflows::{
    ActionCatalogue, ActionName, AskKind, Comparison, Definition, FieldKind, Input, OnExpiry, Step,
    TextRule, Value, WaitFor, When, Who,
};

/// A workflow in the easy form.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EasyWorkflow {
    /// What starts it.
    pub when: Json,
    pub steps: Vec<Json>,
}

impl EasyWorkflow {
    /// Whether it is short enough that a change is asked for as every step it is to
    /// have: a small AI copies what it sees and changes it on the way. That is about
    /// ten steps.
    pub fn is_written_again(&self) -> bool {
        const MOST_BYTES: usize = 2_000;
        !self.steps.is_empty() && serde_json::json!(self).to_string().len() <= MOST_BYTES
    }

    pub fn of(definition: &Definition, catalogue: &ActionCatalogue) -> Self {
        Self {
            when: easy_start(definition.when),
            steps: easy_steps(definition, catalogue)
                .into_iter()
                .map(short)
                .collect(),
        }
    }

    /// Whether there are easy words for every step. One without them is changed only as
    /// Sovra saves it, which has to be looked up.
    pub fn is_easy_throughout(&self) -> bool {
        are_easy(&self.steps)
    }

    /// The step called `id`, wherever it is.
    pub fn step(&self, id: &str) -> Option<&Json> {
        found(&self.steps, id)
    }
}

fn found<'a>(steps: &'a [Json], id: &str) -> Option<&'a Json> {
    steps.iter().find_map(|step| {
        // A step with no easy form has its parts one level further in.
        let inside = step.as_object()?;
        let parts = match inside.values().next() {
            Some(Json::Object(parts)) if inside.len() == 1 => parts,
            Some(_) | None => inside,
        };
        if parts.get("id").and_then(Json::as_str) == Some(id) || is_named_by_its_paths(parts, id) {
            return Some(step);
        }
        ["then", "otherwise", "yes", "no"]
            .iter()
            .find_map(|branch| found(parts.get(*branch)?.as_array()?, id))
    })
}

fn are_easy(steps: &[Json]) -> bool {
    steps.iter().filter_map(Json::as_object).all(|step| {
        let is_saved_form = step.len() == 1 && step.values().all(Json::is_object);
        let inside = ["then", "otherwise", "yes", "no"].iter();
        !is_saved_form
            && inside
                .filter_map(|branch| step.get(*branch)?.as_array())
                .all(|branch| are_easy(branch))
    })
}

/// Whether `id` is the **If** of the question `parts`, which is written as one with it.
fn is_named_by_its_paths(parts: &Map<String, Json>, id: &str) -> bool {
    let is_a_fork = parts.contains_key("yes") || parts.contains_key("no");
    let named = |name: &str| parts.get(name).and_then(Json::as_str);
    is_a_fork
        && named(PATHS).map_or_else(
            || named("id").is_some_and(|asks| name_of_paths(&asks.into()).as_str() == id),
            |paths| paths == id,
        )
}

/// The steps of `definition`, in order.
pub(super) fn easy_steps(definition: &Definition, catalogue: &ActionCatalogue) -> Vec<Json> {
    let empty = Definition::draft(definition.id.clone(), "");
    let mut reader = Reader::new(catalogue, &empty);
    all(&definition.steps, &mut reader, catalogue)
}

/// One step of `definition`, with every step under it.
pub(super) fn easy_step(step: &Step, before: Vec<Known>, catalogue: &ActionCatalogue) -> Json {
    let empty = Definition::draft(String::new().as_str().into(), "");
    let mut reader = Reader::new(catalogue, &empty);
    reader.before = before;
    one(step, &mut reader, catalogue)
}

/// What starts a workflow, in words when there are words for it.
pub(super) fn easy_start(when: When) -> Json {
    let zone = LocalZone::utc();
    start_words(when)
        .map(Json::String)
        .filter(|words| super::words::start(words, Timestamp(0), &zone) == Ok(when))
        .or_else(|| serde_json::to_value(when).ok())
        .unwrap_or(Json::Null)
}

fn all(steps: &[Step], reader: &mut Reader<'_>, catalogue: &ActionCatalogue) -> Vec<Json> {
    let mut written = Vec::with_capacity(steps.len());
    let mut left = steps;
    while let Some((step, rest)) = left.split_first() {
        left = rest;
        let fork = rest
            .split_first()
            .and_then(|(way, after)| Some((fork(step, way, reader, catalogue)?, after)));
        if let Some((fork, after)) = fork {
            written.push(fork);
            left = after;
        } else {
            written.push(one(step, reader, catalogue));
        }
        reader.before.extend(Known::of(step, catalogue));
    }
    written
}

/// A question and the **If** right after it as the one step they are, with what comes after
/// a yes under "yes" and what comes after a no under "no".
pub(super) fn easy_fork(
    asks: &Step,
    way: &Step,
    before: Vec<Known>,
    catalogue: &ActionCatalogue,
) -> Option<Json> {
    let empty = Definition::draft(String::new().as_str().into(), "");
    let mut reader = Reader::new(catalogue, &empty);
    reader.before = before;
    fork(asks, way, &mut reader, catalogue)
}

fn fork(
    asks: &Step,
    way: &Step,
    reader: &mut Reader<'_>,
    catalogue: &ActionCatalogue,
) -> Option<Json> {
    let Step::If(paths) = way else {
        return None;
    };
    if !is_a_fork(asks, way) {
        return None;
    }
    let before = reader.before.clone();
    let mut said = in_words(asks, reader, catalogue)?;
    said.remove("choices");
    if paths.id != name_of_paths(asks.id()) {
        said.insert(PATHS.to_owned(), json!(paths.id));
    }
    reader.before.extend(Known::of(asks, catalogue));
    for (word, steps) in [("yes", &paths.then), ("no", &paths.otherwise)] {
        let kept = reader.before.clone();
        let steps = all(steps, reader, catalogue);
        reader.before = kept;
        if !steps.is_empty() {
            said.insert(word.to_owned(), Json::Array(steps));
        }
    }
    reader.before = before;
    let written = Json::Object(said);
    let mut again = reader.clone();
    again.called.clear();
    let read = again.steps(std::slice::from_ref(&written), &|_| String::new(), 0);
    (again.wrong.is_empty()
        && matches!(read.as_slice(), [one, other] if one == asks && other == way))
    .then_some(written)
}

fn one(step: &Step, reader: &mut Reader<'_>, catalogue: &ActionCatalogue) -> Json {
    let before = reader.before.clone();
    let written = in_words(step, reader, catalogue);
    reader.before = before;
    written
        .map(Json::Object)
        .filter(|written| {
            let mut again = reader.clone();
            again.called.clear();
            again.step(written, "", 0).as_ref() == Some(step) && again.wrong.is_empty()
        })
        .or_else(|| serde_json::to_value(step).ok())
        .unwrap_or(Json::Null)
}

fn value(value: &Value) -> Option<Json> {
    Some(match value {
        Value::Text(text) => json!(plain(text)),
        Value::Number(number) => json!(number.words()),
        Value::YesNo(yes) => json!(yes),
        Value::List(items) => Json::Array(
            items
                .iter()
                .map(|item| match item {
                    Value::Text(text) => Some(json!(text)),
                    Value::Number(number) => Some(json!(number.words())),
                    Value::YesNo(yes) => Some(json!(yes)),
                    Value::List(_) | Value::Record(_) => None,
                })
                .collect::<Option<_>>()?,
        ),
        Value::Record(_) => return None,
    })
}

fn input(given: &Input) -> Option<Json> {
    Some(match given {
        Input::Value(fixed) => value(fixed)?,
        Input::From(from) => json!(format!("{{{}}}", name_of(from))),
        Input::Template(template) => json!(braced(template)),
        Input::Blank { ask } => json!({ "blank": ask }),
    })
}

/// Something in an app's own form, as the list or the group it is when that says all of it.
fn own_form(
    given: &Input,
    action: &ActionName,
    name: &str,
    catalogue: &ActionCatalogue,
) -> Option<Json> {
    let Input::Value(Value::Text(text)) = given else {
        return None;
    };
    let wanted = catalogue.get(action)?.inputs.get(name)?;
    if wanted.rule != Some(TextRule::OwnForm) {
        return None;
    }
    let whole: Option<Json> = serde_json::from_str(text).ok();
    let is_written_so = |whole: &Json| {
        let written = whole.to_string();
        written == *text
    };
    Some(whole.filter(is_written_so).unwrap_or_else(|| json!(text)))
}

/// `step` in the easy form. `None` when there are no words for a part of it.
fn in_words(
    step: &Step,
    reader: &mut Reader<'_>,
    catalogue: &ActionCatalogue,
) -> Option<Map<String, Json>> {
    let mut said = Map::new();
    let mut say = |name: &str, value: Json| {
        said.insert(name.to_owned(), value);
    };
    say("id", json!(step.id()));
    match step {
        Step::Do(step) => {
            let called = reader.apps.short(&step.action);
            say("do", json!(called.unwrap_or(step.action.as_str())));
            for (name, given) in &step.inputs {
                let value = match own_form(given, &step.action, name, catalogue) {
                    Some(whole) => whole,
                    None => input(given)?,
                };
                say(&as_part(&step.action, name), value);
            }
        }
        Step::AskMeFirst(step) => {
            say("ask", json!(braced(&step.question)));
            match &step.answer {
                AskKind::Approval => {}
                AskKind::Choice { options } => say("choices", json!(options)),
                AskKind::Form { fields } if *fields == [own_answer(FieldKind::Text)] => {
                    say("answer", json!("text"));
                }
                AskKind::Form { fields } if *fields == [own_answer(FieldKind::Number)] => {
                    say("answer", json!("number"));
                }
                AskKind::Form { fields } => {
                    let fields: Vec<Json> = fields
                        .iter()
                        .map(|field| {
                            let kind = match field.kind {
                                FieldKind::Text => "text",
                                FieldKind::Number => "number",
                                FieldKind::YesNo => "yes_no",
                            };
                            json!({ "name": field.name, "label": field.label, "kind": kind })
                        })
                        .collect();
                    say("details", Json::Array(fields));
                }
            }
            say("within", json!(length_words(step.expires_after_ms)));
            match &step.on_expiry {
                OnExpiry::Refuse => {}
                OnExpiry::Skip => say("without_answer", json!("go on")),
                OnExpiry::AskSomeoneElse { .. } => return None,
            }
            if step.who != [Who::Me] {
                let who: Vec<&str> = step.who.iter().map(Who::words).collect();
                say("who", json!(who));
            }
        }
        Step::If(step) => {
            say("if", json!(format!("{{{}}}", name_of(&step.left))));
            match &step.test {
                Comparison::Equals { value } => say("equals", input(value)?),
                Comparison::Contains { value } => say("contains", input(value)?),
                Comparison::IsMoreThan { value } => say("is_more_than", input(value)?),
                Comparison::IsEmpty => say("is_empty", json!(true)),
                Comparison::IsOneOf { values } => {
                    let values: Option<Vec<Json>> = values
                        .iter()
                        .map(|one| match one {
                            Value::Text(text) => Some(json!(text)),
                            other => value(other),
                        })
                        .collect();
                    say("is_one_of", Json::Array(values?));
                }
            }
            for (word, branch) in [("then", &step.then), ("otherwise", &step.otherwise)] {
                let before = reader.before.clone();
                let steps = all(branch, reader, catalogue);
                reader.before = before;
                if !steps.is_empty() {
                    say(word, Json::Array(steps));
                }
            }
        }
        Step::Wait(step) => match step.wait {
            WaitFor::Duration { ms } => say("wait", json!(length_words(ms))),
            WaitFor::Until { .. } => return None,
        },
        Step::Stop(step) => say("stop", json!(braced(&step.message))),
    }
    Some(said)
}
