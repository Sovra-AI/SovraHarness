//! What a step gave, so that a person can read it.
//!
//! An app answers in its own form, made for programs: names nobody knows, marks
//! that only a program needs, and the few things a person asked for somewhere in
//! the middle. [`readable_answer`] finds those: a list of things becomes a table
//! of the few columns that say the most, one thing becomes its parts with their
//! names, and what is text already stays text. Nothing here ever shows the app's
//! own form. What cannot be read is said in a plain sentence.
//!
//! Everything in an answer is somebody else's text. It comes out of here as
//! plain words, with a mark where a character was that does not show, and
//! nothing in it is a link, a picture or a button.

use std::fmt::Write as _;

use serde::Serialize;
use serde_json::{Map, Value as Json};

use super::builtin::BuiltinAction;
use super::connected::{ANSWER, as_words, connected_tool};
use super::definition::{APPROVED, AskKind, AskStep, CHOICE, Step, Value, Who};
use super::run::RunState;
use super::shown::{on_one_line, shortened, with_nothing_hidden};
use super::summary::{capitalised, value_words};
use crate::Timestamp;
use crate::time_zone::{LocalZone, civil_from_days, days_from_civil, month_name};

/// The most rows of a table, and items of a list, that are kept to be shown.
pub(super) const MAX_GAVE_ROWS: usize = 100;
/// The most text that is kept to be shown, in bytes.
const MAX_GAVE_TEXT_BYTES: usize = 6_000;
/// A table is for reading at a glance: what it is, and two things about it.
const MAX_COLUMNS: usize = 3;
const MAX_FIELDS: usize = 8;
const MAX_CELL_CHARS: usize = 120;
const MAX_FIELD_CHARS: usize = 600;
/// Text longer than this is something to read, not a word in a table.
const LONG_TEXT_CHARS: usize = 90;
/// How deep a list may lie in the wrapping of an answer.
const MAX_WRAPPING: usize = 6;
/// A date this near is said without its year.
const NEAR_DAYS: i64 = 183;
const DAY_MS: i64 = 86_400_000;

const FOUND_NOTHING: &str = "It found nothing.";
const IT_WORKED: &str = "It said that it worked.";
const NOTHING_TO_READ: &str = "It answered, and there is nothing in the answer to read.";
const CANNOT_SHOW: &str = "It answered in a form Sovra cannot show here.";

/// What a step gave, ready to be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gave {
    /// What somebody said: "You said", "Yes".
    Said { lead: String, words: String },
    /// Text, line for line. `cut` says that there was more.
    Words { text: String, cut: bool },
    /// Things with nothing to say but what they are called.
    List { items: Vec<String>, total: usize },
    /// Things of one kind. Every row has a cell for every column, and a cell
    /// with nothing in it is empty.
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        total: usize,
    },
    /// One thing: what each part is called, and what it is.
    Fields(Vec<(String, String)>),
    /// A sentence of Sovra's own, for an answer with nothing in it to show.
    Nothing(String),
}

/// What `step` gave in the run `state`, when it gave something worth reading.
/// What a step said to the person is in the chat already, and a file that was
/// moved is where its card says.
pub(super) fn gave(state: &RunState, step: &Step, zone: &LocalZone) -> Option<Gave> {
    let result = state.result_of(step.id())?;
    let field = |name: &str| result.at(&[name.to_owned()]);
    match step {
        Step::AskMeFirst(asked) => answered(asked, result),
        Step::Do(step) => {
            if connected_tool(&step.action).is_some() {
                let Some(Value::Text(answer)) = field(ANSWER) else {
                    return None;
                };
                let now = state.started_at().unwrap_or(Timestamp(0));
                return Some(readable_answer(answer, zone, now));
            }
            match BuiltinAction::named(&step.action)? {
                BuiltinAction::AiAnswer => match field("answer")? {
                    Value::Text(answer) => Some(text(answer, false)),
                    Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_) => None,
                },
                BuiltinAction::AiYesNo => match field("yes")? {
                    Value::YesNo(yes) => Some(Gave::Said {
                        lead: "The AI said".to_owned(),
                        words: yes_or_no(*yes).to_owned(),
                    }),
                    Value::Number(_) | Value::Text(_) | Value::List(_) | Value::Record(_) => None,
                },
                BuiltinAction::FilesList => match field("files")? {
                    Value::List(files) => Some(names(files)),
                    Value::Number(_) | Value::Text(_) | Value::YesNo(_) | Value::Record(_) => None,
                },
                BuiltinAction::FilesReadText => match field("text")? {
                    Value::Text(read) if read.trim().is_empty() => {
                        Some(Gave::Nothing("The file has nothing in it.".to_owned()))
                    }
                    Value::Text(read) => Some(text(read, false)),
                    Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_) => None,
                },
                BuiltinAction::FilesMakeFolder => match field("made")? {
                    Value::YesNo(false) => {
                        Some(Gave::Nothing("The folder was there already.".to_owned()))
                    }
                    Value::YesNo(true)
                    | Value::Number(_)
                    | Value::Text(_)
                    | Value::List(_)
                    | Value::Record(_) => None,
                },
                BuiltinAction::NotifyShow
                | BuiltinAction::ChatSay
                | BuiltinAction::NoteSave
                | BuiltinAction::NoteRemove
                | BuiltinAction::FilesCopy
                | BuiltinAction::FilesRemoveCopy
                | BuiltinAction::FilesMove
                | BuiltinAction::FilesMoveBack => None,
            }
        }
        Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
    }
}

