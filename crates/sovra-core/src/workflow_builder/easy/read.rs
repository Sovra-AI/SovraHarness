//! Reading the steps of the easy form into the steps Sovra saves.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{Map, Value as Json, json};

use super::Wrong;
use super::apps::{AppNames, Meant, as_part, from_part, is_taken};
use super::guide::is_an_examples;
use super::orders::put_apart;
use super::places::{Folder, Told};
use super::words::{length, name_of, pieces};
use crate::mcp::app_named;
use crate::workflows::{
    ANSWER, ActionCatalogue, ActionName, ActionSpec, AskKind, AskStep, Comparison, Definition,
    DoStep, EffectClass, FieldKind, FormField, IfStep, Input, InputSpec, MAX_READ_DEPTH, Number,
    OnExpiry, Part, Reference, Shape, Step, StepId, StopStep, Template, TextRule, ToldTheAi, Value,
    WaitFor, WaitStep, Who, YOUR_ANSWER, connected_tool, gives_what_was_read, in_quotes,
};

/// The word each kind of step is written with. Its value is the main thing
/// about the step.
pub(super) const KINDS: [&str; 5] = ["do", "ask", "if", "wait", "stop"];
/// What an **If** can be asked, with other words for the same.
const TESTS: [(&str, &[&str]); 5] = [
    ("contains", &["includes"]),
    ("equals", &["is", "equal_to"]),
    ("is_empty", &["empty"]),
    (
        "is_more_than",
        &["more_than", "greater_than", "is_greater_than"],
    ),
    ("is_one_of", &["one_of"]),
];
/// The answers of a question that goes one way after a yes and another after a no, in
/// this order. The picture of a workflow draws such a question and the **If** right after
/// it as one, so nothing else may stand here.
const YES_AND_NO: [&str; 2] = ["Yes", "No"];
/// The steps after each answer, with other words for the same.
const WAYS: [(&str, &[&str]); 2] = [
    ("yes", &["if_yes", "on_yes", "then"]),
    ("no", &["if_no", "on_no", "otherwise", "else"]),
];
/// The name of the **If** of such a question, where it is not made from the question's.
pub(super) const PATHS: &str = "paths";
/// What a yes and a choice are saved under, and what every question gives back.
const APPROVED: &str = "approved";
const CHOICE: &str = "choice";
const ANSWERED: &str = "answered";
/// What the person's own words are saved under, and what stands beside their box.
const IN_WORDS: (&str, &str) = ("answer", YOUR_ANSWER);
/// How long a question waits when nothing is said about it.
pub(super) const ASKED_FOR_MS: u64 = 3_600_000;
/// What a **Stop** says that was given nothing to say.
const NOTHING_MORE: &str = "There is nothing more to do.";
/// An input that means the same as another one when it is left out: a copy
/// keeps the name of its file.
const SAME_AS: [(&str, &str, &str); 1] = [("files.copy", "name", "file")];
/// What an input says that asks for no choice at all, and so is left out.
const ANYTHING: (&str, &str, [&str; 4]) = ("files.list", "ending", ["*", ".*", "*.*", "."]);
/// Other names a model has for the answer to a question. Not one of them could
/// be anything else a question gives back.
const ANSWERS: [&str; 10] = [
    "answer",
    "response",
    "reply",
    "result",
    "value",
    "choice",
    "approved",
    "approval",
    "confirmed",
    "yes",
];
/// More names a model has for what an app answered, which is all that such a step gives.
const APP_ANSWERS: [&str; 6] = ["text", "results", "output", "content", "found", "pages"];
/// The names a place is given once more inside of itself.
const A_PLACE: [&str; 4] = ["folder", "location", "path", "text"];
/// The action that gives the words in a file, and what it calls them.
const READS_A_FILE: (&str, &str) = ("files.read_text", "text");
/// The action that writes its "text" into the chat.
const SAYS: &str = "chat.say";
/// Where the folders in the examples of the guide are. Nobody's folders are
/// there, so one that turns up in a call was copied from an example.
pub(super) const NOBODYS_HOME: &str = "/home/somebody";
/// The most results a refusal lists.
const MAX_NAMED: usize = 12;

/// What the examples call a step that does `action`: "read" for
/// `files.read_text`.
pub(super) fn short_name(action: &ActionName) -> StepId {
    let name = action.as_str().rsplit('.').next().unwrap_or_default();
    as_name(name.split('_').next().unwrap_or(name))
}

/// Whether Sovra knows what to do without an input the action needs.
pub(super) fn may_be_left_out(action: &ActionName, input: &str) -> bool {
    SAME_AS
        .iter()
        .any(|(name, left_out, _)| action.as_str() == *name && *left_out == input)
}

/// What a step gives back, for the steps after it.
#[derive(Debug, Clone)]
pub(super) struct Known {
    pub(super) id: StepId,
    action: Option<ActionName>,
    gives: Shape,
    /// The folder it looks in, when that is written out.
    folder: Option<String>,
    /// The answers there are to choose from.
    options: Vec<String>,
    /// It came out of a file, a folder or an app, or is made of what did.
    was_read: bool,
}

/// What `steps` give back, one after the other, for the steps after them.
pub(super) fn known<'s>(
    steps: impl IntoIterator<Item = &'s Step>,
    catalogue: &ActionCatalogue,
) -> Vec<Known> {
    let mut all = Vec::new();
    for step in steps {
        all.extend(Known::of(step, catalogue, &all));
    }
    all
}

impl Known {
    /// What `step` gives back, when it gives anything, with `before` it what the steps
    /// before it do.
    fn of(step: &Step, catalogue: &ActionCatalogue, before: &[Self]) -> Option<Self> {
        let (action, gives, folder) = match step {
            Step::Do(step) => (
                Some(step.action.clone()),
                Shape::Record(catalogue.get(&step.action)?.output.clone()),
                match step.inputs.get("folder") {
                    Some(Input::Value(Value::Text(text))) => Some(text.clone()),
                    _ => None,
                },
            ),
            Step::AskMeFirst(step) => (None, step.answer.result_shape(), None),
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => return None,
        };
        let options = match step {
            Step::AskMeFirst(AskStep {
                answer: AskKind::Choice { options },
                ..
            }) => options.clone(),
            Step::AskMeFirst(_) | Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => {
                Vec::new()
            }
        };
        Some(Self {
            id: step.id().clone(),
            action,
            gives,
            folder,
            options,
            was_read: gives_what_was_read(step, |earlier| was_read(before, earlier)),
        })
    }

    /// The one field that is the answer to a question: a yes, a choice or the one thing the
    /// person fills in, or what an app answered when it gives nothing else.
    fn answer(&self) -> Option<&str> {
        let Shape::Record(fields) = &self.gives else {
            return None;
        };
        if self.action.is_some() {
            return (fields.len() == 1 && fields.contains_key(ANSWER)).then_some(ANSWER);
        }
        let mut given = fields.keys().filter(|name| *name != ANSWERED);
        let one = given.next()?;
        given.next().is_none().then_some(one.as_str())
    }
}

/// Whether what the step `id` gives was read, by what is known of the steps so far.
fn was_read(known: &[Known], id: &StepId) -> bool {
    // The last one of a name is the one that counts.
    let named = known.iter().rev().find(|known| known.id == *id);
    named.is_some_and(|known| known.was_read)
}

impl Known {
    /// Whether `name` is another name for the answer to this question.
    fn is_the_answer(&self, name: &str) -> bool {
        let name = alike(name);
        let of_an_app = || self.action.is_some() && APP_ANSWERS.contains(&name.as_str());
        self.answer().is_some() && (ANSWERS.contains(&name.as_str()) || of_an_app())
    }
}

/// Reads steps, one after the other, and keeps what is wrong with them.
#[derive(Debug, Clone)]
pub(super) struct Reader<'a> {
    catalogue: &'a ActionCatalogue,
    /// The short names of what the connected apps can do.
    pub(super) apps: Arc<AppNames>,
    /// The workflow the steps go into.
    now: &'a Definition,
    /// Its name, for a title that was left out.
    title: String,
    /// The names this call gives its steps itself.
    written: BTreeSet<String>,
    /// The names its steps have so far.
    pub(super) called: BTreeSet<StepId>,
    /// What the steps before the one that is read give back.
    pub(super) before: Vec<Known>,
    pub(super) wrong: Vec<Wrong>,
    /// The names of steps that something is wrong with, so they give nothing here.
    not_read: BTreeSet<StepId>,
    /// A start time that was written inside a step.
    pub(super) starts: Vec<Json>,
    /// Where each step stands in the call.
    pub(super) places: BTreeMap<StepId, String>,
    /// What the person told of their folders.
    pub(super) told: Told,
    /// The step that is changed, when it is one that is there.
    pub(super) was: Option<&'a Step>,
    /// The folders that were to come out of the answer to a question: the step, its
    /// input, and the question.
    asked_where: Vec<(StepId, String, StepId)>,
    /// How a question is read that a yes comes after.
    pub(super) ways: Ways,
    /// The steps of the workflow before this call.
    pub(super) there: BTreeSet<StepId>,
    /// The **If** of each question there that has a way for a yes and for a no.
    pub(super) paths: BTreeMap<StepId, StepId>,
}

/// How a question is read when steps are to be done after a yes to it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Ways {
    /// As it is written. An **If** of its own that only asks for the yes once more is
    /// left out, since a no ends the workflow by itself.
    #[default]
    AsWritten,
    /// The person said what comes after a yes or a no, so that **If** is one they meant.
    AskedFor,
    /// A question that only lets the workflow go on is one that a no ends.
    GoAhead,
}

/// The question and the **If** right after it that together go one way after a yes and
/// another after a no.
pub(super) fn is_a_fork(asks: &Step, way: &Step) -> bool {
    let (Step::AskMeFirst(asks), Step::If(way)) = (asks, way) else {
        return false;
    };
    let AskKind::Choice { options } = &asks.answer else {
        return false;
    };
    *options == YES_AND_NO
        && way.left == Reference::new(asks.id.as_str(), [CHOICE])
        && way.test == is_a_yes()
}

/// What such an **If** asks of the answer.
fn is_a_yes() -> Comparison {
    Comparison::Equals {
        value: Input::Value(Value::text(YES_AND_NO[0])),
    }
}

/// What the **If** of the question `asks` is called when nobody named it.
pub(super) fn name_of_paths(asks: &StepId) -> StepId {
    as_name(&format!("{}-paths", asks.as_str()))
}

/// The one box of a question that is answered in the person's own words, or with a
/// number.
pub(super) fn own_answer(kind: FieldKind) -> FormField {
    let (name, label) = IN_WORDS;
    FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind,
    }
}

/// JSON that was sent as a text. A bracket too many at its end changes nothing of what is
/// in it, and neither does one that JSON does not have: qwen3-coder:30b closed a list of
/// steps twice, or with ")]", and sent it so four times over.
pub(super) fn opened(value: &Json) -> Json {
    let Json::String(text) = value else {
        return value.clone();
    };
    if !is_json_as_text(text) {
        return value.clone();
    }
    inner(text)
        .or_else(|| inner(&without_strays(text)))
        .unwrap_or_else(|| value.clone())
}

fn is_json_as_text(text: &str) -> bool {
    text.trim_start().starts_with(['[', '{'])
}

/// `text` without the round brackets and semicolons that stand outside of its quotation
/// marks.
fn without_strays(text: &str) -> String {
    let (mut quoted, mut escaped) = (false, false);
    let is_kept = |letter: &char| {
        let ends = *letter == '"' && !escaped;
        escaped = quoted && *letter == '\\' && !escaped;
        quoted ^= ends;
        quoted || !matches!(letter, '(' | ')' | ';')
    };
    text.chars().filter(is_kept).collect()
}

fn inner(text: &str) -> Option<Json> {
    let mut read = serde_json::Deserializer::from_str(text).into_iter::<Json>();
    let inner = read.next().and_then(Result::ok);
    let rest = text.get(read.byte_offset()..).unwrap_or_default();
    let is_all = rest
        .chars()
        .all(|letter| letter.is_whitespace() || matches!(letter, ']' | '}'));
    inner.filter(|inner| is_all && (inner.is_array() || inner.is_object()))
}

