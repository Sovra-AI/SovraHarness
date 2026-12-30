//! Recovering tool calls that a model wrote as text.
//!
//! Small local models (Qwen 2.5 Coder on Ollama, for example) often answer a
//! tool-calling request with the call printed as JSON instead of a structured
//! call. Left alone, nothing runs and the user sees raw JSON. A reply is turned
//! into a call only when the *whole* reply is one JSON call and it names a tool
//! that was actually offered, so prose that merely contains JSON is never run.

use serde_json::{Map, Value};

/// One recovered call: the offered tool's name and its JSON object arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct TextToolCall {
    pub name: String,
    pub args: Value,
}

/// The call `text` spells out, if it is nothing but a call to one of `offered`.
///
/// Accepts a bare JSON object, the same inside a Markdown code fence or
/// `<tool_call>` tags or one of their other names ([`TAGS`]), or a one-element
/// array of it. Arguments may sit under
/// `arguments`, `parameters` or `args`, as an object or a JSON-encoded string;
/// the OpenAI-style `{"function": {...}}` wrapper is unwrapped.
pub fn parse_text_tool_call<'a>(
    text: &str,
    offered: impl IntoIterator<Item = &'a str>,
) -> Option<TextToolCall> {
    let offered: Vec<&str> = offered.into_iter().collect();
    if let Some(call) = xml_call(text.trim()) {
        return offered.contains(&call.name.as_str()).then_some(call);
    }
    json_call(text, offered, false)
}

/// The JSON forms of [`parse_text_tool_call`]. With `says_arguments`, an object that
/// has a tool's name but no arguments is data, not a call.
pub(crate) fn json_call<'a>(
    text: &str,
    offered: impl IntoIterator<Item = &'a str>,
    says_arguments: bool,
) -> Option<TextToolCall> {
    let body = strip_wrappers(text.trim())?;
    call_in(serde_json::from_str(body).ok()?, offered, says_arguments)
}

/// The call to one of `offered` that `value` is.
fn call_in<'a>(
    value: Value,
    offered: impl IntoIterator<Item = &'a str>,
    says_arguments: bool,
) -> Option<TextToolCall> {
    let object = match value {
        Value::Object(object) => object,
        Value::Array(mut items) if items.len() == 1 => match items.pop() {
            Some(Value::Object(object)) => object,
            _ => return None,
        },
        _ => return None,
    };
    let object = match object.get("function") {
        Some(Value::Object(inner)) if !object.contains_key("name") => inner.clone(),
        _ => object,
    };
    let name = object.get("name")?.as_str()?.trim();
    if !offered.into_iter().any(|tool| tool == name) {
        return None;
    }
    if says_arguments && !ARGUMENT_KEYS.iter().any(|key| object.contains_key(*key)) {
        return None;
    }
    let args = arguments(&object)?;
    Some(TextToolCall {
        name: name.to_owned(),
        args,
    })
}

/// A lead-in longer than this is an answer that mentions JSON, not a call.
const MAX_LEAD_IN_CHARS: usize = 600;
/// Tool arguments are small; a longer block is content (code, data), not a call.
const MAX_CALL_CHARS: usize = 4_000;
/// What a model puts around a call. Qwen 2.5 Coder writes its own call in the
/// tags its answer would come in.
const TAGS: [(&str, &str); 4] = [
    ("<tool_call>", "</tool_call>"),
    ("<tool_response>", "</tool_response>"),
    ("<function_call>", "</function_call>"),
    ("<tools>", "</tools>"),
];

/// True when `tail` could still become a call once more of it streams in, so a
/// streaming adapter should keep holding it back instead of showing it.
pub fn may_be_text_tool_call(tail: &str) -> bool {
    let trimmed = tail.trim_start();
    trimmed.len() <= MAX_CALL_CHARS && opens_text_tool_call(trimmed)
}

/// Whether `trimmed` opens the way a call does, as far as it goes.
pub(crate) fn opens_text_tool_call(trimmed: &str) -> bool {
    let body = if let Some(fenced) = trimmed.strip_prefix("```") {
        // Only an untagged or `json` fence can hold a call; ```rust is code.
        match fenced.split_once('\n') {
            Some((info, rest)) if matches!(info.trim(), "" | "json") => rest,
            Some(_) => return false,
            None => return "json".starts_with(fenced.trim()),
        }
    } else if let Some(rest) = TAGS.iter().find_map(|(open, _)| trimmed.strip_prefix(open)) {
        rest
    } else if TAGS.iter().any(|(open, _)| open.starts_with(trimmed)) || "```".starts_with(trimmed) {
        return true;
    } else {
        trimmed
    };
    json_call_prefix(body) || xml_call_prefix(body)
}