const fn yes_or_no(yes: bool) -> &'static str {
    if yes { "Yes" } else { "No" }
}

/// What a person answered.
fn answered(asked: &AskStep, result: &Value) -> Option<Gave> {
    let field = |name: &str| result.at(&[name.to_owned()]);
    let lead = match asked.who.as_slice() {
        [Who::Me] | [] => "You said".to_owned(),
        [Who::Person { name }] if !name.trim().is_empty() => {
            format!("{} said", shortened(&on_one_line(name.trim()), 40))
        }
        _ => "The answer was".to_owned(),
    };
    let shown = |value: &Value| match value {
        Value::Text(words) => shortened(on_one_line(words.trim()).trim(), MAX_FIELD_CHARS),
        Value::YesNo(yes) => yes_or_no(*yes).to_owned(),
        Value::Number(_) | Value::List(_) | Value::Record(_) => value_words(value),
    };
    let words = match &asked.answer {
        AskKind::Approval => shown(field(APPROVED)?),
        AskKind::Choice { .. } => shown(field(CHOICE)?),
        AskKind::Form { fields } => {
            let given: Vec<(String, String)> = fields
                .iter()
                .filter_map(|one| {
                    let value = shown(field(&one.name)?);
                    let label = shortened(&on_one_line(one.label.trim()), MAX_CELL_CHARS);
                    (!value.is_empty()).then_some((label, value))
                })
                .collect();
            match given.as_slice() {
                [] => return None,
                [(_, only)] if fields.len() == 1 => only.clone(),
                _ => return Some(Gave::Fields(given)),
            }
        }
    };
    (!words.is_empty()).then_some(Gave::Said { lead, words })
}

/// The files of a folder, by their names.
fn names(files: &[Value]) -> Gave {
    let items: Vec<String> = files
        .iter()
        .filter_map(|file| match file.at(&["name".to_owned()]) {
            Some(Value::Text(name)) => Some(shortened(&on_one_line(name), MAX_CELL_CHARS)),
            Some(Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_)) | None => {
                None
            }
        })
        .collect();
    if items.is_empty() {
        return Gave::Nothing("There are no files there.".to_owned());
    }
    list(items)
}

fn list(mut items: Vec<String>) -> Gave {
    let total = items.len();
    items.truncate(MAX_GAVE_ROWS);
    Gave::List { items, total }
}

fn text(words: &str, cut: bool) -> Gave {
    let mut text = with_nothing_hidden(words.trim());
    let mut cut = cut;
    if text.len() > MAX_GAVE_TEXT_BYTES {
        let mut end = MAX_GAVE_TEXT_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
        cut = true;
    }
    Gave::Words { text, cut }
}

// ---------------------------------------------------------------------------
// An app's answer
// ---------------------------------------------------------------------------

/// What an app answered, as a person can read it. `now` is when it answered,
/// for saying a near date without its year.
pub fn readable_answer(answer: &str, zone: &LocalZone, now: Timestamp) -> Gave {
    let reader = Reader { zone, now };
    let (answer, cut) = without_our_own_words(answer);
    if answer.is_empty() {
        return Gave::Nothing(NOTHING_TO_READ.to_owned());
    }
    if let Some(form) = in_a_form(answer) {
        return reader.form(&form, cut, 0);
    }
    if answer.starts_with(['{', '[']) {
        // It was cut in the middle, or it only looks like a form.
        return match whole_things(answer) {
            Some(things) => reader.rows(&things),
            None if answer.starts_with(['{', '[']) && answer.contains("\":") => {
                Gave::Nothing(CANNOT_SHOW.to_owned())
            }
            None => text(answer, cut),
        };
    }
    written(answer, cut)
}

/// The answer without the line Sovra put under one that was too long, and
/// whether it was there.
fn without_our_own_words(answer: &str) -> (&str, bool) {
    let answer = answer.trim();
    match answer.strip_suffix("[Sovra kept only the first part of this answer.]") {
        Some(kept) => (kept.trim_end(), true),
        None => (answer, false),
    }
}

/// Text, without the marks some services put round its parts.
fn written(answer: &str, cut: bool) -> Gave {
    let plain = without_marks(answer);
    if plain.trim().is_empty() {
        return Gave::Nothing(NOTHING_TO_READ.to_owned());
    }
    text(&plain, cut)
}

/// `answer` as the form it is in: all of it, several forms one after the other,
/// or one under a few words that say what it is.
fn in_a_form(answer: &str) -> Option<Json> {
    let answer = in_its_fence(answer);
    // Nothing at all, and text that was written as a program writes it.
    if answer == "null" {
        return Some(Json::Null);
    }
    if answer.starts_with('"')
        && let Ok(Json::String(words)) = serde_json::from_str(answer)
    {
        return Some(Json::String(words));
    }
    if answer.starts_with(['{', '[']) {
        if let Ok(whole) = serde_json::from_str(answer) {
            return Some(whole);
        }
        let mut several = Vec::new();
        for one in serde_json::Deserializer::from_str(answer).into_iter::<Json>() {
            several.push(one.ok()?);
        }
        return (!several.is_empty()).then_some(Json::Array(several));
    }
    // "Found 3 tasks:" and then the form.
    let at = answer.find("\n{").or_else(|| answer.find("\n["))?;
    let under = answer.get(at..)?.trim();
    match serde_json::from_str(in_its_fence(under)) {
        Ok(form @ (Json::Object(_) | Json::Array(_))) => Some(form),
        Ok(Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_)) | Err(_) => None,
    }
}