/// One thing where a list of them was meant.
pub(super) fn listed(value: &Json) -> Vec<Json> {
    match opened(value) {
        Json::Null => Vec::new(),
        Json::Array(items) => items,
        one => vec![one],
    }
}

/// A step that says beside itself when it is done, `{"do":…,"if":…,"contains":…}`, as the
/// If it means around that step. `None` when its parts can be read in another way too.
fn with_its_condition(parts: &Map<String, Json>, named: &[&str]) -> Option<Json> {
    let is_a_test = |name: &str| {
        TESTS
            .iter()
            .any(|(word, others)| *word == name || others.contains(&name))
    };
    let is_one = matches!(named, ["do" | "stop", "if"] | ["if", "do" | "stop"]);
    let has_steps = ["then", "otherwise"]
        .iter()
        .any(|branch| parts.contains_key(*branch));
    if !is_one || has_steps || !parts.keys().any(|name| is_a_test(name)) {
        return None;
    }
    let (mut asks, step): (Map<String, Json>, Map<String, Json>) = parts
        .clone()
        .into_iter()
        .partition(|(name, _)| name == "if" || is_a_test(name));
    asks.insert("then".to_owned(), json!([step]));
    Some(Json::Object(asks))
}

/// The number that is all `value` says.
fn as_a_number(value: &Json) -> Option<String> {
    let said = match value {
        Json::Number(number) => number.to_string(),
        Json::String(text) => text.trim().to_owned(),
        Json::Null | Json::Bool(_) | Json::Array(_) | Json::Object(_) => return None,
    };
    let digits = !said.is_empty() && said.chars().all(|letter| letter.is_ascii_digit());
    digits.then_some(said)
}

/// `text` as a name Sovra can use for a step, without looking whether it is
/// taken.
pub(super) fn as_name(text: &str) -> StepId {
    Definition::draft(String::new().as_str().into(), "").new_step_id(text)
}

/// A step in the form Sovra saves.
fn saved(parts: &Map<String, Json>) -> Option<Step> {
    let (_, inside) = parts.iter().next().filter(|_| parts.len() == 1)?;
    inside.get("id")?;
    serde_json::from_value(Json::Object(parts.clone())).ok()
}

/// A step with everything on one level, under the words of the easy form.
fn flat(parts: Map<String, Json>) -> Map<String, Json> {
    let mut parts = parts;
    // One more object around it: {"step":{"do":…}}, {"ask":{"question":…}}.
    if parts.len() == 1
        && let Some((name, Json::Object(inner))) = parts.iter().next()
    {
        let name = if name == "ask_me_first" { "ask" } else { name };
        let mut inner = inner.clone();
        let says = ["action", "do", "question", "ask", "if", "wait", "stop"]
            .iter()
            .any(|word| inner.contains_key(*word));
        if says {
            if name == "ask"
                && !inner.contains_key("ask")
                && let Some(question) = inner.remove("question")
            {
                inner.insert("ask".to_owned(), question);
            }
            parts = inner;
        }
    }
    for (other, word) in [
        ("action", "do"),
        ("ask_me_first", "ask"),
        ("else", "otherwise"),
    ] {
        if !parts.contains_key(word)
            && let Some(value) = parts.remove(other)
        {
            parts.insert(word.to_owned(), value);
        }
    }
    if parts.contains_key("do")
        && let Some(Json::Object(inputs)) = parts.get("inputs").cloned()
        && inputs.keys().all(|name| !parts.contains_key(name))
    {
        parts.remove("inputs");
        parts.extend(inputs);
    }
    // {"do":"ask","question":"…"}: the kind of step where its action goes.
    if let Some(Json::String(kind)) = parts.get("do").cloned()
        && let Some(kind) = KINDS[1..].iter().find(|word| **word == kind)
    {
        parts.remove("do");
        if !parts.contains_key(*kind)
            && let Some(said) = ["question", "message", "text", "for"]
                .iter()
                .find_map(|name| parts.remove(*name))
        {
            parts.insert((*kind).to_owned(), said);
        }
    }
    // {"do":"chat.say","ask":"Is that right?"}: with nothing else to say, it only asks.
    if parts.get("do").and_then(Json::as_str) == Some(SAYS)
        && parts.contains_key("ask")
        && !parts.contains_key("text")
    {
        parts.remove("do");
    }
    parts
}

/// The steps of a list, with an "otherwise" that stands alone put into the "if"
/// right before it, and a "no" into the question.
fn with_its_otherwise(items: &[Json]) -> Vec<Json> {
    let mut read: Vec<Json> = Vec::with_capacity(items.len());
    for item in items {
        let item = opened(item);
        let alone = item
            .as_object()
            .filter(|parts| parts.len() == 1)
            .and_then(|parts| {
                ["otherwise", "else", "no"]
                    .iter()
                    .find_map(|word| parts.get(*word))
            });
        if let Some(steps) = alone
            && let Some(Json::Object(before)) = read.last_mut()
            && let Some(word) = the_other_way(before)
        {
            before.insert(word.to_owned(), steps.clone());
            continue;
        }
        read.push(item);
    }
    read
}

/// The word under which `parts` is still to say what is done otherwise, when it is a step
/// that says only what is done when it is so.
fn the_other_way(parts: &Map<String, Json>) -> Option<&'static str> {
    let has = |word: &str| parts.contains_key(word);
    if ["otherwise", "else", "no"].into_iter().any(has) {
        return None;
    }
    if has("if") {
        return Some("otherwise");
    }
    (has("ask") && ["yes", "then"].into_iter().any(has)).then_some("no")
}

/// A question that says beside itself what comes after a yes and after a no.
#[derive(Debug, Clone)]
pub(super) struct Fork {
    /// The question alone.
    asks: Map<String, Json>,
    yes: Vec<Json>,
    no: Vec<Json>,
    /// The name of the **If** it is saved with.
    paths: Option<Json>,
}

impl Fork {
    /// A question that says nothing of what comes after. `None` for every other step.
    fn alone(item: &Json) -> Option<Self> {
        let Json::Object(parts) = opened(item) else {
            return None;
        };
        if saved(&parts).is_some() {
            return None;
        }
        let asks = flat(parts);
        let kinds = KINDS.iter().filter(|kind| asks.contains_key(**kind));
        (asks.contains_key("ask") && kinds.count() == 1).then(|| Self {
            asks,
            yes: Vec::new(),
            no: Vec::new(),
            paths: None,
        })
    }

    /// `None` for every step that is no question with a way for a yes or a no.
    pub(super) fn of(item: &Json) -> Option<Self> {
        let mut asks = Self::alone(item)?.asks;
        let [yes, no] = WAYS.map(|(word, others)| {
            let named = asks
                .keys()
                .find(|name| {
                    let name = name.to_lowercase();
                    name == word || others.contains(&name.as_str())
                })
                .cloned()?;
            asks.remove(&named)
        });
        if yes.is_none() && no.is_none() {
            return None;
        }
        let steps = |way: Option<Json>| way.as_ref().map(listed).unwrap_or_default();
        let paths = asks.remove(PATHS);
        Some(Self {
            asks,
            yes: steps(yes),
            no: steps(no),
            paths,
        })
    }

    pub(super) const fn has_a_no(&self) -> bool {
        !self.no.is_empty()
    }

    fn written(self) -> Json {
        let mut parts = self.asks;
        for ((word, _), steps) in WAYS.iter().zip([self.yes, self.no]) {
            if !steps.is_empty() {
                parts.insert((*word).to_owned(), Json::Array(steps));
            }
        }
        if let Some(paths) = self.paths {
            parts.insert(PATHS.to_owned(), paths);
        }
        Json::Object(parts)
    }
}

/// Whether every one of these steps only ends the workflow, which a no does by itself.
fn only_end_it(steps: &[Json]) -> bool {
    steps.iter().all(ends_it)
}

fn ends_it(step: &Json) -> bool {
    opened(step).get("stop").is_some()
}

/// Whether an **If** only asks for the yes of the question right before it. A no ends
/// the workflow by itself, so what is under such an **If** simply comes next, and what
/// is under its "otherwise" never comes. One with a name of its own may be in the
/// workflow already and is left as it is.
fn goes_on_after(before: Option<&Step>, asks: &IfStep, item: &Json) -> bool {
    let Some(Step::AskMeFirst(question)) = before else {
        return false;
    };
    question.answer == AskKind::Approval
        && asks.left == Reference::new(question.id.as_str(), ["approved"])
        && asks.test
            == Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            }
        && opened(item).get("id").is_none()
        && !asks.then.is_empty()
        && asks
            .otherwise
            .iter()
            .all(|step| matches!(step, Step::Stop(_)))
}

/// Whether `item` is an **If** that ends the workflow after a no, where `yes`, the
/// **If** before it, asked the same thing for the yes and was left out
/// ([`goes_on_after`]). A no has ended the workflow by then.
fn never_comes(yes: &Json, item: &Json) -> bool {
    let (yes, item) = (opened(yes), opened(item));
    let is_no = |value: &Json| match value {
        Json::Bool(yes) => !yes,
        Json::String(text) => fixed(&Shape::YesNo, text) == Some(Value::YesNo(false)),
        Json::Null | Json::Number(_) | Json::Array(_) | Json::Object(_) => false,
    };
    yes.get("if").is_some_and(Json::is_string)
        && yes.get("if") == item.get("if")
        && ["contains", "equals"]
            .iter()
            .any(|test| item.get(*test).is_some_and(is_no))
        && ["id", "otherwise", "else"]
            .iter()
            .all(|part| item.get(*part).is_none())
        && item.get("then").map(listed).is_some_and(|then| {
            !then.is_empty() && then.iter().all(|step| opened(step).get("stop").is_some())
        })
}

/// Whether nothing was written where something is looked for.
fn says_nothing(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::String(text) => text.trim().is_empty(),
        Json::Bool(_) | Json::Number(_) | Json::Array(_) | Json::Object(_) => false,
    }
}

/// Whether a value says yes to a question: also "correct", after "Is this correct?".
fn is_yes(value: &Json) -> bool {
    match value {
        Json::Bool(yes) => *yes,
        Json::String(text) => {
            ["yes", "true", "correct", "right"].contains(&text.trim().to_lowercase().as_str())
        }
        Json::Null | Json::Number(_) | Json::Array(_) | Json::Object(_) => false,
    }
}

/// The words of a value, for a sentence.
fn shown(value: &Json) -> String {
    let words = match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    };
    in_quotes(&words.chars().take(80).collect::<String>())
}

/// A name in the one way names are compared: `Files_List` and `files.list`.
fn alike(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|letter| letter.to_ascii_lowercase())
        .collect()
}

/// The one of `names` that `name` is, whatever its capitals and marks.
fn the_one<'n>(name: &str, names: impl Iterator<Item = &'n str>) -> Option<&'n str> {
    let wanted = alike(name);
    let mut found = names.filter(|other| alike(other) == wanted);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// A folder and the file in it, when `text` is the full location of a file.
fn folder_and_file(text: &str) -> Option<(&str, &str)> {
    let at = text.rfind(['/', '\\'])?;
    let (folder, file) = (&text[..at], &text[at + 1..]);
    (TextRule::FolderLocation.check(folder).is_ok() && TextRule::FileName.check(file).is_ok())
        .then_some((folder, file))
}

/// The words of a text that holds no earlier result.
fn only_words(text: &Template) -> Option<String> {
    let words: Option<String> = text
        .0
        .iter()
        .map(|part| match part {
            Part::Text(words) => Some(words.as_str()),
            Part::From(_) => None,
        })
        .collect();
    words.filter(|words| !words.trim().is_empty())
}

/// A question that asks for one input.
fn blank_for(name: &str, spec: &InputSpec) -> Json {
    let ask = match (spec.rule, spec.label.as_str()) {
        (_, "") => format!("What is the {name}?"),
        (Some(TextRule::FolderLocation), "Folder") => "Which folder?".to_owned(),
        (_, label) => format!("{label}?"),
    };
    json!({ "blank": ask })
}

