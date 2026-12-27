//! How a call to a service ended, and what is said while it is under way.
//!
//! "It did not work" is not enough for a workflow: a page that may have been made must
//! never be made again by itself. So an ending says what is known: the service did it,
//! the service said that it did not, nothing was sent, or nobody knows.

use serde_json::{Value, json};

use super::{parse_tool_text, parse_tool_widget};
use crate::agui::AgUiWidget;

/// Most of the words of an app that Sovra repeats when something did not work.
pub const MAX_SAID_CHARS: usize = 400;

/// How one call ended, as far as anyone on this computer can know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEnd {
    /// The service did it and answered.
    Answered {
        text: String,
        widget: Option<AgUiWidget>,
    },
    /// The service answered that it did not do it. The words are its own.
    SaidNo { words: String },
    /// The service wants an answer from a person before it goes on.
    AskedForMore,
    /// Nothing reached the service, so nothing was done.
    NotSent,
    /// It was sent and no answer came. It may have been done.
    NoAnswer,
}

/// Reads a service's answer to a call: the HTTP status it came with (200 for a program)
/// and the reply to that very request, when there was one.
pub fn read_call_answer(status: u16, reply: Option<&Value>) -> CallEnd {
    if let Some(error) = reply.and_then(|reply| reply.get("error")) {
        return CallEnd::SaidNo {
            words: words_of(error.get("message").and_then(Value::as_str).unwrap_or("")),
        };
    }
    match status {
        200..300 => {}
        // It understood the request and refused it.
        400..=407 | 409..500 => {
            return CallEnd::SaidNo {
                words: String::new(),
            };
        }
        // Too slow, broken, or an answer from something in between.
        _ => return CallEnd::NoAnswer,
    }
    let Some(result) = reply.and_then(|reply| reply.get("result")) else {
        return CallEnd::NoAnswer;
    };
    if result.get("resultType").and_then(Value::as_str) == Some("input_required") {
        return CallEnd::AskedForMore;
    }
    let text = parse_tool_text(result);
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return CallEnd::SaidNo {
            words: words_of(&text),
        };
    }
    let widget = parse_tool_widget(result);
    let text = if text.trim().is_empty() && widget.is_none() {
        // Some apps answer with data alone.
        result
            .get("structuredContent")
            .filter(|data| !data.is_null())
            .map(ToString::to_string)
            .unwrap_or(text)
    } else {
        text
    };
    CallEnd::Answered { text, widget }
}

/// What an app said, on one line and not too long.
fn words_of(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX_SAID_CHARS {
        return line;
    }
    let mut short: String = line.chars().take(MAX_SAID_CHARS).collect();
    short.push('…');
    short
}

/// What Sovra answers when a service asks something of its own while a call is under
/// way. `None` for a message that wants no answer.
///
/// Nobody is asked: a question from a service is declined, and there is nothing here
/// for it to list or to use.
pub fn answer_to_service(asked: &Value) -> Option<Value> {
    let id = asked.get("id").filter(|id| !id.is_null())?;
    let method = asked.get("method").and_then(Value::as_str)?;
    let mut answer = json!({ "jsonrpc": "2.0", "id": id });
    match method {
        "elicitation/create" => answer["result"] = json!({ "action": "decline" }),
        "ping" => answer["result"] = json!({}),
        _ => answer["error"] = json!({ "code": -32_601, "message": "Method not found" }),
    }
    Some(answer)
}

/// Reads an event stream as it arrives, so an answer is used when it comes and not when
/// the service gets round to closing the line.
#[derive(Debug, Default)]
pub struct EventReader {
    /// Bytes of a line that has not ended.
    line: Vec<u8>,
    data: String,
}