/// What stands between the marks that set program text apart in a chat.
fn in_its_fence(answer: &str) -> &str {
    let Some(at) = answer.find("```") else {
        return answer;
    };
    let after = answer.get(at + 3..).unwrap_or_default();
    let inside = after.split_once('\n').map_or(after, |(_, inside)| inside);
    let inside = inside
        .split_once("```")
        .map_or(inside, |(inside, _)| inside);
    let inside = inside.trim();
    if inside.starts_with(['{', '[']) {
        inside
    } else {
        answer
    }
}

/// The things that are whole in a list that was cut off in the middle.
fn whole_things(answer: &str) -> Option<Vec<Json>> {
    let mut rest = answer;
    loop {
        let at = rest.find('[')?;
        rest = rest.get(at + 1..)?;
        if rest.trim_start().starts_with('{') {
            break;
        }
    }
    let mut things = Vec::new();
    loop {
        let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<Json>();
        let Some(Ok(thing)) = stream.next() else {
            break;
        };
        let read = stream.byte_offset();
        things.push(thing);
        rest = rest.get(read..).unwrap_or_default().trim_start();
        let Some(more) = rest.strip_prefix(',') else {
            break;
        };
        rest = more;
    }
    (!things.is_empty()).then_some(things)
}

/// Text without anything between angle brackets that a program put there:
/// "<b>3 tasks</b>" is "3 tasks". A lone "<" is a word like any other.
fn without_marks(text: &str) -> String {
    let marked = text.contains("</") || text.contains("/>") || text.contains("<br");
    if !marked {
        return text.to_owned();
    }
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let (before, from) = rest.split_at(at);
        plain.push_str(before);
        let is_mark = from
            .get(1..)
            .and_then(|after| after.chars().next())
            .is_some_and(|letter| letter.is_ascii_alphabetic() || matches!(letter, '/' | '!'));
        match from.find('>') {
            Some(end) if is_mark => rest = from.get(end + 1..).unwrap_or_default(),
            _ => {
                plain.push('<');
                rest = from.get(1..).unwrap_or_default();
            }
        }
    }
    plain.push_str(rest);
    for (mark, letter) in [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ] {
        plain = plain.replace(mark, letter);
    }
    // Marks stood on lines of their own.
    let mut lines: Vec<&str> = Vec::new();
    for line in plain.lines().map(str::trim) {
        if !line.is_empty() || lines.last().is_some_and(|before| !before.is_empty()) {
            lines.push(line);
        }
    }
    lines.join("\n").trim().to_owned()
}

/// What the wrapping of an answer is called, around the list a person asked
/// for.
const WRAPS: [&str; 27] = [
    "results",
    "result",
    "data",
    "items",
    "records",
    "rows",
    "pages",
    "nodes",
    "edges",
    "node",
    "list",
    "entries",
    "hits",
    "documents",
    "values",
    "value",
    "response",
    "payload",
    "body",
    "output",
    "elements",
    "objects",
    "content",
    "structured content",
    "matches",
    "collection",
    "members",
];

/// What only a program needs, by its name in words.
const FOR_PROGRAMS: [&str; 62] = [
    "ID",
    "IDs",
    "uuid",
    "gid",
    "guid",
    "key",
    "object",
    "type",
    "kind",
    "web address",
    "web addresses",
    "link",
    "links",
    "href",
    "self",
    "archived",
    "is archived",
    "in trash",
    "icon",
    "cover",
    "avatar",
    "image",
    "thumbnail",
    "parent",
    "created by",
    "last edited by",
    "created time",
    "last edited time",
    "has children",
    "etag",
    "cursor",
    "next cursor",
    "has more",
    "next page token",
    "page token",
    "next page",
    "color",
    "colour",
    "locale",
    "version",
    "schema",
    "timestamp",
    "score",
    "timezone",
    "time zone",
    "request status",
    "developer survey",
    "page or database",
    "permissions",
    "token",
    "hash",
    "sha",
    "slug",
    "position",
    "rank",
    "order",
    "index",
    "deleted",
    "expand",
    "annotations",
    "synced at",
    "sync token",
];

/// Which part of a longer list an answer is. It says nothing about the things
/// in the list, so a list with nothing else beside it is all there is.
const PAGING: [&str; 16] = [
    "max results",
    "start at",
    "total",
    "total count",
    "total results",
    "count",
    "limit",
    "offset",
    "page",
    "page size",
    "per page",
    "size",
    "incomplete results",
    "is last",
    "took",
    "range",
];

/// What a thing is called by, the surest first.
const TITLES: [&str; 14] = [
    "title",
    "name",
    "subject",
    "summary",
    "task",
    "headline",
    "task name",
    "event",
    "issue",
    "file name",
    "full name",
    "display name",
    "question",
    "what",
];

/// The parts of a small thing that stand for all of it: a person by their name,
/// a date by when it starts.
const STANDS_FOR: [&str; 26] = [
    "plain_text",
    "name",
    "title",
    "displayName",
    "display_name",
    "full_name",
    "fullName",
    "real_name",
    "label",
    "summary",
    "subject",
    "value",
    "dateTime",
    "date_time",
    "date",
    "start",
    "login",
    "username",
    "email",
    "address",
    "text",
    "content",
    "string",
    "number",
    "formatted",
    "rendered",
];