/// True while `body` still reads like the opening of `<function=`.
fn xml_call_prefix(body: &str) -> bool {
    let body = body.trim_start();
    body.starts_with(XML_FUNCTION) || XML_FUNCTION.starts_with(body)
}

pub(crate) const XML_FUNCTION: &str = "<function=";
pub(crate) const XML_PARAMETER: &str = "<parameter=";

/// Qwen 3 Coder's own call format, also when the model drops closing tags:
/// `<tool_call><function=NAME><parameter=KEY>VALUE</parameter></function></tool_call>`.
/// A value that parses as JSON (a number, list or object) keeps that type.
fn xml_call(text: &str) -> Option<TextToolCall> {
    let text = text
        .strip_prefix("<tool_call>")
        .unwrap_or(text)
        .trim_start();
    let text = text.strip_suffix("</tool_call>").unwrap_or(text).trim_end();
    let text = text.strip_suffix("</function>").unwrap_or(text);
    let rest = text.strip_prefix(XML_FUNCTION)?;
    let (name, mut rest) = rest.split_once('>')?;
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let mut args = Map::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let after = rest.strip_prefix(XML_PARAMETER)?;
        let (key, after) = after.split_once('>')?;
        let end = [after.find("</parameter>"), after.find(XML_PARAMETER)]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(after.len());
        let raw = after[..end].trim();
        let value = serde_json::from_str(raw)
            .ok()
            .filter(|v: &Value| !v.is_string())
            .unwrap_or_else(|| Value::String(raw.to_owned()));
        args.insert(key.trim().to_owned(), value);
        rest = after[end..]
            .strip_prefix("</parameter>")
            .unwrap_or(&after[end..]);
    }
    Some(TextToolCall {
        name: name.to_owned(),
        args: Value::Object(args),
    })
}

/// Byte offset of the earliest line at or after `from` where a text call
/// could begin, if any. Inline braces in prose (`use {x}`) never qualify.
pub fn text_tool_call_start(text: &str, from: usize) -> Option<usize> {
    line_starts(text)
        .filter(|&start| start >= from)
        .find(|&start| {
            let line = text[start..].trim_start_matches([' ', '\t']);
            !line.is_empty() && !line.starts_with(['\n', '\r']) && may_be_text_tool_call(line)
        })
}

/// Where `text` ends with the opening of a call and nothing in it: one of the [`TAGS`],
/// alone, with its closing tag, or either of them cut off half way. It can still become
/// a call, or words about such a tag, once more of it streams in.
pub fn empty_call_start(text: &str) -> Option<usize> {
    let is_one = |tail: &str| {
        TAGS.iter()
            .any(|(open, close)| match tail.strip_prefix(open) {
                Some(rest) => close.starts_with(rest.trim_start()),
                None => open.starts_with(tail),
            })
    };
    let body = text.trim_end();
    body.rmatch_indices('<')
        .take(2)
        .map(|(start, _)| start)
        .find(|&start| is_one(&body[start..]))
}

/// What stands before the empty calls a finished reply ends with, or `None` when it ends
/// with none. A model that meant to call something and stopped leaves such a tag behind.
/// Words about one stay: in code, or as a part of a sentence.
pub fn before_an_empty_call(text: &str) -> Option<&str> {
    let mut before = None;
    let mut rest = text;
    while let Some(start) = empty_call_start(rest) {
        let is_whole = TAGS.iter().any(|(open, _)| rest[start..].starts_with(open));
        if !is_left_behind(&rest[..start], is_whole) {
            break;
        }
        rest = rest[..start].trim_end();
        before = Some(rest);
    }
    before
}

/// Whether a tag after `before` belongs to no sentence and to no code. `is_whole` is
/// false for one that was cut off, which may as well be a "less than".
fn is_left_behind(before: &str, is_whole: bool) -> bool {
    let is_fence = |line: &str| line.trim_start().starts_with("```");
    if before.lines().filter(|line| is_fence(line)).count() % 2 == 1 {
        return false;
    }
    let line = before.rsplit('\n').next().unwrap_or_default();
    if line.trim().is_empty() || is_fence(line) {
        return true;
    }
    if line.matches('`').count() % 2 == 1 {
        return false;
    }
    let said = line.trim_end();
    let is_ended = said
        .trim_end_matches([')', '"', '\'', '*', '_', '”', '’', '»'])
        .ends_with(['.', '!', '?', '…', '。', '！', '？', '؟', '۔', '।']);
    // Nobody writes about a tag without a space before it, unless a mark opens there.
    let is_glued = || {
        let word = said.rsplit(char::is_whitespace).next().unwrap_or_default();
        said.len() == line.len()
            && word.contains(|letter: char| {
                !letter.is_ascii_punctuation() && !['“', '‘', '«', '„'].contains(&letter)
            })
    };
    is_ended || (is_whole && is_glued())
}

