//! Tool calls a coding model wrote as text instead of making them.
//!
//! Chat has the same rescue ([`crate::tool_calls`]), but its rule does not fit a
//! coding helper. A coding call can carry a whole file, so it is long, and the file
//! can hold anything: lines that look like parameters, JSON, even another call. And
//! it changes files and runs commands, so a guess is worse than nothing. Here a call
//! is taken only when it can be read in exactly one way:
//!
//! - it ends the reply, and every mark that closes it is there, so a call that was cut
//!   off part-way is never run;
//! - it is not quoted: not in a code block inside an answer, not indented as one, not
//!   introduced as an example or as what something says, not repeated from what the
//!   model was given to read, and not what the person asked to be shown;
//! - no part of it could also be read as the start of another part or another call.
//!
//! Anything else stays text. A call taken here is an ordinary call from then on: the
//! project's rules and the approval card decide whether it runs.

use serde_json::{Map, Value};

use crate::tool_calls::{
    TextToolCall, XML_FUNCTION, XML_PARAMETER, json_call, line_starts, opens_text_tool_call,
    strip_wrappers,
};

/// The most one call may hold: a whole source file with room to spare.
pub const MAX_CALL_BYTES: usize = 512 * 1024;
/// A coding helper explains itself at more length before a call than a chat helper;
/// anything longer than this is an answer.
const MAX_LEAD_IN_CHARS: usize = 4_000;

const PARAMETER_END: &str = "</parameter>";
const FUNCTION_END: &str = "</function>";
const CALL_START: &str = "<tool_call>";
const CALL_END: &str = "</tool_call>";

/// Words that introduce a quoted call rather than a real one.
const EXAMPLE_WORDS: [&str; 8] = [
    "for example",
    "for instance",
    "an example",
    "example:",
    "e.g.",
    "looks like this",
    "look like this",
    "would look like",
];

/// Words that introduce what a file, a page or a person says.
const REPORTING_WORDS: [&str; 10] = [
    " says",
    " said",
    " reads",
    " states",
    " contains",
    " shows",
    "ends with",
    "starts with",
    "this text",
    "the following",
];

/// Words of a model that is about to do something itself.
const OWN_WORDS: [&str; 8] = [
    "let me",
    "let's",
    "i'll",
    "i will",
    "i need",
    "i'm going",
    "now i",
    "i can",
];

/// How other open models mark a call. What follows the mark is read by the service
/// adapter; where one may stand is decided here, as for any other.
const OTHER_MARKS: [&str; 6] = [
    "<|python_tag|>",
    "[TOOL_CALLS]",
    "<|tool_call>",
    "<|action_start|>",
    "<\u{ff5c}tool\u{2581}calls\u{2581}begin\u{ff5c}>",
    "<\u{ff5c}tool\u{2581}call\u{2581}begin\u{ff5c}>",
];

/// What the model had in front of it when it wrote its reply.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Given {
    /// What the person asked last.
    pub asked: String,
    /// Everything else it was given: files it read, pages, messages.
    pub read: Vec<String>,
}

/// A tool the model was offered: its name and the schema of its arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct OfferedTool {
    pub name: String,
    /// The JSON schema of the arguments, when the tool describes them.
    pub arguments: Option<Value>,
}

impl OfferedTool {
    fn property(&self, key: &str) -> Option<&Value> {
        self.arguments.as_ref()?.get("properties")?.get(key)
    }

    /// Whether the tool says which arguments it takes.
    fn describes_arguments(&self) -> bool {
        self.arguments
            .as_ref()
            .and_then(|schema| schema.get("properties"))
            .is_some_and(Value::is_object)
    }
}

/// Byte offset of the first line at or after `from` where a call could begin.
pub fn call_start(text: &str, from: usize) -> Option<usize> {
    line_starts(text)
        .filter(|&start| start >= from)
        .find(|&start| {
            let line = &text[start..];
            let trimmed = line.trim_start_matches(' ');
            !trimmed.is_empty()
            && !trimmed.starts_with(['\n', '\r', '\t'])
            // Four spaces make a Markdown code block: the call is shown, not made.
            && line.len() - trimmed.len() < 4
            // A fence after some words is a quote; a reply that is nothing but a
            // fenced call is how some models make one.
            && (text[..start].trim().is_empty() || !trimmed.starts_with('`'))
            && opens_call(trimmed)
                && !in_code_block(&text[..start])
        })
}