/// Text that is the whole of an answer when it is long.
const TELLS_ALL: [&str; 10] = [
    "text",
    "content",
    "markdown",
    "body",
    "answer",
    "message",
    "output",
    "description",
    "transcript",
    "error",
];

/// What sort of thing a cell holds, which decides how much a column says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Title,
    Date,
    YesNo,
    Number,
    Words,
    /// Too long for a table.
    Long,
    /// A link, or a name only a program knows.
    ForPrograms,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cell {
    words: String,
    sort: Sort,
}

impl Cell {
    fn new(words: impl Into<String>, sort: Sort) -> Self {
        Self {
            words: words.into(),
            sort,
        }
    }
}

/// A part of a thing: the name the app gave it, and what it holds.
struct Part {
    name: String,
    cell: Cell,
}

struct Reader<'a> {
    zone: &'a LocalZone,
    now: Timestamp,
}

impl Reader<'_> {
    /// What `form` holds, taken out of whatever is wrapped round it.
    fn form(&self, form: &Json, cut: bool, depth: usize) -> Gave {
        if depth > MAX_WRAPPING {
            return Gave::Nothing(CANNOT_SHOW.to_owned());
        }
        match form {
            Json::Null => Gave::Nothing(FOUND_NOTHING.to_owned()),
            Json::Bool(yes) => Gave::Said {
                lead: "It said".to_owned(),
                words: yes_or_no(*yes).to_owned(),
            },
            Json::Number(number) => Gave::Said {
                lead: "It said".to_owned(),
                words: number.to_string(),
            },
            Json::String(words) => match in_a_form(words.trim()) {
                Some(inside) => self.form(&inside, cut, depth + 1),
                None if words.trim().is_empty() => Gave::Nothing(NOTHING_TO_READ.to_owned()),
                None => written(words, cut),
            },
            Json::Array(things) => self.things(things, cut, depth),
            Json::Object(thing) => self.thing(thing, cut, depth),
        }
    }

    fn things(&self, things: &[Json], cut: bool, depth: usize) -> Gave {
        if things.is_empty() {
            return Gave::Nothing(FOUND_NOTHING.to_owned());
        }
        // Blocks of text, as a service sends them to a program that shows them.
        let blocks: Vec<&str> = things
            .iter()
            .filter_map(|thing| {
                let thing = thing.as_object()?;
                (thing.get("type")?.as_str()? == "text").then_some(())?;
                thing.get("text")?.as_str()
            })
            .collect();
        if blocks.len() == things.len() {
            let whole = blocks.join("\n");
            return match in_a_form(whole.trim()) {
                Some(inside) => self.form(&inside, cut, depth + 1),
                None => written(&whole, cut),
            };
        }
        if let [only] = things
            && (only.is_array() || is_wrapping(only))
        {
            return self.form(only, cut, depth + 1);
        }
        if things.iter().all(Json::is_array) {
            return self.sheet(things);
        }
        if things.iter().any(Json::is_object) {
            return self.rows(things);
        }
        let items: Vec<String> = things
            .iter()
            .filter_map(|thing| self.cell("", thing, 0))
            .map(|cell| shortened(&cell.words, MAX_CELL_CHARS))
            .collect();
        if items.is_empty() {
            return Gave::Nothing(NOTHING_TO_READ.to_owned());
        }
        list(items)
    }

    /// Rows of a sheet, the first of them with the names of the columns.
    fn sheet(&self, rows: &[Json]) -> Gave {
        let cells = |row: &Json| -> Vec<String> {
            row.as_array()
                .into_iter()
                .flatten()
                .map(|value| {
                    self.cell("", value, 0)
                        .map_or_else(String::new, |cell| shortened(&cell.words, MAX_CELL_CHARS))
                })
                .collect()
        };
        let mut rows: Vec<Vec<String>> = rows.iter().map(cells).collect();
        let wide = rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .min(MAX_COLUMNS);
        if wide == 0 {
            return Gave::Nothing(FOUND_NOTHING.to_owned());
        }
        let columns = if rows.len() > 1 {
            rows.remove(0)
        } else {
            Vec::new()
        };
        let even = |mut row: Vec<String>| {
            row.resize(wide, String::new());
            row
        };
        let total = rows.len();
        Gave::Table {
            columns: even(columns),
            rows: rows.into_iter().take(MAX_GAVE_ROWS).map(even).collect(),
            total,
        }
    }

    fn thing(&self, thing: &Map<String, Json>, cut: bool, depth: usize) -> Gave {
        if thing.is_empty() {
            return Gave::Nothing(FOUND_NOTHING.to_owned());
        }
        let telling = || {
            thing.iter().filter(|(name, value)| {
                !is_for_programs(name)
                    && !is_nothing(value)
                    && !(value.is_number() || value.is_boolean() || value.is_string())
                        .then(|| in_lower_words(name))
                        .is_some_and(|name| PAGING.contains(&name.as_str()))
            })
        };
        // The list, or the thing, that everything else is wrapped round.
        let mut wrapped: Option<(&Json, bool)> = None;
        for (name, value) in thing {
            let names_it = WRAPS.contains(&in_lower_words(name).as_str());
            let alone = telling().all(|(others, _)| others == name);
            let is_inside = match value {
                Json::Array(things) => {
                    (names_it || alone) && (things.is_empty() || holds_things(things))
                }
                Json::Object(inside) => {
                    (names_it && !inside.is_empty() && !STANDS_FOR.contains(&name.as_str()))
                        || (alone && !has_a_title(thing))
                }
                Json::String(words) => alone && in_a_form(words.trim()).is_some(),
                Json::Null | Json::Bool(_) | Json::Number(_) => false,
            };
            if is_inside {
                let is_full = !is_nothing(value);
                // A list with something in it, before one that is empty.
                if wrapped.is_none_or(|(_, was_full)| is_full && !was_full) {
                    wrapped = Some((value, is_full));
                }
            }
        }
        // A thing with a name of its own is what was asked for, whatever lists
        // it has: a page with its comments is a page.
        if let Some((inside, _)) = wrapped
            && !(has_a_title(thing) && telling().count() > 2)
        {
            return self.form(inside, cut, depth + 1);
        }
        self.one(thing, cut)
    }

    /// One thing: its long text when that is what it is for, or its parts.
    fn one(&self, thing: &Map<String, Json>, cut: bool) -> Gave {
        for name in TELLS_ALL {
            if let Some(Json::String(words)) = thing.get(name)
                && (words.chars().count() > LONG_TEXT_CHARS || name == "error")
                && in_a_form(words.trim()).is_none()
            {
                return written(words, cut);
            }
        }
        let mut parts = self.parts(thing);
        if parts.is_empty() {
            // Nothing but what programs need: better that than nothing.
            parts = self.parts_for_programs(thing);
        }
        if says_it_worked(&parts) {
            return Gave::Nothing(IT_WORKED.to_owned());
        }
        if let [only] = parts.as_slice()
            && matches!(only.cell.sort, Sort::Words | Sort::Long | Sort::Title)
        {
            return text(&only.cell.words, cut);
        }
        // What it is called comes first, and then the order the app has.
        if let Some(at) = title_among(parts.iter().map(|part| (part.name.as_str(), &part.cell))) {
            let title = parts.remove(at);
            parts.insert(0, title);
        }
        let fields: Vec<(String, String)> = parts
            .into_iter()
            .take(MAX_FIELDS)
            .map(|part| {
                (
                    friendly(&part.name),
                    shortened(&part.cell.words, MAX_FIELD_CHARS),
                )
            })
            .collect();
        if fields.is_empty() {
            return Gave::Nothing(NOTHING_TO_READ.to_owned());
        }
        Gave::Fields(fields)
    }

    /// Things of one kind, as a table of the columns that say the most.
    fn rows(&self, things: &[Json]) -> Gave {
        let read: Vec<Vec<Part>> = things
            .iter()
            .filter_map(Json::as_object)
            .map(|thing| self.parts(in_its_node(thing)))
            .collect();
        let mut columns = columns_of(&read);
        let read = if columns.is_empty() {
            let read: Vec<Vec<Part>> = things
                .iter()
                .filter_map(Json::as_object)
                .map(|thing| self.parts_for_programs(in_its_node(thing)))
                .collect();
            columns = columns_of(&read);
            columns.truncate(1);
            read
        } else {
            read
        };
        if columns.is_empty() {
            return Gave::Nothing(NOTHING_TO_READ.to_owned());
        }
        let rows: Vec<Vec<String>> = read
            .iter()
            .map(|parts| {
                columns
                    .iter()
                    .map(|name| {
                        parts
                            .iter()
                            .find(|part| part.name == *name)
                            .map_or_else(String::new, |part| {
                                shortened(&part.cell.words, MAX_CELL_CHARS)
                            })
                    })
                    .collect::<Vec<String>>()
            })
            .filter(|row| row.iter().any(|cell| !cell.is_empty()))
            .collect();
        if columns.len() == 1 {
            return list(rows.into_iter().flatten().collect());
        }
        let total = rows.len();
        Gave::Table {
            columns: columns.iter().map(|name| friendly(name)).collect(),
            rows: rows.into_iter().take(MAX_GAVE_ROWS).collect(),
            total,
        }
    }

    /// The parts of `thing` a person would read, with those an app keeps in a
    /// box of their own ("properties", "fields") beside the others.
    fn parts(&self, thing: &Map<String, Json>) -> Vec<Part> {
        let mut parts = Vec::new();
        for (name, value) in thing {
            if let Json::Object(inside) = value
                && matches!(
                    name.as_str(),
                    "properties" | "fields" | "attributes" | "node"
                )
            {
                parts.extend(self.parts(inside));
                continue;
            }
            // A name with a space or a capital is one a person chose.
            let theirs = name.contains(' ') || name.starts_with(char::is_uppercase);
            if !theirs && is_for_programs(name) {
                continue;
            }
            if let Some(cell) = self.cell(name, value, 0)
                && cell.sort != Sort::ForPrograms
            {
                parts.push(Part {
                    name: name.clone(),
                    cell,
                });
            }
        }
        parts
    }

    fn parts_for_programs(&self, thing: &Map<String, Json>) -> Vec<Part> {
        thing
            .iter()
            .filter_map(|(name, value)| {
                Some(Part {
                    name: name.clone(),
                    cell: self.cell(name, value, 0)?,
                })
            })
            .collect()
    }

    /// What `value` is in a few words. `None` when there is nothing in it.
    fn cell(&self, name: &str, value: &Json, depth: usize) -> Option<Cell> {
        if depth > MAX_WRAPPING {
            return None;
        }
        match value {
            Json::Null => None,
            Json::Bool(yes) => Some(Cell::new(yes_or_no(*yes), Sort::YesNo)),
            Json::Number(number) => Some(match self.counted_moment(name, number) {
                Some(moment) => Cell::new(moment, Sort::Date),
                None => Cell::new(number_words(number), Sort::Number),
            }),
            Json::String(words) => self.words(words, depth),
            Json::Array(things) => self.together(name, things, depth),
            Json::Object(thing) => self.stands_for(name, thing, depth),
        }
    }

    fn words(&self, words: &str, depth: usize) -> Option<Cell> {
        let words = words.trim();
        if words.is_empty() {
            return None;
        }
        if words.starts_with(['{', '['])
            && let Ok(inside @ (Json::Object(_) | Json::Array(_))) = serde_json::from_str(words)
        {
            return self.cell("", &inside, depth + 1);
        }
        if let Some(date) = self.date_words(words) {
            return Some(Cell::new(date, Sort::Date));
        }
        if is_a_link(words) || is_a_mark(words) {
            return Some(Cell::new(on_one_line(words), Sort::ForPrograms));
        }
        let plain = without_marks(words);
        let lines: Vec<&str> = plain
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let line = on_one_line(&lines.join(" "));
        if line.trim().is_empty() {
            return None;
        }
        let sort = if line.chars().count() > LONG_TEXT_CHARS {
            Sort::Long
        } else {
            Sort::Words
        };
        Some(Cell::new(line, sort))
    }

    /// Several things in one cell: "Kim, Sam and 2 more".
    fn together(&self, name: &str, things: &[Json], depth: usize) -> Option<Cell> {
        const MOST: usize = 3;
        // The pieces of one text, each in a look of its own.
        let pieces: Option<String> = things
            .iter()
            .map(|thing| {
                let thing = thing.as_object()?;
                thing
                    .get("plain_text")
                    .or_else(|| thing.get("text")?.get("content"))?
                    .as_str()
            })
            .collect();
        if let Some(text) = pieces
            && !things.is_empty()
        {
            return self.words(&text, depth + 1);
        }
        let cells: Vec<Cell> = things
            .iter()
            .filter_map(|thing| self.cell(name, thing, depth + 1))
            .filter(|cell| cell.sort != Sort::ForPrograms)
            .collect();
        let sort = cells.first()?.sort;
        let more = cells.len().saturating_sub(MOST);
        let mut words = cells
            .iter()
            .take(MOST)
            .map(|cell| cell.words.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if more > 0 {
            // Writing into a string cannot fail.
            let _ = write!(words, " and {more} more");
        }
        let long = words.chars().count() > LONG_TEXT_CHARS;
        Some(Cell::new(words, if long { Sort::Long } else { sort }))
    }

    /// A thing inside a thing, by the part that stands for all of it.
    fn stands_for(&self, name: &str, thing: &Map<String, Json>, depth: usize) -> Option<Cell> {
        // {"type": "date", "date": {…}}: what it is says where to look.
        if let Some(Json::String(sort)) = thing.get("type")
            && let Some(inside) = thing.get(sort)
        {
            let cell = self.cell(name, inside, depth + 1)?;
            return Some(if sort == "title" {
                Cell::new(cell.words, Sort::Title)
            } else {
                cell
            });
        }
        // From when until when.
        if let (Some(from), Some(until)) = (thing.get("start"), thing.get("end"))
            && let Some(from) = self.cell(name, from, depth + 1)
            && from.sort == Sort::Date
        {
            let until = self
                .cell(name, until, depth + 1)
                .filter(|until| until.sort == Sort::Date && until.words != from.words);
            return Some(match until {
                Some(until) => Cell::new(format!("{} to {}", from.words, until.words), Sort::Date),
                None => from,
            });
        }
        for part in STANDS_FOR {
            if let Some(cell) = thing
                .get(part)
                .and_then(|inside| self.cell(name, inside, depth + 1))
                && cell.sort != Sort::ForPrograms
            {
                return Some(cell);
            }
        }
        let mut inside = thing.values();
        match (inside.next(), inside.next()) {
            (Some(only), None) => self.cell(name, only, depth + 1),
            _ => None,
        }
    }

    // -----------------------------------------------------------------------
    // Dates
    // -----------------------------------------------------------------------

    /// "2026-12-29" and "2026-12-29T09:00:00Z" as a person says them.
    fn date_words(&self, words: &str) -> Option<String> {
        let shape = words.as_bytes();
        let dated = shape.len() >= 10
            && shape
                .iter()
                .take(10)
                .enumerate()
                .all(|(at, letter)| match at {
                    4 | 7 => *letter == b'-',
                    _ => letter.is_ascii_digit(),
                });
        if !dated {
            return None;
        }
        let (date, time) = words.split_at_checked(10)?;
        if time.is_empty() {
            return Some(self.day(day_of(date)?));
        }
        if !time.starts_with(['T', ' ']) {
            return None;
        }
        if let Ok(moment) = words.replacen(' ', "T", 1).parse::<jiff::Timestamp>() {
            return Some(self.moment(moment.as_millisecond()));
        }
        // A time with no zone is what the clock there showed.
        let clock = time.get(1..6)?;
        let (hour, minute) = clock.split_once(':')?;
        let (hour, minute): (u8, u8) = (hour.parse().ok()?, minute.parse().ok()?);
        Some(self.day_at(day_of(date)?, hour, minute))
    }

    /// A number that counts seconds or milliseconds, in a part whose name says
    /// that it is a time.
    fn counted_moment(&self, name: &str, number: &serde_json::Number) -> Option<String> {
        let name = in_lower_words(name);
        let is_a_time = [
            "at", "time", "date", "due", "created", "updated", "deadline",
        ]
        .iter()
        .any(|word| name.split(' ').any(|part| part == *word));
        let count = number.as_i64().filter(|_| is_a_time)?;
        match count {
            1_000_000_000..=4_000_000_000 => Some(self.moment(count.checked_mul(1_000)?)),
            1_000_000_000_000..=4_000_000_000_000 => Some(self.moment(count)),
            _ => None,
        }
    }

    fn moment(&self, ms: i64) -> String {
        let local = self.zone.local(Timestamp(ms));
        self.day_at(local.days, local.hour, local.minute)
    }

    /// Midnight is how many apps write a day without a time.
    fn day_at(&self, days: i64, hour: u8, minute: u8) -> String {
        if (hour, minute) == (0, 0) {
            self.day(days)
        } else {
            format!("{}, {}", self.day(days), super::clock(hour, minute))
        }
    }

    /// "Tue 29 Dec", with its year when it is not near.
    fn day(&self, days: i64) -> String {
        let (year, month, day) = civil_from_days(days);
        let weekday = crate::Weekday::from_unix_days(days).label();
        let short = |name: &str| name.chars().take(3).collect::<String>();
        let mut words = format!("{} {day} {}", short(weekday), short(month_name(month)));
        if (days - self.now.0.div_euclid(DAY_MS)).abs() > NEAR_DAYS {
            let _ = write!(words, " {year}");
        }
        words
    }
}