/// True while `body` still reads like the opening of `{"name"…` or `{"function"…`.
fn json_call_prefix(body: &str) -> bool {
    let compact: String = body
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(13)
        .collect();
    ["{\"name\"", "{\"function\"", "[{\"name\"", "[{\"function\""]
        .iter()
        .any(|opening| opening.starts_with(compact.as_str()) || compact.starts_with(opening))
}

/// The call a reply opens with, when it stands in tags of its own and more was
/// written after them. A model that goes on without waiting for the answer has
/// made up what follows.
fn tagged_call(text: &str) -> Option<&str> {
    let text = text.trim_start();
    TAGS.iter().find_map(|(open, close)| {
        let end = text.starts_with(open).then(|| text.find(close))??;
        text.get(..end + close.len())
    })
}

/// A reply that ends with one call to an offered tool, after at most a short
/// lead-in sentence: returns the lead-in's byte length and the call. So does
/// one that opens with a call in tags, whatever comes after it.
pub fn split_text_tool_call(text: &str, offered: &[&str]) -> Option<(usize, TextToolCall)> {
    line_starts(text)
        .take_while(|&start| text[..start].chars().count() <= MAX_LEAD_IN_CHARS)
        // Blank lines are part of the lead-in, so the call starts where its text does.
        .filter(|&start| {
            !text[start..]
                .trim_start_matches([' ', '\t'])
                .starts_with(['\n', '\r'])
        })
        .find_map(|start| {
            parse_text_tool_call(&text[start..], offered.iter().copied()).map(|call| (start, call))
        })
        .or_else(|| {
            let call = parse_text_tool_call(tagged_call(text)?, offered.iter().copied())?;
            Some((0, call))
        })
}

/// As [`split_text_tool_call`], and more forgiving: for a turn that has only tools
/// which check the whole of a call before they do anything, and `text` that is the
/// whole of a reply. Small models end such a call without its last braces, mix up the
/// ones that close a long list, write on after it, or write what goes into it and not
/// the call.
///
/// `known_by` names, for a tool, the one part of its arguments no other tool has:
/// `[("lines", "make_a_plan")]`. `beside` names parts that stand next to such a one and
/// nowhere deeper.
pub fn split_loose_tool_call(
    text: &str,
    offered: &[&str],
    known_by: &[(&str, &str)],
    beside: &[&str],
) -> Option<(usize, TextToolCall)> {
    let whole = split_text_tool_call(text, offered);
    // A call that says nothing may have it beside the name of the tool.
    let says_nothing =
        |(_, call): &(usize, TextToolCall)| call.args.as_object().is_some_and(Map::is_empty);
    if whole.as_ref().is_some_and(|call| !says_nothing(call)) {
        return whole;
    }
    let loose = || {
        line_starts(text)
            .take_while(|&start| text[..start].chars().count() <= MAX_LEAD_IN_CHARS)
            .filter(|&start| {
                !text[start..]
                    .trim_start_matches([' ', '\t'])
                    .starts_with(['\n', '\r'])
            })
            .find_map(|start| {
                let value = first_object(&text[start..], known_by, beside)?;
                loose_call(value, offered, known_by).map(|call| (start, call))
            })
    };
    loose().or(whole)
}

/// The JSON object `text` opens with, in marks or not, whatever is written after it.
/// The braces it was not closed with are added, unless it stops inside a text, and
/// those that were mixed up are put right where that is certain.
fn first_object(text: &str, known_by: &[(&str, &str)], beside: &[&str]) -> Option<Value> {
    let mut body = text.trim_start();
    for (open, _) in TAGS {
        body = body.strip_prefix(open).unwrap_or(body).trim_start();
    }
    if let Some(fenced) = body.strip_prefix("```") {
        let (info, rest) = fenced.split_once('\n')?;
        body = matches!(info.trim(), "" | "json")
            .then_some(rest)?
            .trim_start();
    }
    if !body.starts_with('{') {
        return None;
    }
    let first = serde_json::Deserializer::from_str(body)
        .into_iter::<Value>()
        .next();
    let read = match first? {
        Ok(value) => return Some(value),
        Err(error) if error.is_eof() => closed(body),
        // The marks around it end where its braces are missing.
        Err(_) => {
            let marks = TAGS.map(|(_, close)| close);
            let ends = marks.into_iter().chain(["```"]);
            ends.filter_map(|close| body.rfind(close))
                .min()
                .and_then(|end| closed(&body[..end]))
        }
    };
    read.or_else(|| closed_where_it_belongs(body, known_by, beside))
}