impl<'a> Reader<'a> {
    pub(super) fn new(catalogue: &'a ActionCatalogue, now: &'a Definition) -> Self {
        Self {
            catalogue,
            apps: Arc::new(AppNames::of(catalogue)),
            now,
            title: now.title.clone(),
            written: BTreeSet::new(),
            called: BTreeSet::new(),
            before: Vec::new(),
            wrong: Vec::new(),
            not_read: BTreeSet::new(),
            starts: Vec::new(),
            places: BTreeMap::new(),
            told: Told::default(),
            was: None,
            asked_where: Vec::new(),
            ways: Ways::default(),
            there: BTreeSet::new(),
            paths: BTreeMap::new(),
        }
    }

    /// Remembers what `step` gives back, for the steps after it.
    pub(super) fn knows(&mut self, step: &Step) {
        let known = Known::of(step, self.catalogue, &self.before);
        self.before.extend(known);
    }

    /// What is wrong at one place, in words that finish its sentence.
    fn no(&mut self, at: &str, why: impl Into<String>, write: Option<Json>) {
        self.wrong.push(Wrong {
            at: at.to_owned(),
            why: why.into(),
            write,
        });
    }

    /// Reads a list of steps. `at` names the place of the one with this
    /// number.
    pub(super) fn steps(
        &mut self,
        items: &[Json],
        at: &dyn Fn(usize) -> String,
        depth: usize,
    ) -> Vec<Step> {
        let items = with_its_otherwise(items);
        for item in &items {
            for name in ["id", PATHS] {
                if let Some(id) = item.get(name).and_then(Json::as_str) {
                    self.written.insert(as_name(id).as_str().to_owned());
                }
            }
        }
        let mut read = Vec::new();
        // The If that was left out just before, because it only asked for a yes.
        let mut yes = None;
        // How many steps are read already, with the question before them.
        let mut taken = 0;
        for (index, item) in items.iter().enumerate() {
            if taken > 0 {
                taken -= 1;
                continue;
            }
            if yes.take().is_some_and(|yes| never_comes(yes, item)) {
                continue;
            }
            let mistakes = self.wrong.len();
            let place = at(index + 1);
            let together = self.together(&items[index..], &place, depth);
            let fork = together.map_or_else(
                || Fork::of(item),
                |(fork, further)| {
                    taken = further;
                    Some(fork)
                },
            );
            let steps = match fork {
                Some(fork) => {
                    let is_last = index + taken + 1 == items.len();
                    self.fork(fork, &place, depth, is_last)
                }
                None => self.step(item, &place, depth).into_iter().collect(),
            };
            if steps.is_empty() {
                if let Some(id) = item.get("id").and_then(Json::as_str)
                    && self.wrong.len() > mistakes
                {
                    self.not_read.insert(as_name(id));
                }
                continue;
            }
            let steps = match <[Step; 1]>::try_from(steps) {
                Ok([Step::If(asks)]) if goes_on_after(read.last(), &asks, item) => {
                    yes = Some(item);
                    asks.then
                }
                Ok([step]) => vec![step],
                Err(steps) => steps,
            };
            for step in steps {
                self.knows(&step);
                read.push(step);
            }
        }
        self.ask_on_the_blank(&mut read);
        read
    }

    /// The question that `items` begin with and what is done after its yes and its no, when
    /// the next steps are **If** steps that ask for them, with how many those are. `None`
    /// when a no does nothing but end the workflow, unless the person said what comes
    /// after an answer.
    ///
    /// Only what those steps look at is read here, and not what is in them.
    fn together(&self, items: &[Json], at: &str, depth: usize) -> Option<(Fork, usize)> {
        let opens = |item: &Json| {
            let parts = flat(opened(item).as_object()?.clone());
            parts.contains_key("if").then_some(parts)
        };
        let (first, next) = items.split_first()?;
        // Most steps are no question before an If.
        next.first().and_then(opens)?;
        let one = Fork::of(first);
        let is_one = one.is_some();
        let mut fork = one.or_else(|| Fork::alone(first))?;
        let mut trial = self.clone();
        let question = trial.step(&Json::Object(fork.asks.clone()), at, depth)?;
        let is_yes_or_no =
            matches!(&question, Step::AskMeFirst(asks) if asks.answer == AskKind::Approval);
        if !is_yes_or_no {
            return None;
        }
        trial.knows(&question);
        let approved = Reference::new(question.id().as_str(), [APPROVED]);
        // What an If asks of the answer.
        let asks = |parts: &Map<String, Json>| {
            let mut parts = parts.clone();
            parts.retain(|name, _| !["then", "otherwise", "id"].contains(&name.as_str()));
            parts.insert("then".to_owned(), json!([{ "stop": NOTHING_MORE }]));
            let Step::If(way) = trial.clone().step(&Json::Object(parts), at, depth)? else {
                return None;
            };
            (way.left == approved).then_some(way.test)
        };
        // Whether it asks for the yes, or for the no.
        let asks_for = |parts: &Map<String, Json>| match asks(parts) {
            Some(Comparison::Equals {
                value: Input::Value(Value::YesNo(yes)),
            }) => Some(yes),
            _ => None,
        };
        // Without an answer the workflow ends at the question, so one that looks whether
        // there is none is as good as the If in its "otherwise".
        let look_at = |item: &Json| {
            let look = opens(item)?;
            let otherwise = look.get("otherwise").map(listed).unwrap_or_default();
            let [inner] = otherwise.as_slice() else {
                return Some(look);
            };
            let is_one = matches!(asks(&look), Some(Comparison::IsEmpty));
            Some(is_one.then(|| opens(inner)).flatten().unwrap_or(look))
        };
        let mut taken = 0;
        // One for the yes, and perhaps another for the no.
        while taken < 2
            && let Some(mut look) = next.get(taken).and_then(look_at)
            && let Some(for_yes) = asks_for(&look)
        {
            let steps = |word: &str| look.get(word).map(listed).unwrap_or_default();
            let (mut yes, mut no) = (steps("then"), steps("otherwise"));
            if !for_yes {
                std::mem::swap(&mut yes, &mut no);
            }
            let is_said = |now: &[Json], more: &[Json]| !now.is_empty() && !more.is_empty();
            if is_said(&fork.yes, &yes) || is_said(&fork.no, &no) {
                break;
            }
            if let Some(name) = look.remove("id") {
                // One that has a name may be in the workflow already, as it is.
                let is_there = name
                    .as_str()
                    .is_some_and(|name| self.there.contains(&as_name(name)));
                if is_there || self.ways != Ways::AskedFor {
                    break;
                }
                fork.paths.get_or_insert(name);
            }
            fork.yes.append(&mut yes);
            fork.no.append(&mut no);
            taken += 1;
        }
        let goes_on = !is_one && !fork.yes.is_empty() && only_end_it(&fork.no);
        if taken == 0 || (goes_on && self.ways != Ways::AskedFor) {
            return None;
        }
        // What comes after a no that ends it is what comes after the yes.
        if fork.yes.is_empty() && fork.no.last().is_some_and(ends_it) {
            fork.yes = next[taken..].to_vec();
            taken = next.len();
        }
        fork.asks.insert("id".to_owned(), json!(question.id()));
        Some((fork, taken))
    }

    /// Reads a question that has a way for a yes and one for a no, as the two steps it is
    /// saved as. None when something is wrong with it. `is_last` is whether nothing comes
    /// after it.
    pub(super) fn fork(&mut self, fork: Fork, at: &str, depth: usize, is_last: bool) -> Vec<Step> {
        let mistakes = self.wrong.len();
        let Some(asked) = self.step(&Json::Object(fork.asks.clone()), at, depth) else {
            // What is wrong is told with the whole step to copy.
            for wrong in &mut self.wrong[mistakes..] {
                if let Some(Json::Object(asks)) = &wrong.write
                    && asks.contains_key("ask")
                {
                    let asks = asks.clone();
                    wrong.write = Some(
                        Fork {
                            asks,
                            ..fork.clone()
                        }
                        .written(),
                    );
                }
            }
            return Vec::new();
        };
        let Step::AskMeFirst(mut asks) = asked else {
            return vec![asked];
        };
        if fork.yes.is_empty() && fork.no.is_empty() {
            return vec![Step::AskMeFirst(asks)];
        }
        // An answer in own words leads one way only: what is done once it is there.
        let leads_on = matches!(asks.answer, AskKind::Form { .. })
            && fork.no.is_empty()
            && fork.paths.is_none();
        if asks.answer != AskKind::Approval && !leads_on {
            let mut parts = fork.asks;
            for part in ["choices", "details", "answer"] {
                parts.remove(part);
            }
            let write = Fork {
                asks: parts,
                ..fork
            }
            .written();
            self.no(
                at,
                "has steps for a yes and a no, and is not answered with yes or no. Leave the \
                 other answers out, or ask with them and look at the answer with an \"if\".",
                Some(write),
            );
            return Vec::new();
        }
        let goes_on = leads_on || self.ways == Ways::GoAhead && is_last && only_end_it(&fork.no);
        if !leads_on && (!goes_on || fork.yes.is_empty()) {
            asks.answer = AskKind::Choice {
                options: YES_AND_NO.map(str::to_owned).to_vec(),
            };
        }
        let asks = Step::AskMeFirst(asks);
        let kept = self.before.clone();
        self.knows(&asks);
        let mut way = |word: &str, items: &[Json]| {
            let kept = self.before.clone();
            let place = |number: usize| format!("Step {number} under \"{word}\" of {}", lower(at));
            let steps = self.steps(items, &place, depth + 1);
            self.before = kept;
            steps
        };
        let (then, otherwise) = (way("yes", &fork.yes), way("no", &fork.no));
        self.before = kept;
        if self.wrong.len() > mistakes {
            return Vec::new();
        }
        if goes_on && !then.is_empty() {
            return std::iter::once(asks).chain(then).collect();
        }
        let Some(id) = self.name_of_the_paths(asks.id(), fork.paths.as_ref(), at) else {
            return Vec::new();
        };
        let way = Step::If(IfStep {
            id,
            left: Reference::new(asks.id().as_str(), [CHOICE]),
            test: is_a_yes(),
            then,
            otherwise,
        });
        vec![asks, way]
    }

    /// What the **If** of the question `asks` is called: as it is written, as it is in the
    /// workflow, or after the question.
    fn name_of_the_paths(
        &mut self,
        asks: &StepId,
        given: Option<&Json>,
        at: &str,
    ) -> Option<StepId> {
        if let Some(given) = given.and_then(Json::as_str) {
            let id = as_name(given);
            return self.takes(id.clone(), at, None).then_some(id);
        }
        let is = self.paths.get(asks).cloned();
        let id = is
            .filter(|id| self.is_free(id))
            .or_else(|| self.free_name(&name_of_paths(asks)))?;
        self.called.insert(id.clone());
        self.places.insert(id.clone(), at.to_owned());
        Some(id)
    }

    fn is_free(&self, id: &StepId) -> bool {
        !self.called.contains(id)
            && !self.written.contains(id.as_str())
            && self.now.find(id).is_none()
    }

    /// `base`, or with a number after it when that is taken.
    fn free_name(&self, base: &StepId) -> Option<StepId> {
        std::iter::once(base.clone())
            // More than a workflow can have steps.
            .chain((2..1_000).map(|count| StepId::new(format!("{}-{count}", base.as_str()))))
            .find(|id| self.is_free(id))
    }

    /// A question that was only there to be told a folder becomes the words of the blank
    /// the folder is. A workflow is given its folders once, by the person who has them,
    /// and is not asked for them at every run.
    fn ask_on_the_blank(&mut self, read: &mut Vec<Step>) {
        for (step, input, question) in std::mem::take(&mut self.asked_where) {
            let Some(words) = read.iter().find_map(|asks| match asks {
                Step::AskMeFirst(asks) if asks.id == question => only_words(&asks.question),
                _ => None,
            }) else {
                continue;
            };
            let mut all = Definition::draft(String::new().as_str().into(), "");
            all.steps.clone_from(read);
            if all.uses_result_of(&question) {
                continue;
            }
            if let Some(Step::Do(does)) = read.iter_mut().find(|other| *other.id() == step) {
                does.inputs.insert(input, Input::Blank { ask: words });
                read.retain(|other| *other.id() != question);
                self.before.retain(|known| known.id != question);
            }
        }
    }