fn day_of(date: &str) -> Option<i64> {
    let mut parts = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let days = ((1..=12).contains(&month) && (1..=31).contains(&day))
        .then(|| days_from_civil(year, month, day))?;
    // The 31st of February is no day.
    (civil_from_days(days) == (year, month, day)).then_some(days)
}

/// "1250" stays as it is; a number with a long tail is cut to two places.
fn number_words(number: &serde_json::Number) -> String {
    match number.as_f64() {
        Some(value) if !number.is_i64() && !number.is_u64() => {
            let rounded = format!("{value:.2}");
            rounded
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        }
        _ => number.to_string(),
    }
}

// ---------------------------------------------------------------------------
// What says something, and what does not
// ---------------------------------------------------------------------------

fn in_lower_words(name: &str) -> String {
    as_words(name).to_lowercase()
}

/// Whether a part called `name` is there for programs.
fn is_for_programs(name: &str) -> bool {
    let words = as_words(name);
    let last = words.rsplit(' ').next().unwrap_or_default();
    FOR_PROGRAMS.contains(&words.as_str())
        || matches!(last, "ID" | "IDs" | "address" if words != "address" && !words.contains("email"))
        || matches!(last, "token" | "hash" | "cursor" | "etag")
        || name.starts_with(['_', '$', '@'])
}