/// `body` with the closing brackets it should have where they are mixed up: `]}}]}` for
/// `]}]}}`. That is only done where what comes next says how much is closed there: nothing
/// more, or a part that stands beside the list the tool is known by. In between, another
/// item could belong to more than one list, so such a call is not read.
fn closed_where_it_belongs(
    body: &str,
    known_by: &[(&str, &str)],
    beside: &[&str],
) -> Option<Value> {
    /// What is open, and whether it holds the list a tool is known by.
    struct Open {
        close: char,
        holds_the_list: bool,
    }
    /// The text `rest` opens with, and what comes after it.
    fn text_at(rest: &str) -> Option<(&str, &str)> {
        let inside = rest.strip_prefix('"')?;
        let mut escaped = false;
        let end = inside.find(|letter: char| {
            let ends = letter == '"' && !escaped;
            escaped = letter == '\\' && !escaped;
            ends
        })?;
        Some((&inside[..end], &inside[end + 1..]))
    }
    /// The name `rest` opens with, when that is the name of a part.
    fn part_at(rest: &str) -> Option<&str> {
        let (name, after) = text_at(rest.trim_start())?;
        after.trim_start().starts_with(':').then_some(name)
    }

    let mut open: Vec<Open> = Vec::new();
    let mut whole = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(letter) = rest.chars().next() {
        let after = &rest[letter.len_utf8()..];
        match letter {
            '"' => {
                if let Some(name) = part_at(rest)
                    && known_by.iter().any(|(part, _)| *part == name)
                {
                    open.last_mut()?.holds_the_list = true;
                }
                let (_, next) = text_at(rest)?;
                whole.push_str(&rest[..rest.len() - next.len()]);
                rest = next;
                continue;
            }
            '{' | '[' => open.push(Open {
                close: if letter == '{' { '}' } else { ']' },
                holds_the_list: false,
            }),
            '}' | ']' if open.last().is_some_and(|open| open.close == letter) => {
                open.pop();
                if open.is_empty() {
                    whole.push(letter);
                    break;
                }
            }
            '}' | ']' => {
                // Mixed up from here to the next thing that is no bracket.
                rest = rest.trim_start_matches(|next: char| {
                    matches!(next, '}' | ']') || next.is_whitespace()
                });
                let goes_on = rest.starts_with([',', ':', '"', '{', '[']);
                let is_beside = rest
                    .strip_prefix(',')
                    .and_then(part_at)
                    .is_some_and(|name| beside.contains(&name));
                match (goes_on, is_beside) {
                    (false, _) => break,
                    (true, true) => continue,
                    (true, false) => return None,
                }
            }
            ',' if part_at(after).is_some_and(|name| beside.contains(&name)) => {
                // Before the list there is nothing to close yet.
                if let Some(holds) = open.iter().rposition(|open| open.holds_the_list) {
                    whole.extend(open.drain(holds + 1..).rev().map(|open| open.close));
                }
            }
            _ => {}
        }
        whole.push(letter);
        rest = after;
    }
    whole.extend(open.into_iter().rev().map(|open| open.close));
    serde_json::from_str(&whole).ok()
}

/// `body` with the brackets it was left open with.
fn closed(body: &str) -> Option<Value> {
    let mut open = Vec::new();
    let (mut in_text, mut escaped) = (false, false);
    for letter in body.chars() {
        match letter {
            _ if escaped => escaped = false,
            '\\' if in_text => escaped = true,
            '"' => in_text = !in_text,
            _ if in_text => {}
            '{' => open.push('}'),
            '[' => open.push(']'),
            '}' | ']' if open.pop() != Some(letter) => return None,
            _ => {}
        }
    }
    if in_text {
        return None;
    }
    let mut whole = body.trim_end().to_owned();
    whole.extend(open.into_iter().rev());
    serde_json::from_str(&whole).ok()
}