    /// The text the step has for `input` in the workflow as it is.
    fn text_now(&self, step: &StepId, action: &ActionSpec, input: &str) -> Option<&'a str> {
        match self.was.or_else(|| self.now.find(step))? {
            Step::Do(now) if now.action == action.name => match now.inputs.get(input)? {
                Input::Value(Value::Text(text)) => Some(text),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether `given` is what an example has for `input`, and nobody asked for it.
    fn is_only_the_examples(
        &self,
        step: &StepId,
        action: &ActionSpec,
        input: &str,
        given: &Json,
    ) -> bool {
        given.as_str().is_some_and(|given| {
            is_an_examples(&action.name, input, given)
                && self.told.never_said(given)
                && self.text_now(step, action, input) != Some(given)
        })
    }

    /// The folder that is meant by what a step was given for `input`, which names none.
    fn folder(
        &mut self,
        step: &StepId,
        action: &ActionSpec,
        input: &str,
        given: Option<&Json>,
    ) -> Option<Input> {
        let now = self.text_now(step, action, input);
        let given = given.and_then(Json::as_str);
        // "{ask}": the folder was to be the answer to a question.
        let inside = given.and_then(|text| text.trim().strip_prefix('{')?.strip_suffix('}'));
        let from = inside
            .and_then(|inside| inside.split('.').next())
            .map(as_name);
        let mut before = self.before.iter().rev();
        let gives = before.find(|known| Some(&known.id) == from.as_ref());
        // What another step gives, or a choice the author wrote, is not the same question.
        if gives.is_some_and(|known| known.action.is_some() || known.answer() == Some("choice")) {
            return None;
        }
        match self.told.folder(given, now) {
            Folder::LookAgain => None,
            Folder::Is(place) => Some(Input::Value(Value::text(place))),
            Folder::Blank(ask) => {
                if let Some(from) = from {
                    self.asked_where
                        .push((step.clone(), input.to_owned(), from));
                }
                Some(Input::Blank { ask })
            }
        }
    }

    /// Reads one step. `None` when something is wrong with it, which is then
    /// kept, or when it was only a start time.
    pub(super) fn step(&mut self, item: &Json, at: &str, depth: usize) -> Option<Step> {
        let Json::Object(parts) = opened(item) else {
            // Shown a step to write, a small AI only sent the same text again.
            if item.as_str().is_some_and(is_json_as_text) {
                self.no(
                    at,
                    "is a text whose brackets do not close as they open. Send \"steps\" as a \
                     list, with no quotation marks around it.",
                    None,
                );
                return None;
            }
            self.no(
                at,
                format!("is {}, and a step is a group of named parts.", shown(item)),
                Some(json!({ "do": "chat.say", "text": "Good morning." })),
            );
            return None;
        };
        if depth > MAX_READ_DEPTH {
            self.no(at, "sits inside too many \"if\" steps.", None);
            return None;
        }
        if let Some(step) = saved(&parts) {
            return self.takes(step.id().clone(), at, None).then_some(step);
        }
        let mut parts = flat(self.with_its_own_names(parts));
        let is_an_input = parts
            .get("do")
            .and_then(Json::as_str)
            .and_then(|action| self.action(action))
            .is_some_and(|spec| spec.inputs.contains_key("when"));
        if !is_an_input && let Some(when) = parts.remove("when") {
            self.starts.push(when);
            if parts.is_empty() {
                return None;
            }
        }
        let named: Vec<&str> = KINDS
            .into_iter()
            .filter(|kind| parts.contains_key(*kind))
            .collect();
        if let Some(asks) = with_its_condition(&parts, &named) {
            return self.step(&asks, at, depth);
        }
        let kind = match named.as_slice() {
            [kind] => *kind,
            [] => {
                self.no(
                    at,
                    "does not say what to do: it has no \"do\", \"ask\", \"if\", \"wait\" or \
                     \"stop\".",
                    None,
                );
                return None;
            }
            many => {
                let apart: Vec<Json> = many
                    .iter()
                    .map(|kind| {
                        let mut one = Map::new();
                        for (name, value) in &parts {
                            let other = many.contains(&name.as_str()) && name != kind;
                            if name == kind || (*kind == "do" && !other) {
                                one.insert(name.clone(), value.clone());
                            }
                        }
                        Json::Object(one)
                    })
                    .collect();
                self.no(
                    at,
                    format!(
                        "does {} things at once. Write one step for each.",
                        many.len()
                    ),
                    Some(Json::Array(apart)),
                );
                return None;
            }
        };
        let id = self.name_for(kind, &mut parts, at)?;
        match kind {
            "do" => self.do_step(id, &parts, at),
            "ask" => self.ask_step(id, &parts, at),
            "if" => self.if_step(id, &parts, at, depth),
            "wait" => self.wait_step(id, &parts, at),
            _ => self.stop_step(id, &parts, at),
        }
    }

    /// Takes the name a step was given, or finds one.
    fn name_for(&mut self, kind: &str, parts: &mut Map<String, Json>, at: &str) -> Option<StepId> {
        let given = match parts.remove("id") {
            None | Some(Json::Null) => None,
            Some(Json::String(id)) if id.trim().is_empty() => None,
            Some(Json::String(id)) => Some(as_name(&id)),
            Some(Json::Number(id)) => Some(as_name(&format!("step-{id}"))),
            Some(other) => {
                self.no(
                    at,
                    format!("has {} for its \"id\". Leave the id out.", shown(&other)),
                    None,
                );
                return None;
            }
        };
        if let Some(id) = given {
            return self.takes(id.clone(), at, Some(parts)).then_some(id);
        }
        // "files.list" is called "list".
        let hint = match kind {
            "do" => parts
                .get("do")
                .and_then(Json::as_str)
                .and_then(|named| self.action(named))
                .and_then(|spec| {
                    let does = self.apps.does(&spec.name);
                    does.or_else(|| spec.name.as_str().rsplit('.').next())
                })
                .unwrap_or("step"),
            "if" => "check",
            other => other,
        };
        let id = self.free_name(&as_name(hint))?;
        self.called.insert(id.clone());
        self.places.insert(id.clone(), at.to_owned());
        Some(id)
    }

    /// Whether a step may have this name. `parts` is the step without its name.
    fn takes(&mut self, id: StepId, at: &str, parts: Option<&Map<String, Json>>) -> bool {
        if self.now.find(&id).is_some() {
            let mut change = parts.cloned().unwrap_or_default();
            change.insert("change".to_owned(), json!(id));
            self.no(
                at,
                format!(
                    "is called {}, and a step of that name is already in the workflow. To \
                     change that step, send this in \"edits\" instead.",
                    in_quotes(id.as_str())
                ),
                Some(Json::Object(change)),
            );
            return false;
        }
        if !self.called.insert(id.clone()) {
            self.no(
                at,
                format!(
                    "has the same \"id\" as a step before it: {}. Give each its own, or leave \
                     the ids out.",
                    in_quotes(id.as_str())
                ),
                None,
            );
            return false;
        }
        self.places.insert(id, at.to_owned());
        true
    }

    // -----------------------------------------------------------------------
    // Earlier results
    // -----------------------------------------------------------------------

    /// What can be used here, as it is written.
    pub(super) fn usable(&self) -> Vec<String> {
        let mut found = Vec::new();
        for known in &self.before {
            let Shape::Record(fields) = &known.gives else {
                continue;
            };
            for (field, shape) in fields {
                if shape.is_plain() && field != "answered" {
                    found.push(format!("{{{}.{field}}}", known.id.as_str()));
                }
            }
        }
        found.truncate(MAX_NAMED);
        found
    }

    /// The result a pair of braces names.
    pub(super) fn result(&self, inside: &str) -> Result<Reference, String> {
        self.found(inside).ok_or_else(|| {
            if let Some(apart) = self.worked_out(inside) {
                return format!(
                    "has {{{inside}}}, and Sovra works nothing out in a text. Name each result by \
                     itself, like \"{apart}\"."
                );
            }
            let usable = self.usable();
            let what = if inside.is_empty() {
                "has {} with nothing in it".to_owned()
            } else {
                format!("has {{{inside}}}, which names nothing that comes before this step")
            };
            if usable.is_empty() {
                format!(
                    "{what}. No step before it gives anything back. Write {{{{ for a plain \
                     brace."
                )
            } else {
                let what = format!("{what}. It can use {}.", usable.join(", "));
                match self.gives(inside) {
                    Some((action, field)) => format!("{what} {action} gives a {field}."),
                    None => what,
                }
            }
        })
    }

    /// The results that a sum or the like in braces is made of, each in its own.
    fn worked_out(&self, inside: &str) -> Option<String> {
        let parts: Vec<&str> = inside.split(['+', '-', '*', '/']).map(str::trim).collect();
        let named = parts.iter().all(|part| self.found(part).is_some());
        (parts.len() > 1 && named).then(|| {
            let apart: Vec<String> = parts.iter().map(|part| format!("{{{part}}}")).collect();
            apart.join(" and ")
        })
    }

    /// The one action that gives what the last word in the braces names, when
    /// no step before this one does it.
    fn gives<'s>(&'s self, inside: &'s str) -> Option<(&'s str, &'s str)> {
        let field = inside.rsplit('.').next()?.trim();
        let mut giving = self
            .catalogue
            .pickable()
            .filter(|spec| spec.class() == EffectClass::Reads && spec.output.contains_key(field));
        let spec = giving.next().filter(|_| giving.next().is_none())?;
        let there = self
            .before
            .iter()
            .any(|known| known.action.as_ref() == Some(&spec.name));
        (!there).then_some((self.said(&spec.name), field))
    }

    /// `action` as a step names it.
    fn said<'s>(&'s self, action: &'s ActionName) -> &'s str {
        self.apps.short(action).unwrap_or(action.as_str())
    }

    fn shape_of(&self, from: &Reference) -> Option<&Shape> {
        let mut before = self.before.iter().rev();
        before
            .find(|known| known.id == from.step)?
            .gives
            .at(&from.field)
    }

    fn found(&self, inside: &str) -> Option<Reference> {
        let names: Vec<&str> = inside.split('.').map(str::trim).collect();
        let (first, rest) = names.split_first()?;
        let field = |known: &Known, path: &[&str]| -> Option<Reference> {
            let path: Vec<String> = match path {
                // The answer to a question, by the name of the question.
                [] => vec![known.answer()?.to_owned()],
                [name] if known.is_the_answer(name) => vec![known.answer()?.to_owned()],
                path => path.iter().map(|name| (*name).to_owned()).collect(),
            };
            known.gives.at(&path)?;
            Some(Reference {
                step: known.id.clone(),
                field: path,
            })
        };
        // The last one of a name is the one that is meant.
        let id = as_name(first);
        if let Some(known) = self.before.iter().rev().find(|known| known.id == id) {
            return field(known, rest);
        }
        // {files.list.count}: the action, when only one step does it.
        if let [second, rest @ ..] = rest {
            let named = format!("{first}.{second}");
            let action = match self.apps.meant(&named) {
                Meant::One(action) => action.clone(),
                Meant::Several(_) | Meant::Nothing => ActionName::new(named),
            };
            let mut by_action = self
                .before
                .iter()
                .filter(|known| known.action.as_ref() == Some(&action));
            if let (Some(known), None) = (by_action.next(), by_action.next()) {
                return field(known, rest);
            }
        }
        // {count}: when only one step gives a count.
        if rest.is_empty() {
            let mut gives = self
                .before
                .iter()
                .filter_map(|known| field(known, &[*first]));
            if let (Some(from), None) = (gives.next(), gives.next()) {
                return Some(from);
            }
        }
        None
    }

    fn text(&self, text: &str) -> Result<Template, String> {
        pieces(text, &|inside| self.result(inside))
    }

    // -----------------------------------------------------------------------
    // One value
    // -----------------------------------------------------------------------

    /// What an input is given. `None` is nothing at all.
    pub(super) fn give(&self, spec: &InputSpec, value: &Json) -> Result<Option<Input>, String> {
        let shape = &spec.shape;
        if spec.rule == Some(TextRule::OwnForm) {
            return in_its_own_form(value);
        }
        match opened(value) {
            Json::Null => Ok(None),
            Json::Object(parts) => match in_itself(spec, &parts) {
                Some(place) => self.given_as_text(spec, place).map(Some),
                None => self.given_as_parts(&parts).map(Some),
            },
            Json::Bool(yes) if *shape == Shape::YesNo => Ok(Some(Input::Value(Value::YesNo(yes)))),
            Json::Number(number) if *shape == Shape::Text => {
                Ok(Some(Input::Value(Value::text(number.to_string()))))
            }
            Json::Number(number) if *shape == Shape::Number => fixed(shape, &number.to_string())
                .map(|value| Some(Input::Value(value)))
                .ok_or_else(|| "is a number Sovra cannot read.".to_owned()),
            Json::Array(items) if matches!(shape, Shape::List(_)) => {
                let Shape::List(of) = shape else {
                    return Ok(None);
                };
                items
                    .iter()
                    .map(|item| match item {
                        Json::String(text) => fixed(of, text),
                        Json::Number(number) => fixed(of, &number.to_string()),
                        Json::Bool(yes) if **of == Shape::YesNo => Some(Value::YesNo(*yes)),
                        Json::Null | Json::Bool(_) | Json::Array(_) | Json::Object(_) => None,
                    })
                    .collect::<Option<Vec<_>>>()
                    .map(|items| Some(Input::Value(Value::List(items))))
                    .ok_or_else(|| "is a list of something else.".to_owned())
            }
            Json::String(text) if text.trim().is_empty() => Ok(None),
            Json::String(text) => self.given_as_text(spec, &text).map(Some),
            Json::Bool(_) | Json::Number(_) | Json::Array(_) => {
                Err(format!("must be {}, not {}.", shape.words(), shown(value)))
            }
        }
    }

    fn given_as_parts(&self, parts: &Map<String, Json>) -> Result<Input, String> {
        if let Some(Json::String(ask)) = parts.get("blank").filter(|_| parts.len() == 1) {
            return Ok(Input::Blank { ask: ask.clone() });
        }
        if let Ok(input) = serde_json::from_value::<Input>(Json::Object(parts.clone())) {
            return Ok(input);
        }
        // An earlier result, the way it is saved.
        if let (Some(Json::String(step)), Some(field), 2) =
            (parts.get("step"), parts.get("field"), parts.len())
        {
            let field = match field {
                Json::Array(path) => path.iter().filter_map(Json::as_str).collect(),
                other => vec![other.as_str().unwrap_or_default()],
            };
            return self
                .result(&format!("{step}.{}", field.join(".")))
                .map(Input::From);
        }
        Err(
            "is a group of named parts. Write a text, or {\"blank\":\"the question for the \
             person\"}."
                .to_owned(),
        )
    }

    fn given_as_text(&self, spec: &InputSpec, text: &str) -> Result<Input, String> {
        let is_a_place = spec.place.is_some();
        let read = self.text(text);
        if is_a_place {
            let folder = spec.rule == Some(TextRule::FolderLocation);
            return match read.map(|read| read.0) {
                Ok(parts) => match parts.as_slice() {
                    [Part::Text(text)] => {
                        let mut place = text.trim();
                        // "/home/sam/Invoices/" is the same folder.
                        if folder && place.len() > 1 {
                            place = place.trim_end_matches(['/', '\\']);
                        }
                        let value = Value::text(place);
                        match spec.refuses(&value) {
                            _ if folder && is_nobodys(place) => Err(
                                "is the folder of an example. Write the full location the person \
                                 gave, or leave it blank with a question."
                                    .to_owned(),
                            ),
                            Some(why) if folder => Err(format!(
                                "is not the full location of a folder: {why}. Write the \
                                 location the person gave, or leave it blank with a question."
                            )),
                            Some(why) => Err(format!("cannot be used: {why}.")),
                            None => Ok(Input::Value(value)),
                        }
                    }
                    _ => Err(
                        "comes from an earlier step, and a place is always written out in full."
                            .to_owned(),
                    ),
                },
                Err(_) => Err(
                    "has braces in it, and a place is always written out in full. Write {{ for \
                     a plain brace."
                        .to_owned(),
                ),
            };
        }
        let mut read = read?;
        let only = (read.0.len() == 1).then(|| read.0.pop()).flatten();
        if let (Some(TextRule::FileName), Some(Part::From(from))) = (spec.rule, &only)
            && let Some(shape @ (Shape::YesNo | Shape::List(_) | Shape::Record(_))) =
                self.shape_of(from)
        {
            return Err(format!(
                "is {} and not the name of a file. Write the name the person gave, or leave it \
                 blank with a question.",
                shape.words()
            ));
        }
        match only {
            // A number in a text is the text of it.
            Some(Part::From(from))
                if spec.shape == Shape::Text
                    && self
                        .shape_of(&from)
                        .is_some_and(|shape| *shape != Shape::Text) =>
            {
                Ok(Input::Template(Template(vec![Part::From(from)])))
            }
            Some(Part::From(from)) => Ok(Input::From(from)),
            Some(Part::Text(text)) => {
                let value = fixed(&spec.shape, &text).ok_or_else(|| {
                    format!("must be {}, not {}.", spec.shape.words(), in_quotes(&text))
                })?;
                match spec.refuses(&value) {
                    Some(why) => Err(format!("cannot be used: {why}.")),
                    None => Ok(Input::Value(value)),
                }
            }
            None if spec.shape == Shape::Text => Ok(Input::Template(read)),
            None => Err(format!(
                "must be {}. A result alone, like {{step.field}}, can be one.",
                spec.shape.words()
            )),
        }
    }

    // -----------------------------------------------------------------------
    // The kinds of step
    // -----------------------------------------------------------------------

    /// The action a model named, as the catalogue has it.
    fn action(&self, named: &str) -> Option<&'a ActionSpec> {
        let exact = self.catalogue.get(&ActionName::from(named));
        exact
            .filter(|spec| !self.catalogue.is_undo_only(&spec.name))
            .or_else(|| {
                let name = the_one(
                    named,
                    self.catalogue.pickable().map(|spec| spec.name.as_str()),
                )?;
                self.catalogue.get(&ActionName::from(name))
            })
            .or_else(|| match self.apps.meant(named) {
                Meant::One(action) => self.catalogue.get(action),
                Meant::Several(_) | Meant::Nothing => None,
            })
    }