fn is_nothing(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::String(words) => words.trim().is_empty(),
        Json::Array(things) => things.is_empty(),
        Json::Object(thing) => thing.is_empty(),
        Json::Bool(_) | Json::Number(_) => false,
    }
}

fn is_a_link(words: &str) -> bool {
    !words.contains(char::is_whitespace)
        && (words.contains("://") || words.starts_with("mailto:") || words.starts_with("www."))
}

/// Whether `words` is a name only a program knows a thing by: long, in one
/// piece, and made of digits and letters mixed.
fn is_a_mark(words: &str) -> bool {
    const SHORTEST: usize = 16;
    if words.len() < SHORTEST
        || !words.bytes().all(|letter| {
            letter.is_ascii_alphanumeric() || matches!(letter, b'-' | b'_' | b'=' | b'+' | b'/')
        })
    {
        return false;
    }
    let digits = words.bytes().filter(u8::is_ascii_digit).count();
    let letters = words.bytes().filter(u8::is_ascii_alphabetic).count();
    let hex = words
        .bytes()
        .all(|letter| letter.is_ascii_hexdigit() || letter == b'-');
    (hex && digits > 0) || (digits >= 3 && letters >= 3) || letters == 0
}

/// Whether `things` is a list of things, and not of words that belong together.
fn holds_things(things: &[Json]) -> bool {
    things
        .iter()
        .any(|thing| thing.is_object() || thing.is_array())
}