fn loose_call(value: Value, offered: &[&str], known_by: &[(&str, &str)]) -> Option<TextToolCall> {
    let Value::Object(mut parts) = value else {
        return None;
    };
    // {"name":"Count my invoices","arguments":{"steps":[…]}}: no tool has a name with
    // spaces, so this is the name of what is made.
    let title = parts
        .get("name")
        .filter(|name| {
            name.as_str()
                .is_some_and(|name| name.trim().contains(char::is_whitespace))
        })
        .cloned();
    if let Some(title) = title
        && ARGUMENT_KEYS.iter().any(|key| parts.contains_key(*key))
        && let Some(Value::Object(mut inside)) = arguments(&parts)
    {
        inside.entry("name").or_insert(title);
        parts = inside;
    }
    let named = parts
        .get("name")
        .and_then(Value::as_str)
        .and_then(|name| offered.iter().find(|tool| **tool == name.trim()));
    if let Some(tool) = named {
        // {"name":"make_a_plan","arguments":["One line","Another"]}
        let listed = ARGUMENT_KEYS
            .iter()
            .find(|key| parts.get(**key).is_some_and(Value::is_array));
        if let Some(key) = listed
            && let Some((part, _)) = known_by.iter().find(|(_, of)| of == tool)
        {
            let items = parts.remove(*key)?;
            return Some(TextToolCall {
                name: (*tool).to_owned(),
                args: Value::Object(Map::from_iter([((*part).to_owned(), items)])),
            });
        }
        // With no arguments under any name, they may stand beside the tool's.
        if ARGUMENT_KEYS.iter().any(|key| parts.contains_key(*key)) {
            return call_in(Value::Object(parts), offered.iter().copied(), true);
        }
        parts.remove("name");
    } else if parts.contains_key("function")
        || ARGUMENT_KEYS.iter().any(|key| parts.contains_key(*key))
    {
        return call_in(Value::Object(parts), offered.iter().copied(), true);
    }
    // Only what goes into a call: {"lines":["One line","Another"]}
    let (_, tool) = known_by
        .iter()
        .find(|(part, tool)| parts.contains_key(*part) && offered.contains(tool))?;
    if named.is_some_and(|named| named != tool) {
        return None;
    }
    Some(TextToolCall {
        name: (*tool).to_owned(),
        args: Value::Object(parts),
    })
}

pub(crate) fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(index, _)| index + 1))
}

pub(crate) fn strip_wrappers(text: &str) -> Option<&str> {
    let text = TAGS
        .iter()
        .find_map(|(open, close)| text.strip_prefix(open)?.strip_suffix(close))
        .map_or(text, str::trim);
    if let Some(fenced) = text.strip_prefix("```") {
        let fenced = fenced.strip_suffix("```")?;
        // Drop an info string such as `json` on the opening fence line.
        let body = fenced.split_once('\n').map_or(fenced, |(first, rest)| {
            if first.trim().chars().all(|c| c.is_ascii_alphanumeric()) {
                rest
            } else {
                fenced
            }
        });
        return Some(body.trim());
    }
    Some(text)
}

/// Where a call's arguments may sit.
const ARGUMENT_KEYS: [&str; 3] = ["arguments", "parameters", "args"];