    /// Why `named` is no action, with the names that are nearest to it. An app can do
    /// hundreds of things, so its names are told when it is the one that was meant.
    fn no_such_action(&self, named: &str, shown: &str) -> String {
        if let Meant::Several(names) = self.apps.meant(named) {
            return format!(
                "asks for {shown}, which can be {}. Write the one that is meant.",
                names.join(" or ")
            );
        }
        let near = self.apps.near(named);
        if !near.is_empty() {
            return format!(
                "asks for {shown}, which that app cannot do. It can do: {}.",
                near.join(", ")
            );
        }
        let app = named.split(['.', ':', '/']).next().unwrap_or(named);
        if let Some(app) = app_named(app) {
            return format!(
                "asks for {shown}, and {} is not connected. Sovra shows the person how to \
                 connect it. Leave the step out until it is, and tell them so.",
                app.name
            );
        }
        let names: Vec<&str> = self
            .catalogue
            .pickable()
            .map(|spec| spec.name.as_str())
            .filter(|name| connected_tool(&ActionName::from(*name)).is_none())
            .collect();
        let apps = match self.apps.apps().as_slice() {
            [] => String::new(),
            apps => format!(" The connected apps are: {}.", apps.join(", ")),
        };
        format!(
            "asks for {shown}, which is not an action. The actions are: {}.{apps}",
            names.join(", ")
        )
    }

    /// `parts` with what an app calls "id" or "do" under the name it has in this form,
    /// where it is plain that the app's is meant: it stands under "inputs", or it is no
    /// name of a step.
    fn with_its_own_names(&self, mut parts: Map<String, Json>) -> Map<String, Json> {
        let spec = ["do", "action"]
            .iter()
            .find_map(|word| self.action(parts.get(*word)?.as_str()?));
        let Some(spec) = spec.filter(|spec| connected_tool(&spec.name).is_some()) else {
            return parts;
        };
        if let Some(Json::Object(inputs)) = parts.get_mut("inputs") {
            let taken: Vec<String> = inputs
                .keys()
                .filter(|name| is_taken(name))
                .cloned()
                .collect();
            for name in taken
                .into_iter()
                .filter(|name| spec.inputs.contains_key(name))
            {
                if let Some(value) = inputs.remove(&name) {
                    inputs.insert(as_part(&spec.name, &name), value);
                }
            }
        }
        let its = as_part(&spec.name, "id");
        let is_no_name = |id: &Json| match id {
            Json::String(id) => id.contains(['{', '/']),
            Json::Object(_) | Json::Array(_) => true,
            Json::Null | Json::Bool(_) | Json::Number(_) => false,
        };
        if spec.inputs.contains_key("id")
            && !parts.contains_key(&its)
            && parts.get("id").is_some_and(is_no_name)
            && let Some(id) = parts.remove("id")
        {
            parts.insert(its, id);
        }
        parts
    }

    /// `parts` of a step in an app with every group taken apart, where the parts of the
    /// group are what the app takes: {"pages":[{"content":"…"}]} is "pages.content". A
    /// name that is the end of only one input is that input.
    fn taken_apart(spec: &ActionSpec, parts: &Map<String, Json>) -> Map<String, Json> {
        fn into(spec: &ActionSpec, name: &str, value: &Json, out: &mut Map<String, Json>) -> bool {
            if spec.inputs.contains_key(name) {
                return out.insert(name.to_owned(), value.clone()).is_none();
            }
            let group = match opened(value) {
                Json::Object(group) => group,
                Json::Array(items) => match items.as_slice() {
                    [Json::Object(group)] => group.clone(),
                    _ => return false,
                },
                Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => return false,
            };
            !group.is_empty()
                && group
                    .iter()
                    .all(|(part, value)| into(spec, &format!("{name}.{part}"), value, out))
        }
        let mut read = Map::new();
        for (name, value) in parts {
            let mut apart = Map::new();
            if !spec.inputs.contains_key(name) && into(spec, name, value, &mut apart) {
                read.extend(apart);
                continue;
            }
            let ends = format!(".{name}");
            let mut inner = spec.inputs.keys().filter(|input| input.ends_with(&ends));
            match (inner.next(), inner.next()) {
                (Some(input), None) if !spec.inputs.contains_key(name) => {
                    read.insert(input.clone(), value.clone());
                }
                _ => {
                    read.insert(name.clone(), value.clone());
                }
            }
        }
        read
    }