fn has_a_title(thing: &Map<String, Json>) -> bool {
    thing.iter().any(|(name, value)| {
        matches!(value, Json::String(words) if !words.trim().is_empty())
            && TITLES.contains(&in_lower_words(name).as_str())
    })
}

/// Whether `thing` holds nothing but something else, by a name that says so.
fn is_wrapping(thing: &Json) -> bool {
    let Some(thing) = thing.as_object() else {
        return false;
    };
    !has_a_title(thing)
        && thing.iter().any(|(name, value)| {
            matches!(value, Json::Array(things) if things.is_empty() || holds_things(things))
                && WRAPS.contains(&in_lower_words(name).as_str())
        })
}

/// The thing in a list whose every entry is `{"node": {…}}`.
fn in_its_node(thing: &Map<String, Json>) -> &Map<String, Json> {
    for name in ["node", "item", "record", "document", "resource"] {
        if let Some(Json::Object(inside)) = thing.get(name)
            && !has_a_title(thing)
        {
            return inside;
        }
    }
    thing
}

fn says_it_worked(parts: &[Part]) -> bool {
    !parts.is_empty()
        && parts.iter().all(|part| {
            let name = in_lower_words(&part.name);
            let words = part.cell.words.to_lowercase();
            matches!(
                name.as_str(),
                "success"
                    | "ok"
                    | "succeeded"
                    | "status"
                    | "acknowledged"
                    | "result"
                    | "updated"
                    | "created"
            ) && matches!(
                words.as_str(),
                "yes"
                    | "ok"
                    | "success"
                    | "succeeded"
                    | "done"
                    | "200"
                    | "201"
                    | "updated"
                    | "created"
            )
        })
}