/// Whether `trimmed` opens the way a call does, as far as it goes.
fn opens_call(trimmed: &str) -> bool {
    opens_text_tool_call(trimmed)
        || OTHER_MARKS
            .iter()
            .any(|mark| trimmed.starts_with(mark) || mark.starts_with(trimmed))
}

/// Whether a call is written with a mark only the service adapter reads.
pub fn has_other_mark(written: &str) -> bool {
    OTHER_MARKS.iter().any(|mark| written.starts_with(mark))
}

/// Whether a code block opened in `text` is still open at its end.
fn in_code_block(text: &str) -> bool {
    let mut open: Option<&str> = None;
    for line in text.lines() {
        let line = line.trim_start();
        let Some(fence) = ["```", "~~~"]
            .into_iter()
            .find(|fence| line.starts_with(fence))
        else {
            continue;
        };
        match open {
            None => open = Some(fence),
            Some(opened) if opened == fence => open = None,
            Some(_) => {}
        }
    }
    open.is_some()
}

/// Whether what begins at a [`call_start`] could still become a call as more of it
/// arrives.
pub fn may_be_call(tail: &str) -> bool {
    tail.len() <= MAX_CALL_BYTES && opens_call(tail.trim_start())
}

/// What stands from `start` (a [`call_start`]) to the end of `text`, a finished reply,
/// when the model wrote it as its own and not to show it.
pub fn own_words<'t>(
    text: &'t str,
    start: usize,
    offered: &[OfferedTool],
    given: &Given,
) -> Option<&'t str> {
    let (lead_in, written) = (text.get(..start)?, text.get(start..)?.trim());
    let shown = written.len() > MAX_CALL_BYTES
        || lead_in.chars().count() > MAX_LEAD_IN_CHARS
        || introduces_quote(lead_in)
        || (lead_in.trim().is_empty() && asks_to_see_one(&given.asked, offered))
        || std::iter::once(&given.asked)
            .chain(&given.read)
            .any(|source| repeats(written, source));
    (!shown).then_some(written)
}

/// The calls that make up `written` ([`own_words`]), when they can be read in exactly
/// one way.
pub fn read_calls(written: &str, offered: &[OfferedTool]) -> Option<Vec<TextToolCall>> {
    if let Some(bodies) = json_bodies(written) {
        return bodies
            .into_iter()
            .map(|body| json_call(body, offered.iter().map(|tool| tool.name.as_str()), true))
            .collect();
    }
    let body = written
        .strip_prefix(CALL_START)
        .unwrap_or(written)
        .trim_start();
    if body.starts_with(XML_FUNCTION) {
        return marked_call(body, offered).map(|call| vec![call]);
    }
    // JSON closes itself: a call that was cut off does not parse.
    let body = body.strip_suffix(CALL_END).unwrap_or(body).trim_end();
    json_call(body, offered.iter().map(|tool| tool.name.as_str()), true).map(|call| vec![call])
}

/// The JSON of one or more calls, each between its own marks. JSON says where it ends,
/// so a mark inside a file's text is never taken for the end of a call.
fn json_bodies(written: &str) -> Option<Vec<&str>> {
    let mut bodies = Vec::new();
    let mut rest = written;
    while !rest.is_empty() {
        let body = rest.strip_prefix(CALL_START)?.trim_start();
        let mut values = serde_json::Deserializer::from_str(body).into_iter::<Value>();
        values.next()?.ok()?;
        let (json, after) = body.split_at(values.byte_offset());
        bodies.push(json);
        rest = after.trim_start().strip_prefix(CALL_END)?.trim_start();
    }
    Some(bodies)
}

/// Whether the person asked to be shown a call, so that a reply which is nothing but
/// one is the answer.
fn asks_to_see_one(asked: &str, offered: &[OfferedTool]) -> bool {
    const A_CALL: [&str; 4] = ["tool call", "tool-call", "tool_call", "function call"];
    const SHOWN: [&str; 7] = [
        "show",
        "example",
        "look like",
        "as json",
        "in json",
        "print",
        "write out",
    ];
    let asked = asked.to_lowercase();
    SHOWN.iter().any(|words| asked.contains(words))
        && (A_CALL.iter().any(|words| asked.contains(words))
            // A name such as `run_command` is nobody's everyday word.
            || offered
                .iter()
                .any(|tool| tool.name.contains('_') && asked.contains(&tool.name.to_lowercase())))
}