    fn do_step(&mut self, id: StepId, parts: &Map<String, Json>, at: &str) -> Option<Step> {
        let named = parts.get("do").and_then(Json::as_str).unwrap_or_default();
        let Some(spec) = self.action(named) else {
            let asked = parts.get("do").map_or_else(String::new, shown);
            let why = self.no_such_action(named, &asked);
            self.no(at, why, None);
            return None;
        };
        let called = self.said(&spec.name).to_owned();
        let of_an_app = connected_tool(&spec.name).is_some();
        let apart = of_an_app.then(|| Self::taken_apart(spec, parts));
        let parts = apart.as_ref().unwrap_or(parts);
        let mut inputs: BTreeMap<String, Input> = BTreeMap::new();
        let mut as_written: Map<String, Json> = Map::new();
        let mut strays: Vec<&Json> = Vec::new();
        let mut why: Vec<String> = Vec::new();
        for (name, value) in parts.iter().filter(|(name, _)| *name != "do") {
            let by_name = from_part(name, &spec.inputs)
                .or_else(|| the_one(name, spec.inputs.keys().map(String::as_str)));
            // What the person reads beside the box is as good as its name.
            let input = by_name.or_else(|| {
                let label = the_one(name, spec.inputs.values().map(|spec| spec.label.as_str()))?;
                spec.inputs
                    .iter()
                    .find(|(_, input)| input.label == label)
                    .map(|(name, _)| name.as_str())
            });
            let Some((input, wanted)) = input.and_then(|name| spec.inputs.get_key_value(name))
            else {
                strays.push(value);
                why.push(format!("has no part {}", in_quotes(name)));
                continue;
            };
            if as_written.contains_key(input) {
                why.push(format!("is given {} twice", in_quotes(input)));
                continue;
            }
            let (of, any, words) = ANYTHING;
            if spec.name.as_str() == of
                && input == any
                && value
                    .as_str()
                    .is_some_and(|text| words.contains(&text.trim()))
            {
                continue;
            }
            if self.is_only_the_examples(&id, spec, input, value) {
                continue;
            }
            // One text where an app takes a list of them.
            let one = value.as_str().filter(|text| {
                of_an_app
                    && wanted.shape == Shape::List(Box::new(Shape::Text))
                    && !text.trim().is_empty()
                    && !text.contains(['{', '['])
            });
            let listed = one.map(|text| json!([text]));
            match self.give(wanted, listed.as_ref().unwrap_or(value)) {
                Ok(Some(given)) => {
                    inputs.insert(input.clone(), given);
                    as_written.insert(input.clone(), value.clone());
                }
                Ok(None) => {}
                Err(reason) => {
                    if wanted.rule == Some(TextRule::FolderLocation)
                        && let Some(meant) = self.folder(&id, spec, input, Some(value))
                    {
                        inputs.insert(input.clone(), meant);
                        as_written.insert(input.clone(), blank_for(input, wanted));
                        continue;
                    }
                    why.push(format!(
                        "its {} {}",
                        in_quotes(input),
                        reason.trim_end_matches('.')
                    ));
                    as_written.insert(input.clone(), self.righted(wanted, input, value));
                }
            }
        }
        if why.is_empty()
            && let Some(reason) = self.keep_apart(spec, &mut inputs, &mut as_written)
        {
            why.push(reason);
        }
        self.fill_in(spec, &mut inputs, &as_written);
        // Said nowhere in the step, a part with another name or a whole file included.
        let nowhere = strays.is_empty()
            && !parts
                .values()
                .filter_map(Json::as_str)
                .any(|text| folder_and_file(text).is_some());
        for (name, wanted) in &spec.inputs {
            if nowhere
                && wanted.required
                && wanted.rule == Some(TextRule::FolderLocation)
                && !inputs.contains_key(name)
                && !as_written.contains_key(name)
                && let Some(meant) = self.folder(&id, spec, name, None)
            {
                inputs.insert(name.clone(), meant);
                as_written.insert(name.clone(), blank_for(name, wanted));
            }
        }
        let missing: Vec<(&String, &InputSpec)> = spec
            .inputs
            .iter()
            .filter(|(name, wanted)| {
                wanted.required && !inputs.contains_key(*name) && !as_written.contains_key(*name)
            })
            .collect();
        for (name, _) in &missing {
            why.push(format!("its {} is missing", in_quotes(name)));
        }
        if why.is_empty() {
            return Some(Step::Do(DoStep {
                id,
                action: spec.name.clone(),
                connection: spec.connection,
                inputs,
            }));
        }
        if let Some((other, write)) = self.other_action(spec, parts) {
            let why = format!(
                "({}) {}. {other} takes all that was given: use it if that is what you mean.",
                called,
                why.join(", and ")
            );
            self.no(at, why, Some(write));
            return None;
        }
        // The same step with everything that was right in it.
        let mut write: Map<String, Json> = as_written
            .into_iter()
            .map(|(name, value)| (as_part(&spec.name, &name), value))
            .collect();
        let in_full = parts
            .values()
            .filter_map(Json::as_str)
            .find_map(folder_and_file);
        for (name, wanted) in &missing {
            let given = match (in_full, strays.as_slice()) {
                (Some((folder, _)), _) if wanted.rule == Some(TextRule::FolderLocation) => {
                    json!(folder)
                }
                (_, [stray]) if missing.len() == 1 && wanted.place.is_none() => (*stray).clone(),
                _ => blank_for(name, wanted),
            };
            write.insert(as_part(&spec.name, name), given);
        }
        write.insert("do".to_owned(), json!(called));
        self.no(
            at,
            format!("({called}) {}.", why.join(", and ")),
            Some(Json::Object(write)),
        );
        None
    }

    /// Keeps what was read out of what the AI is told to do. Gives what is wrong when that
    /// stands in the middle of a sentence, with the two put right in `as_written`.
    fn keep_apart(
        &self,
        spec: &ActionSpec,
        inputs: &mut BTreeMap<String, Input>,
        as_written: &mut Map<String, Json>,
    ) -> Option<String> {
        let told = ToldTheAi::by(&spec.name)?;
        let apart = put_apart(inputs.get(told.order)?, inputs.get(told.reads), |from| {
            was_read(&self.before, &from.step)
        })?;
        let (order, reads) = (in_quotes(told.order), in_quotes(told.reads));
        let asked = spec.inputs.get(told.order)?;
        let text = spec.inputs.get(told.reads)?;
        let given = self.given_as_text(text, &apart.reads).ok()?;
        let Some(words) = apart.order else {
            as_written.insert(told.order.to_owned(), blank_for(told.order, asked));
            as_written.insert(told.reads.to_owned(), json!(apart.reads));
            return Some(format!(
                "its {order} holds only what a step read, which goes in {reads}. Say in {order} \
                 what the AI is to do with it"
            ));
        };
        let says = self.given_as_text(asked, &words).ok()?;
        inputs.insert(told.order.to_owned(), says);
        inputs.insert(told.reads.to_owned(), given);
        as_written.insert(told.order.to_owned(), json!(words));
        as_written.insert(told.reads.to_owned(), json!(apart.reads));
        (!apart.is_plain)
            .then(|| format!("its {order} holds what a step read, which goes in {reads}"))
    }

    /// The one other action of the same kind that takes every part this step was
    /// given, when `spec` does not: a file to read, given to the action that
    /// lists a folder.
    fn other_action(&self, spec: &ActionSpec, parts: &Map<String, Json>) -> Option<(String, Json)> {
        // In an app it is one of that connection, and one that does no more than this.
        let kind = |spec: &ActionSpec| {
            let name = spec.name.as_str();
            match connected_tool(&spec.name) {
                Some((service, _)) => (service.to_owned(), Some(spec.class())),
                None => (name.split('.').next().unwrap_or(name).to_owned(), None),
            }
        };
        let takes_all = |spec: &ActionSpec| {
            let needed = spec.inputs.iter().filter(|(_, input)| input.required);
            parts
                .keys()
                .all(|name| name == "do" || spec.inputs.contains_key(name))
                && needed.into_iter().all(|(name, _)| parts.contains_key(name))
        };
        if takes_all(spec) || parts.len() < 2 {
            return None;
        }
        let mut others = self
            .catalogue
            .pickable()
            .filter(|other| kind(other) == kind(spec) && takes_all(other));
        let other = others.next().filter(|_| others.next().is_none())?;
        let called = self.said(&other.name).to_owned();
        let mut write: Map<String, Json> = parts
            .iter()
            .map(|(name, value)| (as_part(&other.name, name), value.clone()))
            .collect();
        write.insert("do".to_owned(), json!(called));
        Some((called, Json::Object(write)))
    }

    /// `value` put right, when it is plain how, and a question otherwise.
    fn righted(&self, wanted: &InputSpec, name: &str, value: &Json) -> Json {
        if wanted.rule == Some(TextRule::FileName) {
            let file = value.as_str().and_then(folder_and_file);
            return file.map_or_else(|| blank_for(name, wanted), |(_, file)| json!(file));
        }
        let is_text = wanted.shape == Shape::Text && wanted.place.is_none();
        if is_text
            && let Some((before, rest)) = value.as_str().and_then(|text| text.split_once('{'))
            && let Some((inside, after)) = rest.split_once('}')
            && let Some(apart) = self.worked_out(inside)
        {
            return json!(format!("{before}{apart}{after}"));
        }
        if is_text && let Some(first) = self.usable().first() {
            return json!(first);
        }
        blank_for(name, wanted)
    }

    /// What is certain about an input that was left out: a title is the
    /// workflow's name, and a copy keeps the name of its file.
    fn fill_in(
        &self,
        spec: &ActionSpec,
        inputs: &mut BTreeMap<String, Input>,
        as_written: &Map<String, Json>,
    ) {
        let left_out = |inputs: &BTreeMap<String, Input>, name: &str| {
            spec.inputs.get(name).is_some_and(|wanted| wanted.required)
                && !inputs.contains_key(name)
                && !as_written.contains_key(name)
        };
        // What an app calls a title is the name of a page there, and nobody said it.
        let is_ours = connected_tool(&spec.name).is_none();
        if is_ours && left_out(inputs, "title") && !self.title.trim().is_empty() {
            let title = Value::text(self.title.trim());
            if spec.inputs["title"].refuses(&title).is_none() {
                inputs.insert("title".to_owned(), Input::Value(title));
            }
        }
        for (action, name, other) in SAME_AS {
            if spec.name.as_str() == action
                && left_out(inputs, name)
                && let Some(given) = inputs.get(other).cloned()
            {
                inputs.insert(name.to_owned(), given);
            }
        }
    }