/// Which of `parts` says what the thing is called.
fn title_among<'a>(parts: impl Iterator<Item = (&'a str, &'a Cell)>) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (at, (name, cell)) in parts.enumerate() {
        let sure = if cell.sort == Sort::Title {
            0
        } else {
            let name = in_lower_words(name);
            match TITLES.iter().position(|title| *title == name) {
                Some(place) if matches!(cell.sort, Sort::Words | Sort::Long) => place + 1,
                Some(_) | None => continue,
            }
        };
        if best.is_none_or(|(_, before)| sure < before) {
            best = Some((at, sure));
        }
    }
    best.map(|(at, _)| at)
}

/// How much a column called `name` says, before how much of it is filled in.
fn says(name: &str, sort: Sort) -> u32 {
    let name = in_lower_words(name);
    let has = |words: &[&str]| {
        words
            .iter()
            .any(|word| name.split(' ').any(|part| part == *word))
    };
    let by_name = if has(&["due", "deadline", "when", "start", "starts", "duedate"]) {
        70
    } else if has(&[
        "status",
        "state",
        "stage",
        "done",
        "completed",
        "complete",
        "checked",
        "paid",
    ]) {
        60
    } else if has(&["priority", "urgent"]) {
        50
    } else if has(&[
        "assignee",
        "assignees",
        "assigned",
        "owner",
        "from",
        "sender",
        "author",
        "who",
        "organizer",
        "person",
    ]) {
        48
    } else if has(&["amount", "total", "price", "cost", "balance", "quantity"]) {
        46
    } else if has(&[
        "email", "phone", "company", "customer", "project", "location", "place", "where",
    ]) {
        42
    } else if has(&["created", "updated", "modified", "edited", "changed"]) {
        12
    } else {
        0
    };
    let by_sort = match sort {
        Sort::Title => 45,
        Sort::Date => 40,
        Sort::Words => 25,
        Sort::YesNo => 22,
        Sort::Number => 20,
        Sort::Long => 8,
        Sort::ForPrograms => 1,
    };
    // A long text says little in a table, whatever it is called.
    if by_name == 0 || matches!(sort, Sort::Long | Sort::ForPrograms) {
        by_sort
    } else {
        by_name
    }
}

/// The names of the few columns that say the most about `rows`: first what each
/// is called, then the rest by how much they say.
fn columns_of(rows: &[Vec<Part>]) -> Vec<String> {
    /// How often a column is filled in, and what it holds most of.
    struct Column<'a> {
        name: &'a str,
        filled: usize,
        sample: &'a Cell,
    }
    let mut columns: Vec<Column<'_>> = Vec::new();
    for part in rows.iter().flatten() {
        match columns.iter_mut().find(|column| column.name == part.name) {
            Some(column) => {
                column.filled += 1;
                // One long text is enough to make the column long.
                if part.cell.sort == Sort::Long {
                    column.sample = &part.cell;
                }
            }
            None => columns.push(Column {
                name: &part.name,
                filled: 1,
                sample: &part.cell,
            }),
        }
    }
    let title = title_among(columns.iter().map(|column| (column.name, column.sample)));
    let mut kept: Vec<String> = title
        .map(|at| columns.remove(at).name.to_owned())
        .into_iter()
        .collect();
    let most = u32::try_from(rows.len().max(1)).unwrap_or(u32::MAX);
    let worth = |column: &Column<'_>| {
        let filled = u32::try_from(column.filled).unwrap_or(u32::MAX);
        says(column.name, column.sample.sort) * filled.min(most) * 100 / most
    };
    columns.sort_by_key(|column| std::cmp::Reverse(worth(column)));
    // Which columns there are goes by how much of each is filled in. Their order
    // does not: when something is due stands before whether it is done.
    let mut others: Vec<&Column<'_>> = columns
        .iter()
        .filter(|column| worth(column) >= 1_000 || kept_none(title))
        .take(MAX_COLUMNS - kept.len())
        .collect();
    others.sort_by_key(|column| std::cmp::Reverse(says(column.name, column.sample.sort)));
    kept.extend(others.into_iter().map(|column| column.name.to_owned()));
    kept
}

/// With nothing that names a thing, whatever there is has to do.
const fn kept_none(title: Option<usize>) -> bool {
    title.is_none()
}

/// What a column or a part is called for a person. A name somebody chose stays
/// as it is.
fn friendly(name: &str) -> String {
    if name.contains(' ') || name.starts_with(char::is_uppercase) {
        return shortened(on_one_line(name.trim()).trim(), 40);
    }
    let words = as_words(name);
    let words = ["is ", "has "]
        .iter()
        .find_map(|lead| words.strip_prefix(lead))
        .unwrap_or(&words);
    let words = match words {
        "due date" | "duedate" | "due on" | "due at" => "due",
        "start date" | "start time" | "starts at" => "start",
        "end date" | "end time" | "ends at" => "end",
        "created at" | "created on" => "created",
        "updated at" | "updated on" | "modified at" => "changed",
        "display name" | "full name" => "name",
        words => words,
    };
    shortened(&capitalised(&on_one_line(words)), 40)
}

#[cfg(test)]
mod tests;