/// Whether `written` stands in `source` too: laid out in any way, or line by line with
/// something before each line, as a numbered file or a quoted message has.
fn repeats(written: &str, source: &str) -> bool {
    let written = written.strip_prefix(CALL_START).unwrap_or(written);
    let written = written.strip_suffix(CALL_END).unwrap_or(written).trim();
    let written = strip_wrappers(written).unwrap_or(written);
    let solid = |text: &str| -> String { text.split_whitespace().collect() };
    let mut source_lines = source.lines();
    solid(source).contains(&solid(written))
        || written
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .all(|line| source_lines.any(|given| given.trim_end().ends_with(line)))
}

/// Whether the last words before a call present it as an example, or as what something
/// else says.
fn introduces_quote(lead_in: &str) -> bool {
    let Some(line) = lead_in.lines().rev().find(|line| !line.trim().is_empty()) else {
        return false;
    };
    let line = line.trim().to_lowercase().replace('\u{2019}', "'");
    let has = |words: &[&str]| words.iter().any(|words| line.contains(words));
    has(&EXAMPLE_WORDS)
        // "Let me see what the file says:" leads to a step, "The file says:" to a quote.
        || (line.ends_with(':') && has(&REPORTING_WORDS) && !has(&OWN_WORDS))
}

/// Qwen 3 Coder's own format:
/// `<function=NAME><parameter=KEY>VALUE</parameter>…</function></tool_call>`.
fn marked_call(body: &str, offered: &[OfferedTool]) -> Option<TextToolCall> {
    let (name, rest) = body.strip_prefix(XML_FUNCTION)?.split_once('>')?;
    let tool = offered.iter().find(|tool| tool.name == name.trim())?;
    // At least one mark must say the call is over.
    let closed = rest.strip_suffix(CALL_END);
    let rest = closed.unwrap_or(rest).trim_end();
    let mut rest = match (rest.strip_suffix(FUNCTION_END), closed) {
        (Some(rest), _) => rest,
        (None, Some(_)) => rest,
        (None, None) => return None,
    };
    let mut args = Map::new();
    while !rest.trim().is_empty() {
        let (key, after) = rest
            .trim_start()
            .strip_prefix(XML_PARAMETER)?
            .split_once('>')?;
        let key = key.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            return None;
        }
        // A part this tool does not have, or has already been given, means the marks
        // belong to a file's own text: where the file ends can only be guessed.
        if args.contains_key(key) || (tool.describes_arguments() && tool.property(key).is_none()) {
            return None;
        }
        let (value, next) = parameter(after)?;
        if holds_another_call(value, offered) {
            return None;
        }
        args.insert(key.to_owned(), typed(value, tool.property(key)));
        rest = next;
    }
    Some(TextToolCall {
        name: tool.name.clone(),
        args: Value::Object(args),
    })
}

/// One parameter's value, and what follows it. `None` when its end is not certain.
fn parameter(after: &str) -> Option<(&str, &str)> {
    for (at, _) in after.match_indices(PARAMETER_END) {
        let next = &after[at + PARAMETER_END.len()..];
        let following = next.trim_start();
        if following.is_empty() || following.starts_with(XML_PARAMETER) {
            return Some((&after[..at], next));
        }
        // Another call ends in here: two calls, or a file that shows one.
        if following.starts_with(FUNCTION_END) || following.starts_with(CALL_END) {
            return None;
        }
        // Otherwise the file itself contains the mark.
    }
    // The model dropped the mark that closes its last value. One line is all of it;
    // a longer value may have lost its end.
    let value = after.trim();
    (!value.contains('\n') && !value.contains(XML_PARAMETER)).then_some((value, ""))
}

fn holds_another_call(value: &str, offered: &[OfferedTool]) -> bool {
    value.contains(CALL_START)
        || value
            .match_indices(XML_FUNCTION)
            .filter_map(|(at, _)| value[at + XML_FUNCTION.len()..].split_once('>'))
            .any(|(name, _)| offered.iter().any(|tool| tool.name == name.trim()))
}

/// The value as the tool takes it. Text stays exactly as written, so a file that is
/// JSON stays a file and indentation is kept; only the line breaks that set the value
/// apart from its marks go.
fn typed(value: &str, schema: Option<&Value>) -> Value {
    let kind = schema
        .and_then(|schema| schema.get("type"))
        .and_then(Value::as_str);
    if kind != Some("string")
        && let Ok(parsed) = serde_json::from_str::<Value>(value.trim())
        && !parsed.is_string()
    {
        return parsed;
    }
    let text = value
        .strip_prefix("\r\n")
        .or_else(|| value.strip_prefix('\n'))
        .unwrap_or(value);
    let text = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    Value::String(text.to_owned())
}

#[cfg(test)]
#[path = "text_calls_tests.rs"]
mod tests;