    /// Whether `parts` holds something no step of this kind has.
    fn strays(&mut self, parts: &Map<String, Json>, takes: &[&str], at: &str) -> bool {
        let strays: Vec<String> = parts
            .keys()
            .filter(|name| !takes.contains(&name.as_str()))
            .map(|name| in_quotes(name))
            .collect();
        if strays.is_empty() {
            return false;
        }
        let kept: Map<String, Json> = parts
            .iter()
            .filter(|(name, _)| takes.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        self.no(
            at,
            format!(
                "has {}, which this kind of step does not take. It takes {}.",
                strays.join(" and "),
                takes.join(", ")
            ),
            Some(Json::Object(kept)),
        );
        true
    }

    fn ask_step(&mut self, id: StepId, parts: &Map<String, Json>, at: &str) -> Option<Step> {
        let mut parts = parts.clone();
        for (other, word) in [
            ("options", "choices"),
            ("answers", "choices"),
            ("fields", "details"),
            ("type", "answer"),
            ("kind", "answer"),
        ] {
            if !parts.contains_key(word)
                && let Some(value) = parts.remove(other)
            {
                parts.insert(word.to_owned(), value);
            }
        }
        if self.strays(
            &parts,
            &[
                "ask",
                "answer",
                "choices",
                "details",
                "within",
                "without_answer",
                "who",
            ],
            at,
        ) {
            return None;
        }
        let question = match parts.get("ask") {
            Some(Json::String(words)) if !words.trim().is_empty() => self.text(words),
            _ => Err("asks nothing. \"ask\" is the question itself.".to_owned()),
        };
        let question = match question {
            Ok(question) => question,
            Err(why) => {
                parts.insert("ask".to_owned(), json!("Is that right?"));
                self.no(at, why, Some(Json::Object(parts)));
                return None;
            }
        };
        let answer = match answers(&parts) {
            Ok(answer) => answer,
            Err(why) => {
                parts.remove("details");
                if parts.remove("answer").is_some() {
                    parts.remove("choices");
                    parts.insert("answer".to_owned(), json!("text"));
                } else {
                    parts.insert("choices".to_owned(), json!(["Home", "Office"]));
                }
                self.no(at, why, Some(Json::Object(parts)));
                return None;
            }
        };
        let expires_after_ms = match parts.get("within") {
            None | Some(Json::Null) => ASKED_FOR_MS.min(self.now.limits.run_time_ms),
            Some(within) => {
                if let Some(ms) = within.as_str().and_then(length) {
                    ms
                } else {
                    parts.insert("within".to_owned(), json!("1 hour"));
                    let why = "has a \"within\" that is not a length of time.";
                    self.no(at, why, Some(Json::Object(parts)));
                    return None;
                }
            }
        };
        let on_expiry = match parts.get("without_answer").map(|value| value.as_str()) {
            None | Some(Some("stop")) => OnExpiry::Refuse,
            Some(Some("go on")) => OnExpiry::Skip,
            Some(_) => {
                parts.insert("without_answer".to_owned(), json!("stop"));
                let why = "has a \"without_answer\" that is neither \"stop\" nor \"go on\".";
                self.no(at, why, Some(Json::Object(parts)));
                return None;
            }
        };
        let who = match parts.get("who") {
            None | Some(Json::Null) => vec![Who::Me],
            Some(who) => listed(who)
                .iter()
                .filter_map(Json::as_str)
                .map(|name| match name.trim() {
                    "me" => Who::Me,
                    name => Who::Person {
                        name: name.to_owned(),
                    },
                })
                .collect(),
        };
        Some(Step::AskMeFirst(AskStep {
            id,
            question,
            answer,
            who,
            expires_after_ms,
            on_expiry,
        }))
    }

    fn wait_step(&mut self, id: StepId, parts: &Map<String, Json>, at: &str) -> Option<Step> {
        if self.strays(parts, &["wait"], at) {
            return None;
        }
        let ms = parts.get("wait").and_then(Json::as_str).and_then(length);
        let Some(ms) = ms else {
            self.no(
                at,
                format!(
                    "waits {}, which is not a length of time.",
                    parts.get("wait").map_or_else(String::new, shown)
                ),
                Some(json!({ "wait": "5 minutes" })),
            );
            return None;
        };
        Some(Step::Wait(WaitStep {
            id,
            wait: WaitFor::Duration { ms },
        }))
    }

    fn stop_step(&mut self, id: StepId, parts: &Map<String, Json>, at: &str) -> Option<Step> {
        if self.strays(parts, &["stop"], at) {
            return None;
        }
        let words = match parts.get("stop") {
            Some(Json::String(words)) if !words.trim().is_empty() => words.as_str(),
            Some(Json::Null | Json::Bool(true) | Json::String(_)) | None => NOTHING_MORE,
            Some(_) => {
                let why = "has something other than a text for its \"stop\".";
                self.no(at, why, Some(json!({ "stop": NOTHING_MORE })));
                return None;
            }
        };
        match self.text(words) {
            Ok(message) => Some(Step::Stop(StopStep { id, message })),
            Err(why) => {
                self.no(at, why, Some(json!({ "stop": NOTHING_MORE })));
                None
            }
        }
    }

    fn if_step(
        &mut self,
        id: StepId,
        parts: &Map<String, Json>,
        at: &str,
        depth: usize,
    ) -> Option<Step> {
        let mut parts = parts.clone();
        for (word, others) in TESTS {
            for other in others {
                if !parts.contains_key(word)
                    && let Some(value) = parts.remove(*other)
                {
                    parts.insert(word.to_owned(), value);
                }
            }
        }
        let looked_at = self.looked_at(&mut parts);
        let tests: Vec<&str> = TESTS
            .iter()
            .map(|(word, _)| *word)
            .filter(|word| parts.contains_key(*word))
            .collect();
        let mut takes = vec!["if"];
        takes.extend(TESTS.iter().map(|(word, _)| *word));
        takes.extend(["then", "otherwise"]);
        if self.strays(&parts, &takes, at) {
            return None;
        }
        let (mut left, mut shape) = match looked_at {
            Ok(found) => found,
            Err(why) => {
                let named = parts.get("if").and_then(Json::as_str).unwrap_or_default();
                let step = named.trim_start_matches('{').split(['.', '}']).next();
                let step = as_name(step.unwrap_or_default());
                // That step was not read, and why is said where it is.
                if self.not_read.contains(&step) {
                    return None;
                }
                let reads = (tests == ["contains"])
                    .then(|| self.read_first(&step, &parts))
                    .flatten();
                let write = reads.or_else(|| {
                    let fits = self.usable().into_iter().find(|one| {
                        let inside = one.trim_matches(['{', '}']);
                        let from = self.found(inside);
                        let shape = from.as_ref().and_then(|from| self.shape_of(from));
                        match shape {
                            Some(Shape::Text | Shape::List(_)) => tests != ["is_more_than"],
                            Some(Shape::Number) => tests != ["contains"],
                            Some(Shape::YesNo | Shape::Record(_)) | None => {
                                !["contains", "is_more_than"]
                                    .iter()
                                    .any(|test| tests == [*test])
                            }
                        }
                    })?;
                    parts.insert("if".to_owned(), json!(fits));
                    Some(Json::Object(parts))
                });
                self.no(at, why, write);
                return None;
            }
        };
        // A number holds no text, so a yes that is looked for in it right after a
        // question is the answer to that question.
        if shape == Shape::Number
            && let [test @ ("contains" | "equals")] = tests.as_slice()
            && let Some(answer) = self.yes_or_no_before()
        {
            if is_yes(&parts[*test]) {
                parts.insert((*test).to_owned(), json!("yes"));
                (left, shape) = (answer, Shape::YesNo);
            } else if says_nothing(&parts[*test]) {
                let mut next = parts.get("then").map(listed).unwrap_or_default();
                let write = match next.len() {
                    0 => None,
                    1 => next.pop(),
                    _ => Some(Json::Array(next)),
                };
                self.no(
                    at,
                    "looks for a text in a number. A no ends the workflow by itself, so there \
                     is no \"if\" for the answer. Write what comes after a yes as the next step.",
                    write,
                );
                return None;
            }
        }
        let is_a_list = match &shape {
            Shape::List(of) => matches!(**of, Shape::Record(_)),
            Shape::Text | Shape::Number | Shape::YesNo | Shape::Record(_) => false,
        };
        if shape == Shape::Number
            && tests == ["contains"]
            && let Some(number) = as_a_number(&parts["contains"])
        {
            let why = format!(
                "looks for a text in {{{}}}, which is a number. Compare it: \
                 \"is_more_than\":{number} for more than {number}, or \"equals\":{number} for \
                 {number} and no other number. Take the one the person means.",
                name_of(&left)
            );
            self.no(at, why, None);
            return None;
        }
        if (is_a_list || shape == Shape::Number)
            && tests == ["contains"]
            && let Some(write) = self.read_first(&left.step, &parts)
        {
            let read = READS_A_FILE.0;
            let what = if is_a_list {
                "a list of files"
            } else {
                "the number of files"
            };
            let why = format!(
                "looks for a text in {{{}}}, which is {what} and not what is in them. \
                 {read} reads one file. Use it in place of files.list, or before this step.",
                name_of(&left)
            );
            self.no(at, why, Some(write));
            return None;
        }
        let test = match tests.as_slice() {
            // "if {ask.approved}" is a yes or no by itself.
            [] if shape == Shape::YesNo => Ok(Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            }),
            [] => Err(format!(
                "does not say what to look for. Add one of {}.",
                TESTS.map(|(word, _)| in_quotes(word)).join(", ")
            )),
            [test] => self.test(test, &shape, &parts[*test]),
            many => Err(format!(
                "asks {} things at once, and an \"if\" asks one.",
                many.len()
            )),
        };
        let test = match test {
            Ok(test) => test,
            Err(why) => {
                for word in &tests {
                    parts.remove(*word);
                }
                let (word, example) = match shape {
                    Shape::Number => ("is_more_than", json!(10)),
                    Shape::YesNo => ("equals", json!(true)),
                    Shape::Text | Shape::List(_) | Shape::Record(_) => ("contains", json!("…")),
                };
                parts.insert(word.to_owned(), example);
                self.no(at, why, Some(Json::Object(parts)));
                return None;
            }
        };
        let test = self.with_the_answer(&left, test);
        let mut branch = |word: &str| {
            let items = parts.get(word).map(listed).unwrap_or_default();
            let kept = self.before.clone();
            let place = |number: usize| format!("Step {number} under \"{word}\" of {}", lower(at));
            let steps = self.steps(&items, &place, depth + 1);
            self.before = kept;
            steps
        };
        let (then, otherwise) = (branch("then"), branch("otherwise"));
        if then.is_empty() && otherwise.is_empty() {
            if self.wrong.is_empty() {
                parts.insert("then".to_owned(), json!([{ "stop": NOTHING_MORE }]));
                self.no(at, "has no steps in it.", Some(Json::Object(parts)));
            }
            return None;
        }
        Some(Step::If(IfStep {
            id,
            left,
            test,
            then,
            otherwise,
        }))
    }

    /// `test` with the answer to a question as the person is offered it: "yes" is not
    /// "Yes" when a workflow runs.
    fn with_the_answer(&self, left: &Reference, test: Comparison) -> Comparison {
        let known = self.before.iter().rev().find(|known| known.id == left.step);
        let Some(known) = known.filter(|_| left.field == [CHOICE]) else {
            return test;
        };
        let offered = |value: Value| match value {
            Value::Text(text) => {
                let mut options = known.options.iter();
                let is = |option: &&String| option.trim().eq_ignore_ascii_case(text.trim());
                Value::Text(options.find(is).cloned().unwrap_or(text))
            }
            other => other,
        };
        match test {
            Comparison::Equals {
                value: Input::Value(value),
            } => Comparison::Equals {
                value: Input::Value(offered(value)),
            },
            Comparison::IsOneOf { values } => Comparison::IsOneOf {
                values: values.into_iter().map(offered).collect(),
            },
            other => other,
        }
    }

    /// The answer of the yes-or-no question that is the last thing before this step
    /// that gave anything.
    fn yes_or_no_before(&self) -> Option<Reference> {
        let known = self.before.last()?;
        (known.answer()? == APPROVED).then(|| Reference::new(known.id.as_str(), [APPROVED]))
    }

    /// The step that reads a file and this **If** after it, when it looks for
    /// words in what `step` gives, and that step lists the files of a folder.
    fn read_first(&self, step: &StepId, parts: &Map<String, Json>) -> Option<Json> {
        let (read, text) = READS_A_FILE;
        let spec = self.catalogue.get(&ActionName::from(read))?;
        let known = self.before.iter().rev().find(|known| known.id == *step)?;
        let Shape::Record(gives) = &known.gives else {
            return None;
        };
        let lists = gives
            .values()
            .any(|shape| matches!(shape, Shape::List(of) if matches!(**of, Shape::Record(_))));
        let of_files = known.folder.as_ref().filter(|_| lists)?;
        let id = short_name(&spec.name);
        let title = json!({ "title": self.title });
        let file = the_file_named_in(parts)
            .or_else(|| the_file_named_in(title.as_object()?))
            .map_or_else(|| json!({ "blank": "Which file?" }), |file| json!(file));
        let mut looks = parts.clone();
        looks.insert(
            "if".to_owned(),
            json!(format!("{{{}.{text}}}", id.as_str())),
        );
        Some(json!([
            { "do": read, "id": id, "folder": of_files, "file": file },
            looks,
        ]))
    }

    /// The result an **If** looks at. What is asked of it may stand in the
    /// same text, "{list.count} is more than 10", and goes where it belongs.
    fn looked_at(&self, parts: &mut Map<String, Json>) -> Result<(Reference, Shape), String> {
        let said = parts
            .get("if")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let (inside, rest) = match said.strip_prefix('{').and_then(|said| said.split_once('}')) {
            Some((inside, rest)) => (inside.trim_start_matches('{'), rest.trim_start_matches('}')),
            None => (said.as_str(), ""),
        };
        let left = self.result(inside.trim())?;
        let shape = self.shape_of(&left).cloned().unwrap_or(Shape::Text);
        let rest = rest.trim();
        if !rest.is_empty() {
            let (test, value) = in_words(rest).ok_or_else(|| {
                format!(
                    "asks {} of {{{}}}, which Sovra cannot ask. Name the result alone in \
                     \"if\", and put what to look for beside it. For the opposite, put the \
                     steps under \"otherwise\".",
                    in_quotes(rest),
                    name_of(&left)
                )
            })?;
            parts.insert("if".to_owned(), json!(format!("{{{}}}", name_of(&left))));
            if !parts.contains_key(test) {
                parts.insert(test.to_owned(), value);
            }
        }
        Ok((left, shape))
    }