fn arguments(object: &Map<String, Value>) -> Option<Value> {
    let raw = ARGUMENT_KEYS.iter().find_map(|key| object.get(*key));
    match raw {
        None | Some(Value::Null) => Some(Value::Object(Map::new())),
        Some(Value::Object(args)) => Some(Value::Object(args.clone())),
        Some(Value::String(encoded)) => match serde_json::from_str(encoded).ok()? {
            Value::Object(args) => Some(Value::Object(args)),
            _ => None,
        },
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const OFFERED: [&str; 2] = ["WebSearchAgent", "web_search"];

    #[test]
    fn bare_json_call_to_an_offered_tool_is_recovered() {
        let text =
            r#"{"name": "WebSearchAgent", "arguments": {"request": "Official Rust website"}}"#;
        assert_eq!(
            parse_text_tool_call(text, OFFERED),
            Some(TextToolCall {
                name: "WebSearchAgent".to_owned(),
                args: json!({ "request": "Official Rust website" }),
            })
        );
    }

    /// Seen live with qwen2.5-coder:7b in every second workflow with an If: all of it is
    /// right but the brackets after it.
    #[test]
    fn brackets_that_are_mixed_up_are_put_right_where_that_is_certain() {
        let read = |text: &str| {
            split_loose_tool_call(
                text,
                &["make_a_plan", "write_steps"],
                &[("lines", "make_a_plan"), ("steps", "write_steps")],
                &["when"],
            )
            .map(|(_, call)| call.args)
        };
        let steps = json!([
            { "ask": "Is {n} \\ \"right\"?" },
            { "if": "{n}", "then": [{ "say": "Yes }]" }], "otherwise": [{ "stop": "No." }] },
        ]);
        let listed = serde_json::to_string(&steps).unwrap();
        // Up to the last bracket that belongs to a step under the If.
        let until = listed.strip_suffix("}]}]").unwrap();
        let first = format!(r#"{{"name":"write_steps","arguments":{{"steps":{until}"#);
        // As it is mostly written, with the start before the steps.
        let last = format!(
            r#"{{"name":"write_steps","arguments":{{"name":"Look", "when":"by hand","steps":{until}"#
        );
        let all = json!({ "steps": steps, "when": "by hand" });
        for mixed_up in ["}]}}]", "}]]", "}]}}", "}]}", "}}]", "}]]}]"] {
            let text = format!(r#"{first}{mixed_up},"when":"by hand"}}}}"#);
            assert_eq!(read(&text), Some(all.clone()), "{text}");
            let fenced = format!("I put it right.\n```json\n{text}\n```\n\nIt asks first.");
            assert_eq!(read(&fenced), Some(all.clone()), "{fenced}");
        }
        for mixed_up in ["}]}}]}", "}]}]}]}", "}]} ]}\n]}", "}]]}}", "]", "}}}}}"] {
            for after in ["", "\n</tool_request>", "\n\nThis asks first.", "\n```"] {
                let text = format!("{last}{mixed_up}{after}");
                let mut all = all.clone();
                all["name"] = json!("Look");
                assert_eq!(read(&text), Some(all), "{text}");
            }
        }
        // Whatever the brackets are, the steps are these or the call is not read.
        let mut runs = vec![String::new()];
        for _ in 0..7 {
            runs = runs
                .iter()
                .flat_map(|run| [format!("{run}}}"), format!("{run}]")])
                .collect();
            for run in &runs {
                for text in [
                    format!(r#"{first}{run},"when":"by hand"}}}}"#),
                    format!("{last}{run}"),
                ] {
                    if let Some(args) = read(&text) {
                        assert_eq!(args["steps"], steps, "{text}");
                    }
                }
            }
        }
        // What comes next could be a step after the If or one more under it.
        for next in [r#",{"stop":"Done."}]}}"#, r#","otherwise":[]}]}}"#] {
            assert_eq!(read(&format!("{first}}}]}}}}{next}")), None, "{next}");
        }
    }

    /// Every one of them seen live with qwen2.5-coder:7b.
    #[test]
    fn a_turn_with_careful_tools_reads_a_call_that_is_not_quite_one() {
        let known_by = [("lines", "make_a_plan"), ("steps", "write_steps")];
        let offered = ["make_a_plan", "write_steps"];
        let read = |text: &str| split_loose_tool_call(text, &offered, &known_by, &["when"]);
        let plan = json!({ "lines": ["One", "Two"] });
        for (text, lead_in) in [
            // Without its last brace, bare and in marks.
            (
                r#"{"name":"make_a_plan","arguments":{"lines":["One","Two"]}"#,
                0,
            ),
            (
                r#"{"name":"make_a_plan","arguments":{"lines":["One","Two"#,
                usize::MAX,
            ),
            (
                "<tool_call>\n{\"name\":\"make_a_plan\",\"arguments\":{\"lines\":[\"One\",\"Two\"]}\n</tool_call>",
                0,
            ),
            (
                "```json\n{\"name\":\"make_a_plan\",\"arguments\":{\"lines\":[\"One\",\"Two\"]}\n```",
                0,
            ),
            // With more after it.
            (
                "{\"name\":\"make_a_plan\",\"arguments\":{\"lines\":[\"One\",\"Two\"]}}\n\nShall I build it?",
                0,
            ),
            (
                "Here it is:\n```json\n{\"name\":\"make_a_plan\",\"arguments\":{\"lines\":[\"One\",\"Two\"]}}\n```\nIs {that} right?",
                12,
            ),
            // Only what goes into it.
            (r#"{"lines":["One","Two"]}"#, 0),
            (r#"{"name":"make_a_plan","lines":["One","Two"]}"#, 0),
            (r#"{"name":"make_a_plan","arguments":["One","Two"]}"#, 0),
        ] {
            let found = read(text);
            if lead_in == usize::MAX {
                assert_eq!(found, None, "it stops inside a text: {text}");
                continue;
            }
            let (start, call) = found.unwrap_or_else(|| panic!("{text}"));
            assert_eq!(
                (start, call.name.as_str()),
                (lead_in, "make_a_plan"),
                "{text}"
            );
            assert_eq!(call.args, plan, "{text}");
        }
        // The name of what is made is no name of a tool.
        let (_, call) = read(r#"{"name":"File my invoices","steps":[{"wait":"1 minute"}]}"#)
            .expect("the arguments of the other tool");
        assert_eq!(call.name, "write_steps");
        assert_eq!(call.args["name"], "File my invoices");
        // It stands where the name of the tool goes. No tool has a name with spaces.
        for arguments in [
            r#"{"steps":[{"wait":"1 minute"}]}"#,
            r#"{"steps":[{"wait":"1 minute"}],"name":"File my invoices"}"#,
        ] {
            let text = format!(r#"{{"name":"File my invoices","arguments":{arguments}}}"#);
            let (_, call) = read(&text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(call.name, "write_steps");
            let steps = json!([{ "wait": "1 minute" }]);
            assert_eq!(
                call.args,
                json!({ "name": "File my invoices", "steps": steps })
            );
        }

        for text in [
            // Another tool, an answer read out again, and words with braces.
            r#"{"name":"rm_rf","arguments":{"lines":["One"]}}"#,
            r#"{"name":"File my invoices","arguments":{"folder":"/home"}}"#,
            r#"<tool_response>{"what":"Show a notification"}</tool_response>"#,
            "It takes {lines} of text.",
            "{lines} is what it takes.",
            r#"{"lines":["One"],"Two"]}"#,
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        // Nothing of this is read on any other turn.
        assert_eq!(
            split_text_tool_call(r#"{"lines":["One","Two"]}"#, &offered),
            None
        );
    }

    #[test]
    fn fenced_tagged_array_and_string_argument_forms_are_recovered() {
        for text in [
            "```json\n{\"name\": \"web_search\", \"parameters\": {\"queries\": [\"rust\"]}}\n```",
            "<tool_call>{\"name\": \"web_search\", \"args\": {\"queries\": [\"rust\"]}}</tool_call>",
            // Seen live with qwen2.5-coder:7b on Ollama, once it had read an answer.
            "<tool_response>\n{\"name\": \"web_search\", \"arguments\": {\"queries\": [\"rust\"]}}\n</tool_response>",
            "<tools>{\"name\": \"web_search\", \"arguments\": {\"queries\": [\"rust\"]}}</tools>",
            "[{\"name\": \"web_search\", \"arguments\": {\"queries\": [\"rust\"]}}]",
            "{\"name\": \"web_search\", \"arguments\": \"{\\\"queries\\\": [\\\"rust\\\"]}\"}",
            "{\"function\": {\"name\": \"web_search\", \"arguments\": {\"queries\": [\"rust\"]}}}",
        ] {
            let call = parse_text_tool_call(text, OFFERED).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(call.name, "web_search");
            assert_eq!(call.args, json!({ "queries": ["rust"] }), "{text}");
        }
    }

    /// Seen live with qwen3-coder:30b on Ollama: its own format, closing tags dropped.
    #[test]
    fn qwen_xml_calls_are_recovered_even_without_closing_tags() {
        let offered = ["search_saved_details", "list_file_findings"];
        for text in [
            "<function=search_saved_details> <parameter=query> What temperature did the thermometer read?  </tool_call>",
            "<tool_call>\n<function=search_saved_details>\n<parameter=query>\nWhat temperature did the thermometer read?\n</parameter>\n</function>\n</tool_call>",
        ] {
            let call = parse_text_tool_call(text, offered).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(call.name, "search_saved_details");
            assert_eq!(
                call.args,
                json!({ "query": "What temperature did the thermometer read?" })
            );
        }
        let typed = parse_text_tool_call(
            "<function=list_file_findings><parameter=kind>measurement</parameter><parameter=next>7</parameter></function>",
            offered,
        )
        .expect("typed call");
        assert_eq!(typed.args, json!({ "kind": "measurement", "next": 7 }));
        assert!(parse_text_tool_call("<function=remove_all></function>", offered).is_none());
        assert!(
            parse_text_tool_call("Use <function=search_saved_details> later", offered).is_none()
        );
        assert!(may_be_text_tool_call("<funct"));
        assert!(may_be_text_tool_call("<tool_call>\n<function=search"));
        let lead = "I need to search your saved details.\n\n<function=search_saved_details> <parameter=query> thermometer </tool_call>";
        let (start, call) = split_text_tool_call(lead, &offered).expect("lead-in call");
        assert!(lead[..start].starts_with("I need to search"));
        assert_eq!(call.args, json!({ "query": "thermometer" }));
    }

    #[test]
    fn prose_unknown_tools_and_bad_arguments_are_left_as_text() {
        for text in [
            r#"Here is the call: {"name": "web_search", "arguments": {}}"#,
            r#"{"name": "delete_everything", "arguments": {}}"#,
            r#"{"name": "web_search", "arguments": [1, 2]}"#,
            r#"[{"name": "web_search"}, {"name": "web_search"}]"#,
            "Rust 1.90 was released in September.",
            "{not json}",
        ] {
            assert_eq!(parse_text_tool_call(text, OFFERED), None, "{text}");
        }
        // No arguments at all is a call with empty arguments.
        assert_eq!(
            parse_text_tool_call(r#"{"name": "web_search"}"#, OFFERED).map(|call| call.args),
            Some(json!({}))
        );
    }

    /// Seen live with `qwen3-coder:30b`: `You can run it manually when needed.<tool_call>`
    #[test]
    fn an_empty_call_at_the_end_is_told_from_words_about_one() {
        let said = "It is updated. You can run it when needed.";
        for (open, close) in TAGS {
            for left in [
                open.to_owned(),
                format!(" {open}\n"),
                format!("\n\n{open}{close}"),
                format!("\n{open}\n{close}\n"),
                format!("\n{open}{open}"),
                format!("\n{open}{}", &close[..4]),
                format!(" {}", &open[..4]),
            ] {
                let reply = format!("{said}{left}");
                assert_eq!(before_an_empty_call(&reply), Some(said), "{reply}");
                assert!(empty_call_start(&reply).is_some());
            }
            assert_eq!(before_an_empty_call(open), Some(""));
        }
        for (reply, before) in [
            ("It is done ✅<tool_call>", "It is done ✅"),
            ("Titled \"Look\"<tool_call>", "Titled \"Look\""),
            ("```\nlet a = 1;\n```\n<tool_call>", "```\nlet a = 1;\n```"),
            ("انتهى الأمر؟ <tool_call>", "انتهى الأمر؟"),
        ] {
            assert_eq!(before_an_empty_call(reply), Some(before));
        }
        for stays in [
            said,
            "",
            "Some models write <tool_call> before a call.",
            "A call begins with <tool_call>",
            "A call begins with `<tool_call>`.",
            "A call begins with `<tool_call>",
            "It is called \"<tool_call>",
            "It ends like this:\n\n```\n<tool_call>\n```",
            "```xml\nOne.\n<tool_call>",
            "It is true when a <",
            "It is true when x<t",
            "Use Vec<tool",
            "<tool_call>{\"name\":\"web_search\"",
            "It is updated.<tool_call>{\"name\"",
        ] {
            assert_eq!(before_an_empty_call(stays), None, "{stays}");
        }
    }

    #[test]
    fn only_json_looking_starts_are_held_back() {
        assert!(may_be_text_tool_call(""));
        assert!(may_be_text_tool_call("  {\"na"));
        assert!(!may_be_text_tool_call("{x} is a set"));
        assert!(may_be_text_tool_call("```"));
        assert!(may_be_text_tool_call("```json\n{"));
        assert!(may_be_text_tool_call("<tool_"));
        assert!(may_be_text_tool_call("<tool_response>\n{\"name\""));
        assert!(!may_be_text_tool_call("<tool_response>\nThe answer"));
        assert!(!may_be_text_tool_call("<table>"));
        assert!(!may_be_text_tool_call("Rust is"));
        // Code is released at once, so a coding answer keeps streaming.
        assert!(!may_be_text_tool_call("```rust\nfn main() {}"));
        assert!(!may_be_text_tool_call(&format!("{{{}", "x".repeat(5_000))));
    }

    #[test]
    fn a_short_lead_in_before_a_trailing_call_is_split_off() {
        let text = "To find the latest release, I'll ask the WebSearchAgent.\n\n\
            {\"name\": \"WebSearchAgent\", \"arguments\": {\"request\": \"latest Rust\"}}";
        let (lead_in, call) = split_text_tool_call(text, &OFFERED).expect("trailing call");
        assert_eq!(
            text[..lead_in].trim(),
            "To find the latest release, I'll ask the WebSearchAgent."
        );
        assert_eq!(call.args, json!({ "request": "latest Rust" }));
        assert_eq!(text_tool_call_start(text, 0), Some(lead_in));

        // Seen live with qwen2.5-coder:7b: it makes the call and goes on as if it had
        // the answer. What it made up is not shown.
        for (open, close) in TAGS {
            let on = format!("{open}\n{{\"name\": \"web_search\"}}\n{close}\n\n---\n\nIt says 12.");
            let (lead_in, call) = split_text_tool_call(&on, &OFFERED).expect("a call first");
            assert_eq!((lead_in, call.name.as_str()), (0, "web_search"));
            let shown = format!("It looks like this:\n{on}");
            assert_eq!(split_text_tool_call(&shown, &OFFERED), None);
            let other = on.replace("web_search", "delete_everything");
            assert_eq!(split_text_tool_call(&other, &OFFERED), None);
        }

        // JSON in the middle of an answer, or after a long answer, is not a call.
        let middle = "Example:\n{\"name\": \"web_search\"}\nThat is the shape.";
        assert_eq!(split_text_tool_call(middle, &OFFERED), None);
        let long = format!("{}\n{{\"name\": \"web_search\"}}", "word ".repeat(200));
        assert_eq!(split_text_tool_call(&long, &OFFERED), None);
        assert_eq!(text_tool_call_start("Plain answer.\nSecond line.", 0), None);
        assert_eq!(text_tool_call_start("Use {x} here.\n{x} again", 0), None);
    }
}