impl EventReader {
    /// The messages that are complete now.
    pub fn read(&mut self, bytes: &[u8]) -> Vec<Value> {
        let mut found = Vec::new();
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            self.line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let line = std::mem::take(&mut self.line);
                found.extend(self.line_ended(&line));
            }
        }
        found
    }

    /// The last message of a stream that ended without the blank line after it.
    pub fn finish(&mut self) -> Option<Value> {
        let line = std::mem::take(&mut self.line);
        self.line_ended(&line).or_else(|| self.event_ended())
    }

    fn line_ended(&mut self, line: &[u8]) -> Option<Value> {
        let line = String::from_utf8_lossy(line);
        let line = line.trim_end_matches(['\n', '\r']);
        if line.is_empty() {
            return self.event_ended();
        }
        if let Some(data) = line.strip_prefix("data:") {
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
        }
        None
    }

    fn event_ended(&mut self) -> Option<Value> {
        let data = std::mem::take(&mut self.data);
        serde_json::from_str(data.trim()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(words: &str) -> CallEnd {
        CallEnd::SaidNo {
            words: words.into(),
        }
    }

    #[test]
    fn an_answer_says_what_is_known_and_nothing_more() {
        let ok = json!({ "result": { "content": [{ "type": "text", "text": "Made it" }] } });
        assert_eq!(
            read_call_answer(200, Some(&ok)),
            CallEnd::Answered {
                text: "Made it".into(),
                widget: None
            }
        );
        let failed = json!({ "result": { "isError": true,
            "content": [{ "type": "text", "text": "No page\n with that name" }] } });
        assert_eq!(
            read_call_answer(200, Some(&failed)),
            said("No page with that name")
        );
        let refused = json!({ "error": { "code": -32602, "message": "query is missing" } });
        for status in [200, 400, 500] {
            assert_eq!(
                read_call_answer(status, Some(&refused)),
                said("query is missing"),
                "its own words count, whatever number they came with"
            );
        }
        let asks = json!({ "result": { "resultType": "input_required", "inputRequests": {} } });
        assert_eq!(read_call_answer(200, Some(&asks)), CallEnd::AskedForMore);
        for status in [400, 403, 404, 422, 429] {
            assert_eq!(read_call_answer(status, None), said(""), "{status}");
        }
        for status in [200, 202, 302, 408, 500, 502, 504] {
            assert_eq!(
                read_call_answer(status, None),
                CallEnd::NoAnswer,
                "{status} does not say whether it was done"
            );
        }
    }

    #[test]
    fn data_alone_is_an_answer_and_long_words_are_cut() {
        let data = json!({ "result": { "content": [], "structuredContent": { "id": 7 } } });
        assert_eq!(
            read_call_answer(200, Some(&data)),
            CallEnd::Answered {
                text: r#"{"id":7}"#.into(),
                widget: None
            }
        );
        let nothing = json!({ "result": { "content": [] } });
        assert_eq!(
            read_call_answer(200, Some(&nothing)),
            CallEnd::Answered {
                text: String::new(),
                widget: None
            },
            "done, with nothing to say about it"
        );
        let long = json!({ "error": { "message": "x".repeat(5_000) } });
        let CallEnd::SaidNo { words } = read_call_answer(200, Some(&long)) else {
            panic!("it said no");
        };
        assert_eq!(words.chars().count(), MAX_SAID_CHARS + 1);
    }

    #[test]
    fn a_question_from_a_service_is_declined() {
        let asked = json!({ "id": "q1", "method": "elicitation/create", "params": {} });
        assert_eq!(
            answer_to_service(&asked),
            Some(json!({ "jsonrpc": "2.0", "id": "q1", "result": { "action": "decline" } }))
        );
        assert_eq!(
            answer_to_service(&json!({ "id": 3, "method": "ping" })).expect("an answer")["result"],
            json!({})
        );
        assert_eq!(
            answer_to_service(&json!({ "id": 4, "method": "sampling/createMessage" }))
                .expect("an answer")["error"]["code"],
            -32_601
        );
        assert_eq!(
            answer_to_service(&json!({ "method": "notifications/progress" })),
            None
        );
    }

    #[test]
    fn messages_are_read_as_they_arrive() {
        let stream = "event: message\r\ndata: {\"id\":1,\r\ndata: \"result\":\"é\"}\r\n\r\n: still here\n\ndata: {\"id\":2}";
        let mut reader = EventReader::default();
        let mut found = Vec::new();
        // One byte at a time, which also cuts the é in two.
        for byte in stream.as_bytes() {
            found.extend(reader.read(&[*byte]));
        }
        assert_eq!(found, [json!({ "id": 1, "result": "é" })]);
        assert_eq!(reader.finish(), Some(json!({ "id": 2 })));
        assert_eq!(reader.finish(), None);
        assert_eq!(
            EventReader::default().read(stream.as_bytes()),
            [json!({ "id": 1, "result": "é" })]
        );
    }
}