    fn test(&self, word: &str, left: &Shape, value: &Json) -> Result<Comparison, String> {
        // A yes or no holds nothing else: "contains yes" is "is yes".
        let word = match (word, left) {
            ("contains", Shape::YesNo) => "equals",
            (word, _) => word,
        };
        // What is compared is of the kind of the result it is compared with.
        let like = match (word, left) {
            ("contains", Shape::List(of)) => (**of).clone(),
            ("contains", _) => Shape::Text,
            ("is_more_than", _) => Shape::Number,
            (_, left) => left.clone(),
        };
        let spec = InputSpec {
            several_lines: true,
            ..InputSpec::required(like.clone())
        };
        let compared = || {
            self.give(&spec, value)
                .map_err(|why| format!("its {} {why}", in_quotes(word)))?
                .ok_or_else(|| format!("its {} is empty.", in_quotes(word)))
        };
        Ok(match word {
            "contains" => Comparison::Contains { value: compared()? },
            "equals" => Comparison::Equals { value: compared()? },
            "is_more_than" => Comparison::IsMoreThan { value: compared()? },
            "is_one_of" => {
                let values = listed(value)
                    .iter()
                    .map(|value| match value {
                        Json::Bool(yes) if like == Shape::YesNo => Some(Value::YesNo(*yes)),
                        Json::String(text) => fixed(&like, text),
                        Json::Number(number) => fixed(&like, &number.to_string()),
                        Json::Null | Json::Bool(_) | Json::Array(_) | Json::Object(_) => None,
                    })
                    .collect::<Option<Vec<_>>>()
                    .filter(|values| !values.is_empty())
                    .ok_or("its \"is_one_of\" must be a list like [\"Paid\",\"Sent\"].")?;
                // ["no","No","NO"] is one no, and is asked for as one.
                match values.first() {
                    Some(Value::YesNo(yes)) if values.iter().all(|one| *one == values[0]) => {
                        Comparison::Equals {
                            value: Input::Value(Value::YesNo(*yes)),
                        }
                    }
                    _ => Comparison::IsOneOf { values },
                }
            }
            _ if *value == Json::Bool(false) => {
                return Err(
                    "asks whether something is not empty. Write \"is_empty\":true, and put the \
                     steps under \"otherwise\"."
                        .to_owned(),
                );
            }
            _ => Comparison::IsEmpty,
        })
    }
}

/// What an app takes in no simpler form than its own, written as a list or a group, or
/// as the text of one.
fn in_its_own_form(value: &Json) -> Result<Option<Input>, String> {
    let text = match value {
        Json::Null => return Ok(None),
        Json::String(text) if text.trim().is_empty() => return Ok(None),
        Json::String(text) => text.clone(),
        Json::Object(parts) => match parts.get("blank").and_then(Json::as_str) {
            Some(ask) if parts.len() == 1 => {
                return Ok(Some(Input::Blank {
                    ask: ask.to_owned(),
                }));
            }
            Some(_) | None => value.to_string(),
        },
        Json::Bool(_) | Json::Number(_) | Json::Array(_) => value.to_string(),
    };
    match TextRule::OwnForm.check(&text) {
        Ok(()) => Ok(Some(Input::Value(Value::text(text)))),
        Err(why) => Err(format!(
            "cannot be used: {why}. Leave it out, or write it as a list or a group."
        )),
    }
}

/// The place in {"folder":"/home/sam"}, given where only the place was asked for.
fn in_itself<'p>(spec: &InputSpec, parts: &'p Map<String, Json>) -> Option<&'p str> {
    let (name, place) = parts.iter().next().filter(|_| parts.len() == 1)?;
    (spec.place.is_some() && A_PLACE.contains(&name.as_str()))
        .then(|| place.as_str())
        .flatten()
}

/// The one file whose name stands somewhere in the texts of `parts`: what a step
/// says of "list.txt" tells which file it is about.
fn the_file_named_in(parts: &Map<String, Json>) -> Option<&str> {
    fn texts<'p>(value: &'p Json, found: &mut Vec<&'p str>) {
        match value {
            Json::String(text) => found.push(text),
            Json::Array(items) => items.iter().for_each(|item| texts(item, found)),
            // "chat.say" is an action and no file.
            Json::Object(parts) => parts
                .iter()
                .filter(|(name, _)| !["do", "action"].contains(&name.as_str()))
                .for_each(|(_, value)| texts(value, found)),
            Json::Null | Json::Bool(_) | Json::Number(_) => {}
        }
    }
    let is_a_name = |word: &&str| {
        word.rsplit_once('.').is_some_and(|(name, ending)| {
            !name.is_empty()
                && (2..=5).contains(&ending.len())
                && ending.chars().all(|letter| letter.is_ascii_alphanumeric())
                && ending.chars().any(|letter| letter.is_ascii_alphabetic())
        }) && TextRule::FileName.check(word).is_ok()
    };
    let mut found = Vec::new();
    parts.values().for_each(|value| texts(value, &mut found));
    let mut names = found
        .into_iter()
        // What stands in braces is a result.
        .flat_map(|text| text.split('{'))
        .map(|text| text.split_once('}').map_or(text, |(_, after)| after))
        .flat_map(str::split_whitespace)
        .map(|word| word.trim_matches(|letter: char| !letter.is_alphanumeric()))
        .filter(is_a_name);
    let one = names.next()?;
    names.all(|name| name == one).then_some(one)
}

/// Whether `place` is in the folders the examples of the guide are about.
fn is_nobodys(place: &str) -> bool {
    place
        .strip_prefix(NOBODYS_HOME)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// "Step 2" inside a sentence.
fn lower(at: &str) -> String {
    let mut letters = at.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(letters).collect()
    })
}

/// `text` as a value of this kind.
fn fixed(shape: &Shape, text: &str) -> Option<Value> {
    match shape {
        Shape::Text => Some(Value::text(text)),
        Shape::Number => Number::parse(text.trim()).map(Value::Number),
        Shape::YesNo => match text.trim().to_lowercase().as_str() {
            "yes" | "true" | "y" | "yeah" | "yep" => Some(Value::YesNo(true)),
            "no" | "false" | "n" | "nope" => Some(Value::YesNo(false)),
            _ => None,
        },
        Shape::List(_) | Shape::Record(_) => None,
    }
}

/// "is more than 10" and "contains milk" as the word for the question and
/// what is looked for. `None` for anything else, and for its opposite.
fn in_words(rest: &str) -> Option<(&'static str, Json)> {
    const SAID: [(&str, &str); 11] = [
        ("is more than ", "is_more_than"),
        ("is greater than ", "is_more_than"),
        ("> ", "is_more_than"),
        ("contains ", "contains"),
        ("includes ", "contains"),
        ("equals ", "equals"),
        ("==", "equals"),
        ("= ", "equals"),
        ("is not ", ""),
        ("is empty", "is_empty"),
        ("is ", "equals"),
    ];
    // As a program would write it: ".includes('milk')".
    let called = rest
        .strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|rest| rest.split_once('('))
        .filter(|(asks, _)| ["includes", "contains"].contains(asks))
        .map(|(asks, value)| format!("{asks} {value}"));
    let rest = called.as_deref().unwrap_or(rest);
    let (said, word) = SAID.iter().find(|(said, _)| {
        rest.get(..said.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(said))
    })?;
    if word.is_empty() {
        return None;
    }
    let value = rest[said.len()..].trim().trim_matches(['"', '\'']);
    match *word {
        "is_empty" => value.is_empty().then_some(("is_empty", json!(true))),
        word => (!value.is_empty()).then(|| (word, json!(value))),
    }
}

/// How the person answers, by the word a question has for it: `None` for a yes or a no.
fn answered_with(word: &str) -> Result<Option<FieldKind>, String> {
    const WITH: [(&[&str], Option<FieldKind>); 3] = [
        (
            &[
                "text", "words", "word", "string", "open", "typed", "free", "own", "long",
            ],
            Some(FieldKind::Text),
        ),
        (&["number", "integer", "amount"], Some(FieldKind::Number)),
        (&["yes", "no", "approval", "boolean"], None),
    ];
    let said = word.to_lowercase();
    let mut words = said.split(|letter: char| !letter.is_alphanumeric());
    words
        .find_map(|word| WITH.iter().find(|(names, _)| names.contains(&word)))
        .map(|(_, kind)| *kind)
        .ok_or_else(|| {
            "has an \"answer\" that is not \"text\". Write \"answer\":\"text\" when the \
             person types it, and leave it out for a yes or no."
                .to_owned()
        })
}

/// The kind of answer the question `parts` takes.
fn answers(parts: &Map<String, Json>) -> Result<AskKind, String> {
    let given = |name: &str| {
        let items = parts.get(name).map(listed);
        items.filter(|items| !items.is_empty())
    };
    let (mut choices, details) = (given("choices"), given("details"));
    if let Some(answer) = parts.get("answer").filter(|answer| !answer.is_null()) {
        match opened(answer) {
            // Its choices, under another name.
            Json::Array(items) if choices.is_none() && !items.is_empty() => choices = Some(items),
            Json::String(word) if choices.is_none() && details.is_none() => {
                return Ok(
                    answered_with(&word)?.map_or(AskKind::Approval, |kind| AskKind::Form {
                        fields: vec![own_answer(kind)],
                    }),
                );
            }
            // What is written out says it better than one word.
            Json::String(_) => {}
            other => {
                return Err(format!(
                    "has {} for its \"answer\". Write \"answer\":\"text\" when the person types \
                     it.",
                    shown(&other)
                ));
            }
        }
    }
    match (choices, details) {
        (None, None) => Ok(AskKind::Approval),
        (Some(_), Some(_)) => {
            Err("has both \"choices\" and \"details\". A question takes one of them.".to_owned())
        }
        (Some(choices), None) => {
            let options: Option<Vec<String>> = choices
                .iter()
                .map(|choice| choice.as_str().map(str::to_owned))
                .collect();
            let options = options.ok_or("has \"choices\" that are not texts.")?;
            let one = |wanted: &str| {
                options
                    .iter()
                    .any(|option| option.trim().eq_ignore_ascii_case(wanted))
            };
            let yes_or_no = match options.len() {
                1 => ["yes or no", "yes/no", "yes_no", "approval"]
                    .into_iter()
                    .any(one),
                2 => one("yes") && one("no"),
                _ => false,
            };
            if yes_or_no {
                Ok(AskKind::Approval)
            } else {
                Ok(AskKind::Choice { options })
            }
        }
        (None, Some(details)) => details
            .iter()
            .map(detail)
            .collect::<Option<Vec<_>>>()
            .map(|fields| AskKind::Form { fields })
            .ok_or_else(|| {
                "has \"details\" Sovra cannot read. Write each like \
                 {\"name\":\"amount\",\"label\":\"How much is it?\",\"kind\":\"number\"}."
                    .to_owned()
            }),
    }
}

/// One thing to fill in: its words alone, or with a name and a kind.
fn detail(item: &Json) -> Option<FormField> {
    let words = |name: &str| item.get(name).and_then(Json::as_str);
    let label = item
        .as_str()
        .or_else(|| words("label"))
        .or_else(|| words("name"))?;
    let name =
        words("name").map_or_else(|| as_name(label).as_str().replace('-', "_"), str::to_owned);
    let kind = match item.get("kind").map(Json::as_str) {
        None | Some(Some("text")) => FieldKind::Text,
        Some(Some("number")) => FieldKind::Number,
        Some(Some("yes_no" | "yes or no")) => FieldKind::YesNo,
        Some(_) => return None,
    };
    let known = item.as_object().is_none_or(|parts| {
        parts
            .keys()
            .all(|part| ["name", "label", "kind"].contains(&part.as_str()))
    });
    known.then(|| FormField {
        name,
        label: label.to_owned(),
        kind,
    })
}
