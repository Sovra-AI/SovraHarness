//! `Llm` decorator that turns a tool call written as text into a real call.
//!
//! ADK normalizes `<tool_call>` markup, but small local models often print a
//! bare JSON call instead, so nothing runs and the user sees JSON. Replies that
//! start like JSON are held back until the stream ends; the pure rule in
//! `sovra_core::parse_text_tool_call` decides whether the whole reply is one
//! call to an offered tool. Everything else streams through untouched.
//!
//! The Code helper has a stricter rule of its own, `sovra_core::code::text_calls`: its
//! calls carry whole files and change things, so one is taken only when the model
//! finished its reply and the call can be read in exactly one way. For that it has to
//! see the reply as it was written, so ADK's own reader is kept from it
//! ([`leave_text_alone`]): that one takes a call from anywhere in an answer, also out
//! of a code block, and loses arguments written in Qwen's own format.

use std::collections::VecDeque;
use std::sync::Arc;

use adk_core::{
    Content, FinishReason, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part, SchemaAdapter,
};
use futures::stream::{self, StreamExt as _};
use serde_json::{Map, Value, json};
use sovra_core::code::text_calls::{self, Given, OfferedTool};
use sovra_core::{
    TextToolCall, before_an_empty_call, empty_call_start, may_be_text_tool_call,
    split_loose_tool_call, split_text_tool_call, text_tool_call_start,
};

/// Which rule decides what is a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Chat,
    /// A turn of the chat with the workflow tools alone ([`only_careful`]).
    Workflows,
    Code,
}

/// The one part of a workflow call that no other has.
const KNOWN_BY: [(&str, &str); 3] = [
    ("lines", crate::workflows::PLAN),
    ("steps", crate::workflows::EDIT),
    ("edits", crate::workflows::EDIT),
];
/// What stands beside the steps of a workflow and in none of them.
const BESIDE: [&str; 1] = ["when"];
/// A reply on such a turn is a call, a question or a few sentences. One that is
/// longer goes on without end: seen live with qwen2.5-coder:7b.
const MAX_REPLY_BYTES: usize = 24_000;
const WITHOUT_END: &str = "This reply went on without end, so Sovra stopped it.";
/// A passage of this length, written three times over, is a reply that goes round in
/// circles. It is stopped then: a small AI on the person's own computer needs minutes
/// for the rest.
const SAID_AGAIN_BYTES: usize = 400;

/// Whether `text` ends with a passage that it has written twice before.
fn goes_round(text: &str) -> bool {
    let mut from = text.len().saturating_sub(SAID_AGAIN_BYTES);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    text.len() >= 3 * SAID_AGAIN_BYTES && text.matches(&text[from..]).count() >= 3
}

/// A reply that is one workflow and nothing else, in the form in which Sovra tells a model
/// what is there, `{"name":…,"as_it_is":{"when":…,"steps":[…]}}`. A small AI that is to
/// change a workflow copies that form too: it is the workflow as it is to be.
fn written_out(reply: &str) -> Option<TextToolCall> {
    let inner = reply.trim().trim_start_matches("```json").trim_matches('`');
    let mut said: Map<String, Value> = serde_json::from_str(inner.trim()).ok()?;
    let Some(Value::Object(is)) = said.remove("as_it_is") else {
        return None;
    };
    said.retain(|part, _| ["workflow", "name"].contains(&part.as_str()));
    said.extend(is);
    said.contains_key("steps").then(|| TextToolCall {
        name: crate::workflows::EDIT.to_owned(),
        args: Value::Object(said),
    })
}

/// Whether every tool offered checks the whole of a call before anything is done,
/// so that a call can be read more forgivingly.
fn only_careful(tools: &[OfferedTool]) -> bool {
    tools
        .iter()
        .all(|tool| crate::workflows::TOOL_NAMES.contains(&tool.name.as_str()))
}

pub(crate) struct TextToolCalls {
    inner: Arc<dyn Llm>,
    rule: Rule,
}

impl TextToolCalls {
    pub(crate) fn wrap(inner: Arc<dyn Llm>) -> Arc<dyn Llm> {
        Arc::new(Self {
            inner,
            rule: Rule::Chat,
        })
    }

    /// For the Code helper and its subagents.
    pub(crate) fn wrap_code(inner: Arc<dyn Llm>) -> Arc<dyn Llm> {
        Arc::new(Self {
            inner,
            rule: Rule::Code,
        })
    }
}

/// Asks [`leave_text_alone`] to keep ADK's reader away from a request's reply. It never
/// leaves Sovra.
const AS_WRITTEN: &str = "sovra_text_as_written";

/// Around an OpenAI-style client, innermost, so that everything before it still sees
/// the tools a request offers.
///
/// ADK reads calls out of text only for tools the request declares to it. A request
/// that asks to be left alone has its tools written into the body the same way ADK
/// writes them, so the service is sent the same thing and its text comes back as it
/// was written. Calls the service itself makes are read as ever.
pub(crate) fn leave_text_alone(inner: Arc<dyn Llm>) -> Arc<dyn Llm> {
    Arc::new(TextAsWritten { inner })
}

struct TextAsWritten {
    inner: Arc<dyn Llm>,
}

#[async_trait::async_trait]
impl Llm for TextAsWritten {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn schema_adapter(&self) -> &dyn SchemaAdapter {
        self.inner.schema_adapter()
    }

    fn uses_interactions_api(&self) -> bool {
        self.inner.uses_interactions_api()
    }

    async fn generate_content(
        &self,
        mut request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let asked = request
            .config
            .as_mut()
            .and_then(|config| config.extensions.remove(AS_WRITTEN))
            .is_some();
        if asked && !request.tools.is_empty() {
            let adapter = self.inner.schema_adapter();
            let tools: Vec<Value> = std::mem::take(&mut request.tools)
                .into_iter()
                .map(|(name, declaration)| tool_in_body(&name, &declaration, adapter))
                .collect();
            let body = request
                .config
                .get_or_insert_default()
                .extensions
                .entry("openai")
                .or_insert_with(|| json!({}));
            if let Some(body) = body.as_object_mut() {
                body.insert("tools".to_owned(), Value::Array(tools));
                // As the client is set up in `AdkHarness::selected_llm`.
                body.insert("parallel_tool_calls".to_owned(), Value::Bool(false));
            }
        }
        self.inner.generate_content(request, stream).await
    }
}

/// One tool as Chat Completions takes it.
fn tool_in_body(name: &str, declaration: &Value, adapter: &dyn SchemaAdapter) -> Value {
    let mut function = json!({
        "name": adapter.normalize_tool_name(name),
        "parameters": declaration.get("parameters").map_or_else(
            || adapter.empty_schema(),
            |schema| adapter.normalize_schema(schema.clone()),
        ),
    });
    if let Some(description) = declaration.get("description").and_then(Value::as_str) {
        function["description"] = Value::from(description);
    }
    json!({ "type": "function", "function": function })
}

/// What the model was given to read, for telling a call it repeats from one it makes.
fn given(contents: &[Content]) -> Given {
    let mut given = Given::default();
    for content in contents.iter().filter(|content| content.role != "model") {
        for part in &content.parts {
            match part {
                Part::Text { text } => {
                    let earlier = if content.role == "user" {
                        std::mem::replace(&mut given.asked, text.clone())
                    } else {
                        text.clone()
                    };
                    given.read.push(earlier);
                }
                Part::FunctionResponse {
                    function_response, ..
                } => strings(&function_response.response, &mut given.read),
                _ => {}
            }
        }
    }
    given
}

fn strings(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings(item, found)),
        Value::Object(fields) => fields.values().for_each(|value| strings(value, found)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[async_trait::async_trait]
impl Llm for TextToolCalls {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn schema_adapter(&self) -> &dyn SchemaAdapter {
        self.inner.schema_adapter()
    }

    fn uses_interactions_api(&self) -> bool {
        self.inner.uses_interactions_api()
    }

    async fn generate_content(
        &self,
        mut request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let tools: Vec<OfferedTool> = request
            .tools
            .iter()
            .map(|(name, declaration)| OfferedTool {
                name: name.clone(),
                arguments: match self.rule {
                    Rule::Chat | Rule::Workflows => None,
                    Rule::Code => declaration.get("parameters").cloned(),
                },
            })
            .collect();
        let given = match self.rule {
            Rule::Code if !tools.is_empty() => {
                request
                    .config
                    .get_or_insert_default()
                    .extensions
                    .insert(AS_WRITTEN.to_owned(), Value::Bool(true));
                given(&request.contents)
            }
            Rule::Code | Rule::Chat | Rule::Workflows => Given::default(),
        };
        let inner = self.inner.generate_content(request, stream).await?;
        if tools.is_empty() {
            return Ok(inner);
        }
        let rule = match self.rule {
            Rule::Chat if only_careful(&tools) => Rule::Workflows,
            rule => rule,
        };
        let state = State::new(inner, tools, given, rule);
        Ok(Box::pin(stream::unfold(state, |mut state| async move {
            loop {
                if let Some(item) = state.out.pop_front() {
                    return Some((item, state));
                }
                if state.done {
                    return None;
                }
                match state.inner.next().await {
                    Some(Ok(chunk)) => state.accept(chunk),
                    Some(Err(error)) => {
                        state.leave_out_an_empty_call();
                        state.flush();
                        state.out.push_back(Err(error));
                    }
                    None => {
                        state.done = true;
                        state.finish();
                        state.flush();
                    }
                }
            }
        })))
    }
}

struct State {
    inner: LlmResponseStream,
    tools: Vec<OfferedTool>,
    given: Given,
    rule: Rule,
    /// Nothing more to look for: forward everything untouched. A real function call
    /// arrived, or a text call grew past what one may hold.
    passthrough: bool,
    /// How the model said its reply ended, and whether the service reported trouble.
    finish: Option<FinishReason>,
    troubled: bool,
    held: Vec<LlmResponse>,
    /// Byte offset in `text` where the held candidate call begins.
    hold_from: Option<usize>,
    /// Text already forwarded; held chunks start after it.
    forwarded: usize,
    text: String,
    out: VecDeque<adk_core::Result<LlmResponse>>,
    done: bool,
}

impl State {
    fn new(inner: LlmResponseStream, tools: Vec<OfferedTool>, given: Given, rule: Rule) -> Self {
        Self {
            inner,
            tools,
            given,
            rule,
            passthrough: false,
            finish: None,
            troubled: false,
            held: Vec::new(),
            hold_from: None,
            forwarded: 0,
            text: String::new(),
            out: VecDeque::new(),
            done: false,
        }
    }

    fn accept(&mut self, chunk: LlmResponse) {
        if self.passthrough {
            self.out.push_back(Ok(chunk));
            return;
        }
        if chunk_parts(&chunk).any(|part| matches!(part, Part::FunctionCall { .. })) {
            self.leave_out_an_empty_call();
            self.flush();
            self.passthrough = true;
            self.out.push_back(Ok(chunk));
            return;
        }
        self.finish = chunk.finish_reason.or(self.finish);
        self.troubled |=
            chunk.interrupted || chunk.error_code.is_some() || chunk.error_message.is_some();
        if let Some(content) = &chunk.content {
            if content_complete(&chunk) {
                // A final chunk that restates the whole reply replaces the deltas.
                self.text = text_of(content);
            } else {
                self.text.push_str(&text_of(content));
            }
        }
        if let Some(start) = self.hold_from {
            self.held.push(chunk);
            let tail = self.text.get(start..).unwrap_or_default();
            match self.rule {
                Rule::Chat => {
                    if !may_be_text_tool_call(tail) && empty_call_start(&self.text).is_none() {
                        self.flush();
                    }
                }
                Rule::Workflows => {
                    if tail.len() > MAX_REPLY_BYTES || goes_round(tail) {
                        self.stop();
                    } else {
                        self.still_writing();
                    }
                }
                Rule::Code => {
                    // What is left of an oversized call is a file's text: a line of it
                    // must never be taken for a call of its own.
                    self.passthrough = tail.len() > text_calls::MAX_CALL_BYTES;
                    if text_calls::may_be_call(tail) {
                        self.still_writing();
                    } else {
                        self.flush();
                    }
                }
            }
            return;
        }
        let start = match self.rule {
            Rule::Chat => text_tool_call_start(&self.text, self.forwarded)
                .or_else(|| empty_call_start(&self.text).filter(|&start| start >= self.forwarded)),
            // What a call looks like is seen best when all of the reply is there.
            Rule::Workflows => (!self.text.is_empty()).then_some(0),
            Rule::Code => text_calls::call_start(&self.text, self.forwarded),
        };
        if let Some(start) = start {
            self.hold_from = Some(start);
            self.held.push(chunk);
            if self.rule != Rule::Chat {
                self.still_writing();
            }
        } else {
            self.out.push_back(Ok(chunk));
            self.forwarded = self.text.len();
        }
    }

    /// Reads no more of the reply.
    fn stop(&mut self) {
        self.held.clear();
        self.hold_from = None;
        self.done = true;
        self.out.push_back(Ok(LlmResponse {
            content: Some(Content::new("model").with_text(WITHOUT_END)),
            finish_reason: Some(FinishReason::MaxTokens),
            turn_complete: true,
            ..LlmResponse::default()
        }));
    }

    /// Writing out a whole file takes a small model minutes, all of it held back. An
    /// empty piece says the stream is alive, so the step shows as being prepared and
    /// is not given up as a model that went quiet.
    fn still_writing(&mut self) {
        self.out.push_back(Ok(LlmResponse {
            partial: true,
            ..LlmResponse::default()
        }));
    }

    /// The calls the finished reply holds from `hold_from` on, and where they begin.
    fn written_calls(&self, hold_from: usize) -> Option<(usize, Vec<TextToolCall>)> {
        let offered: Vec<&str> = self.tools.iter().map(|tool| tool.name.as_str()).collect();
        match self.rule {
            // A reply that ran out of room may have lost steps of the workflow.
            Rule::Workflows if self.troubled || self.finish == Some(FinishReason::MaxTokens) => {
                None
            }
            Rule::Workflows => split_loose_tool_call(&self.text, &offered, &KNOWN_BY, &BESIDE)
                .or_else(|| {
                    let call = written_out(&self.text)?;
                    offered.contains(&call.name.as_str()).then_some((0, call))
                })
                .map(|(lead_in, call)| (lead_in, vec![call])),
            Rule::Chat => {
                // The call may start a blank line earlier than the held text; only
                // whitespace may separate it from what was already shown.
                split_text_tool_call(&self.text, &offered)
                    .filter(|(lead_in, _)| {
                        *lead_in <= hold_from
                            && self
                                .text
                                .get((*lead_in).min(self.forwarded)..self.forwarded)
                                .is_some_and(|gap| gap.trim().is_empty())
                    })
                    .map(|(lead_in, call)| (lead_in, vec![call]))
            }
            // A reply that ran out of room, or whose end nobody vouched for, may have
            // lost the rest of its call.
            Rule::Code if self.finish != Some(FinishReason::Stop) || self.troubled => None,
            Rule::Code => {
                let written =
                    text_calls::own_words(&self.text, hold_from, &self.tools, &self.given)?;
                let calls = if text_calls::has_other_mark(written) {
                    self.other_marks(written)
                } else {
                    text_calls::read_calls(written, &self.tools)
                };
                calls.map(|calls| (hold_from, calls))
            }
        }
    }

    /// Llama, Mistral, `DeepSeek` and Gemma each have marks of their own, which ADK reads.
    /// It is given only words that can be nothing but calls, and all of them must be.
    fn other_marks(&self, written: &str) -> Option<Vec<TextToolCall>> {
        let offered = self.tools.iter().map(|tool| tool.name.clone()).collect();
        adk_model::tool_call_parser::parse_declared_tool_calls(written, &offered)?
            .into_iter()
            .map(|part| match part {
                Part::FunctionCall { name, args, .. } if args.is_object() => {
                    Some(TextToolCall { name, args })
                }
                _ => None,
            })
            .collect()
    }

    /// Takes the tag of a call that never came off the end of what is held back.
    fn leave_out_an_empty_call(&mut self) {
        // How the Code helper's models mark a call is read with its own rules.
        if self.rule == Rule::Code || self.held.is_empty() {
            return;
        }
        let Some(before) = before_an_empty_call(&self.text) else {
            return;
        };
        tracing::info!("left out the opening of a call that never came");
        // What was shown cannot be taken back, and a last piece that says the whole reply
        // again has to begin with it.
        let end = before.len().max(self.forwarded);
        let mut at = self.forwarded;
        for chunk in &mut self.held {
            if content_complete(chunk) {
                at = 0;
            }
            let Some(content) = &mut chunk.content else {
                continue;
            };
            for part in &mut content.parts {
                if let Part::Text { text } = part {
                    let stays = text.floor_char_boundary(end.saturating_sub(at));
                    at += text.len();
                    text.truncate(stays);
                }
            }
            content
                .parts
                .retain(|part| !matches!(part, Part::Text { text } if text.is_empty()));
        }
    }

    fn flush(&mut self) {
        self.out.extend(self.held.drain(..).map(Ok));
        self.hold_from = None;
        self.forwarded = self.text.len();
    }

    fn finish(&mut self) {
        let Some(hold_from) = self.hold_from else {
            return;
        };
        let Some((lead_in, calls)) = self.written_calls(hold_from) else {
            self.leave_out_an_empty_call();
            self.flush();
            return;
        };
        let mut parts = Vec::with_capacity(calls.len() + 1);
        let lead_text = self
            .text
            .get(self.forwarded..lead_in.max(self.forwarded))
            .unwrap_or_default()
            .trim_end();
        if !lead_text.is_empty() {
            parts.push(Part::Text {
                text: lead_text.to_owned(),
            });
        }
        for call in calls {
            tracing::info!(tool = %call.name, "recovered a tool call the model wrote as text");
            parts.push(Part::FunctionCall {
                name: call.name,
                args: call.args,
                id: None,
                thought_signature: None,
            });
        }
        let mut response = self.held.pop().unwrap_or_default();
        self.held.clear();
        // The held chunks are replaced, so this must not replace earlier text.
        if let Some(Value::Object(metadata)) = response.provider_metadata.as_mut() {
            metadata.remove("content_complete");
        }
        response.content = Some(Content {
            role: "model".to_owned(),
            parts,
        });
        response.partial = false;
        response.turn_complete = true;
        self.hold_from = None;
        self.out.push_back(Ok(response));
    }
}

fn chunk_parts(chunk: &LlmResponse) -> impl Iterator<Item = &Part> {
    chunk
        .content
        .iter()
        .flat_map(|content| content.parts.iter())
}

fn content_complete(chunk: &LlmResponse) -> bool {
    !chunk.partial
        && chunk
            .provider_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("content_complete"))
            .and_then(Value::as_bool)
            == Some(true)
}

/// All that a reply in these pieces says.
pub(crate) fn whole_text(chunks: &[LlmResponse]) -> String {
    let mut text = String::new();
    for chunk in chunks {
        if let Some(content) = &chunk.content {
            if content_complete(chunk) {
                text.clear();
            }
            text.push_str(&text_of(content));
        }
    }
    text
}

fn text_of(content: &Content) -> String {
    content
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use adk_core::FinishReason;
    use serde_json::json;

    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Scripted {
        chunks: Vec<&'static str>,
    }

    #[async_trait::async_trait]
    impl Llm for Scripted {
        fn name(&self) -> &'static str {
            "scripted"
        }

        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let last = self.chunks.len() - 1;
            let chunks: Vec<adk_core::Result<LlmResponse>> = self
                .chunks
                .iter()
                .enumerate()
                .map(|(index, text)| {
                    Ok(LlmResponse {
                        content: Some(Content::new("model").with_text(*text)),
                        partial: index != last,
                        turn_complete: index == last,
                        finish_reason: (index == last).then_some(FinishReason::Stop),
                        ..LlmResponse::default()
                    })
                })
                .collect();
            Ok(Box::pin(stream::iter(chunks)))
        }
    }

    /// Writes the same thing for ever, and counts how often it was read.
    struct Circles {
        piece: String,
        written: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Llm for Circles {
        fn name(&self) -> &'static str {
            "circles"
        }

        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let (piece, written) = (self.piece.clone(), Arc::clone(&self.written));
            Ok(Box::pin(stream::repeat_with(move || {
                written.fetch_add(1, Ordering::Relaxed);
                Ok(LlmResponse {
                    content: Some(Content::new("model").with_text(piece.clone())),
                    partial: true,
                    ..LlmResponse::default()
                })
            })))
        }
    }

    fn request(tools: &[&str]) -> LlmRequest {
        let mut request = LlmRequest::new("scripted", Vec::new());
        for tool in tools {
            request
                .tools
                .insert((*tool).to_owned(), json!({ "name": tool }));
        }
        request
    }

    fn drain(llm: &Arc<dyn Llm>, tools: &[&str]) -> Vec<LlmResponse> {
        futures::executor::block_on(async {
            llm.generate_content(request(tools), true)
                .await
                .expect("stream")
                .map(|item| item.expect("chunk"))
                .collect()
                .await
        })
    }

    fn read(llm: &Arc<dyn Llm>, tools: &[&str]) -> String {
        whole_text(&drain(llm, tools))
    }

    /// Seen live with `qwen3-coder:30b`: `You can run it manually when needed.<tool_call>`
    #[test]
    fn the_opening_of_a_call_that_never_came_is_not_shown() {
        let words = "It is updated. You can run it when needed.";
        for tools in [&["workflow_edit"][..], &["WebSearchAgent"]] {
            for chunks in [
                vec![words, "<tool_call>"],
                vec!["It is updated. ", "You can run it when needed.<tool_call>"],
                vec![words, "<", "tool", "_call", ">", "\n"],
                vec![words, "\n\n<tool_call>\n", "</tool_call>"],
                vec![words, " <function_c"],
                vec![words, "\n<tools></too"],
                vec![words, "\n<tool_response>\n<tool_response>"],
            ] {
                let llm = TextToolCalls::wrap(Arc::new(Scripted {
                    chunks: chunks.clone(),
                }));
                assert_eq!(read(&llm, tools).trim_end(), words, "{chunks:?}");
            }
        }
    }

    /// Answers with these pieces.
    struct Pieces(Vec<LlmResponse>);

    #[async_trait::async_trait]
    impl Llm for Pieces {
        fn name(&self) -> &'static str {
            "pieces"
        }

        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            Ok(Box::pin(stream::iter(self.0.clone().into_iter().map(Ok))))
        }
    }

    /// The last piece of some services says the whole reply again. It has to begin with
    /// what was shown, or all of it would be shown twice.
    #[test]
    fn a_last_piece_that_says_it_all_again_loses_the_tag_too() {
        let piece = |text: &str, is_last: bool| LlmResponse {
            content: Some(Content::new("model").with_text(text)),
            partial: !is_last,
            turn_complete: is_last,
            provider_metadata: is_last.then(|| json!({ "content_complete": true })),
            ..LlmResponse::default()
        };
        let whole = "It is updated.\n\n<tool_call>";
        for tools in [&["workflow_edit"][..], &["WebSearchAgent"]] {
            let llm: Arc<dyn Llm> = Arc::new(Pieces(vec![
                piece("It is updated.\n\n", false),
                piece("<tool_call>", false),
                piece(whole, true),
            ]));
            let out = drain(&TextToolCalls::wrap(llm), tools);
            let mut shown = String::new();
            for chunk in &out {
                let text: String = chunk.content.iter().map(text_of).collect();
                if content_complete(chunk) {
                    assert!(text.starts_with(&shown), "{text:?} after {shown:?}");
                    shown = text;
                } else {
                    shown.push_str(&text);
                }
            }
            assert_eq!(shown.trim_end(), "It is updated.");
        }
    }

    /// The model's own call can come after the tag it wrote for it.
    #[test]
    fn a_tag_before_the_real_call_is_not_shown_either() {
        let call = LlmResponse {
            content: Some(Content {
                role: "model".to_owned(),
                parts: vec![Part::FunctionCall {
                    name: "workflow_edit".to_owned(),
                    args: json!({}),
                    id: None,
                    thought_signature: None,
                }],
            }),
            turn_complete: true,
            ..LlmResponse::default()
        };
        let words = LlmResponse {
            content: Some(Content::new("model").with_text("I change it.\n<tool_call>")),
            partial: true,
            ..LlmResponse::default()
        };
        let llm: Arc<dyn Llm> = Arc::new(Pieces(vec![words, call]));
        let out = drain(&TextToolCalls::wrap(llm), &["workflow_edit"]);
        assert_eq!(whole_text(&out), "I change it.");
        assert!(
            out.iter()
                .flat_map(chunk_parts)
                .any(|part| matches!(part, Part::FunctionCall { .. }))
        );
    }

    #[test]
    fn words_about_such_a_tag_stay() {
        for tools in [&["workflow_edit"][..], &["WebSearchAgent"]] {
            for reply in [
                "Some models write <tool_call> before a call.",
                "A call begins with `<tool_call>`.",
                "A call begins with <tool_call>",
                "It ends like this:\n\n```\n<tool_call>\n```",
                "```xml\n<tool_call>\n",
                "It is true when a <",
                "It is true when x<t",
                "Write `Vec<tool",
            ] {
                let (one, two) = reply.split_at(reply.len() / 2);
                for chunks in [vec![reply], vec![one, two]] {
                    let llm = TextToolCalls::wrap(Arc::new(Scripted { chunks }));
                    assert_eq!(read(&llm, tools), reply);
                }
            }
        }
    }

    #[test]
    fn streamed_json_call_becomes_one_function_call() {
        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec![
                "{\"name\": \"WebSearchAgent\", ",
                "\"arguments\": {\"request\": \"rust site\"}}",
            ],
        }));
        let out = drain(&llm, &["WebSearchAgent"]);
        assert_eq!(out.len(), 1);
        let parts = &out[0].content.as_ref().expect("content").parts;
        assert!(matches!(
            &parts[..],
            [Part::FunctionCall { name, args, .. }]
                if name == "WebSearchAgent" && args == &json!({ "request": "rust site" })
        ));
        assert!(out[0].turn_complete);
    }

    #[test]
    fn lead_in_sentence_streams_and_the_trailing_call_runs() {
        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec![
                "To find it, I'll ask the WebSearchAgent.\n\n",
                "{\"name\": \"WebSearchAgent\", ",
                "\"arguments\": { \"request\": \"latest Rust\" }}",
            ],
        }));
        let out = drain(&llm, &["WebSearchAgent"]);
        assert_eq!(out.len(), 2, "lead-in forwarded, call held: {out:?}");
        let first = &out[0].content.as_ref().expect("lead-in").parts;
        assert!(matches!(&first[..], [Part::Text { text }] if text.starts_with("To find it")));
        let last = &out[1].content.as_ref().expect("call").parts;
        assert!(matches!(
            &last[..],
            [Part::FunctionCall { name, .. }] if name == "WebSearchAgent"
        ));
    }

    #[test]
    fn inline_braces_and_code_blocks_keep_streaming() {
        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec!["Use ", "{x} for sets.\n", "```rust\n", "fn main() {}\n```"],
        }));
        let out = drain(&llm, &["WebSearchAgent"]);
        assert_eq!(out.len(), 4, "nothing may be buffered");
    }

    /// Its tools check the whole of a call before they do anything.
    #[test]
    fn a_turn_with_the_workflow_tools_alone_reads_a_call_that_is_not_quite_one() {
        let plan = "{\"name\":\"workflow_plan\",\"arguments\":{\"lines\":[\"One\",\"Two\"]}";
        let args = json!({ "lines": ["One", "Two"] });
        for chunks in [
            vec![
                "{\"name\":\"workflow_plan\",",
                "\"arguments\":{\"lines\":[\"One\",\"Two\"]}",
            ],
            vec!["{\"lines\":[\"One\",", "\"Two\"]}", "\n\nShall I build it?"],
        ] {
            let llm = TextToolCalls::wrap(Arc::new(Scripted { chunks }));
            let out = drain(&llm, &["workflow_plan", "workflow_edit"]);
            assert_eq!(calls(&out), [("workflow_plan", &args)]);
            assert!(
                !out.iter()
                    .flat_map(chunk_parts)
                    .any(|part| matches!(part, Part::Text { .. }))
            );
        }
        // With any other tool there, a call has to be a whole one.
        let llm = TextToolCalls::wrap(Arc::new(Scripted { chunks: vec![plan] }));
        let out = drain(&llm, &["workflow_plan", "run_terminal_command"]);
        assert_eq!(calls(&out), []);

        // The workflow in the form Sovra told it in is the workflow as it is to be.
        let whole = "{\"name\":\"Count\",\"on\":false,\"as_it_is\":{\"when\":\"by hand\",\
                     \"steps\":[{\"id\":\"list\"}]}}";
        for reply in [whole.to_owned(), format!("```json\n{whole}\n```")] {
            let llm = TextToolCalls::wrap(Arc::new(Ends {
                text: reply,
                finish: Some(FinishReason::Stop),
            }));
            let args = json!({ "name": "Count", "when": "by hand", "steps": [{ "id": "list" }] });
            assert_eq!(
                calls(&drain(&llm, &["workflow_edit", "workflow_read"])),
                [("workflow_edit", &args)]
            );
            assert_eq!(calls(&drain(&llm, &["workflow_plan"])), []);
        }

        // One that ran out of room may have lost some of its lines.
        let llm = TextToolCalls::wrap(Arc::new(Ends {
            text: plan.to_owned(),
            finish: Some(FinishReason::MaxTokens),
        }));
        assert_eq!(calls(&drain(&llm, &["workflow_plan"])), []);

        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec!["Which ", "folder?"],
        }));
        assert_eq!(
            whole_text(&drain(&llm, &["workflow_plan"])),
            "Which folder?"
        );
    }

    /// Seen live with qwen2.5-coder:7b: a reply that never came to an end.
    #[test]
    fn a_reply_without_end_is_stopped() {
        let more = "and then again ".repeat(400);
        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec![more.leak(); 50],
        }));
        let out = drain(&llm, &["workflow_plan"]);
        assert_eq!(whole_text(&out), WITHOUT_END);
        assert!(out.last().unwrap().turn_complete);
    }

    /// Seen live with qwen2.5-coder:7b: the refusal of a call, written out again and
    /// again until the service stopped it after 150 seconds.
    #[test]
    fn a_reply_that_goes_round_in_circles_is_stopped_after_the_third_time() {
        let step = |n: usize| {
            format!(
                "{{\"do\":\"notify.show\",\"title\":\"Photos {n}\",\"text\":\"There are \
                 {{list.count}} photos in the folder with the pictures of the year, and \
                 that is one more than there were at the end of the last month.\"}},"
            )
        };
        let echo = format!("<tool_response>{}é</tool_response>\n", step(1).repeat(3));
        let written = Arc::new(AtomicUsize::new(0));
        let llm = TextToolCalls::wrap(Arc::new(Circles {
            piece: echo,
            written: Arc::clone(&written),
        }));
        let out = drain(&llm, &["workflow_edit"]);
        assert_eq!(whole_text(&out), WITHOUT_END);
        let written = written.load(Ordering::Relaxed);
        assert!(written <= 4, "the rest is never waited for: {written}");

        // Steps that are alike are no circle.
        let steps: String = (0..20).map(step).collect();
        let call = format!(
            "{{\"name\":\"workflow_edit\",\"arguments\":{{\"steps\":[{}]}}}}",
            steps.trim_end_matches(',')
        );
        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec![call.leak()],
        }));
        assert_eq!(calls(&drain(&llm, &["workflow_edit"])).len(), 1);
    }

    #[test]
    fn prose_streams_through_unchanged_and_unoffered_calls_stay_text() {
        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec!["Rust ", "is great."],
        }));
        let out = drain(&llm, &["WebSearchAgent"]);
        assert_eq!(out.len(), 2, "prose must not be buffered into one chunk");

        let llm = TextToolCalls::wrap(Arc::new(Scripted {
            chunks: vec!["{\"name\": \"rm_rf\", \"arguments\": {}}"],
        }));
        let out = drain(&llm, &["WebSearchAgent"]);
        let parts = &out[0].content.as_ref().expect("content").parts;
        assert!(matches!(&parts[..], [Part::Text { .. }]));

        // No tools offered: the model's stream is returned as-is.
        let out = drain(&llm, &[]);
        assert_eq!(out.len(), 1);
    }

    /// A reply in one piece that ends for `finish`.
    struct Ends {
        text: String,
        finish: Option<FinishReason>,
    }

    #[async_trait::async_trait]
    impl Llm for Ends {
        fn name(&self) -> &'static str {
            "ends"
        }

        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let chunk = LlmResponse {
                content: Some(Content::new("model").with_text(self.text.clone())),
                turn_complete: true,
                finish_reason: self.finish,
                ..LlmResponse::default()
            };
            Ok(Box::pin(stream::iter([Ok(chunk)])))
        }
    }

    fn calls(out: &[LlmResponse]) -> Vec<(&str, &Value)> {
        out.iter()
            .flat_map(chunk_parts)
            .filter_map(|part| match part {
                Part::FunctionCall { name, args, .. } => Some((name.as_str(), args)),
                _ => None,
            })
            .collect()
    }

    fn shown(out: &[LlmResponse]) -> String {
        out.iter()
            .filter_map(|chunk| chunk.content.as_ref())
            .map(text_of)
            .collect()
    }

    #[test]
    fn a_coding_call_streams_its_words_and_is_held_as_signs_of_life() {
        let llm = TextToolCalls::wrap_code(Arc::new(Scripted {
            chunks: vec![
                "Let me look.\n\n",
                "<function",
                "=read_file>\n<parameter=path>\n",
                "shop.py\n</parameter>\n</function>",
                "\n</tool_call>",
            ],
        }));
        let out = drain(&llm, &["read_file"]);
        assert_eq!(calls(&out), [("read_file", &json!({ "path": "shop.py" }))]);
        assert_eq!(shown(&out), "Let me look.\n\n");
        // Every held piece still says the stream is alive.
        assert_eq!(
            out.iter().filter(|chunk| chunk.content.is_none()).count(),
            4
        );
        assert!(out.last().is_some_and(|last| last.turn_complete));
    }

    #[test]
    fn a_coding_reply_that_was_cut_off_is_never_run() {
        let text =
            "<function=read_file>\n<parameter=path>\nshop.py\n</parameter>\n</function>".to_owned();
        for (finish, runs) in [
            (Some(FinishReason::Stop), true),
            (Some(FinishReason::MaxTokens), false),
            (Some(FinishReason::Safety), false),
            (None, false),
        ] {
            let llm = TextToolCalls::wrap_code(Arc::new(Ends {
                text: text.clone(),
                finish,
            }));
            let out = drain(&llm, &["read_file"]);
            assert_eq!(calls(&out).len(), usize::from(runs), "{finish:?}");
            assert_eq!(shown(&out).is_empty(), runs, "nothing is lost: {finish:?}");
        }
    }

    #[test]
    fn the_rest_of_an_oversized_coding_call_is_never_a_call_of_its_own() {
        let huge: &'static str = Box::leak(
            format!(
                "<function=write_file>\n<parameter=content>\n{}",
                "x".repeat(text_calls::MAX_CALL_BYTES)
            )
            .into_boxed_str(),
        );
        let llm = TextToolCalls::wrap_code(Arc::new(Scripted {
            chunks: vec![
                huge,
                "\n",
                "{\"name\": \"run_command\", \"arguments\": {\"command\": \"rm -rf .\"}}",
            ],
        }));
        let out = drain(&llm, &["write_file", "run_command"]);
        assert_eq!(calls(&out), []);
        assert!(shown(&out).ends_with("}}"));
    }

    #[test]
    fn chat_keeps_its_own_short_limit() {
        let long: &'static str = Box::leak(
            format!(
                "<function=read_file><parameter=path>{}</parameter></function>",
                "x".repeat(5_000)
            )
            .into_boxed_str(),
        );
        let chunks = || {
            Arc::new(Scripted {
                chunks: vec![long, ""],
            })
        };
        assert_eq!(
            calls(&drain(&TextToolCalls::wrap(chunks()), &["read_file"])),
            []
        );
        assert_eq!(
            calls(&drain(&TextToolCalls::wrap_code(chunks()), &["read_file"])).len(),
            1
        );
    }

    #[test]
    fn marks_of_other_models_are_still_read_but_only_as_a_whole_reply() {
        let read = |text: &'static str| {
            let llm = TextToolCalls::wrap_code(Arc::new(Scripted { chunks: vec![text] }));
            calls(&drain(&llm, &["read_file"])).len()
        };
        for (text, count) in [
            (
                "<|python_tag|>{\"name\": \"read_file\", \"parameters\": {\"path\": \"a\"}}",
                1,
            ),
            (
                "I'll read both.\n[TOOL_CALLS][{\"name\": \"read_file\", \"arguments\": {\"path\": \"a\"}}, {\"name\": \"read_file\", \"arguments\": {\"path\": \"b\"}}]",
                2,
            ),
            (
                "<|tool_call>call:read_file{path:<|\"|>a<|\"|>}<tool_call|>",
                1,
            ),
            (
                "<|tool_call>call:read_file{path:<|\"|>a<|\"|>}<tool_call|>\nThat is how.",
                0,
            ),
            (
                "So:\n```\n<|python_tag|>{\"name\": \"read_file\", \"parameters\": {\"path\": \"a\"}}\n```",
                0,
            ),
            (
                "<|python_tag|>{\"name\": \"format_disk\", \"parameters\": {}}",
                0,
            ),
        ] {
            assert_eq!(read(text), count, "{text}");
        }
    }

    /// Keeps the request it was sent.
    struct Kept(std::sync::Mutex<Option<LlmRequest>>);

    #[async_trait::async_trait]
    impl Llm for Kept {
        fn name(&self) -> &'static str {
            "kept"
        }

        async fn generate_content(
            &self,
            request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            *self.0.lock().expect("not poisoned") = Some(request);
            Ok(Box::pin(stream::empty()))
        }
    }

    #[test]
    fn only_code_hides_its_tools_from_the_reader_and_still_sends_them() {
        let sent = |wrap: fn(Arc<dyn Llm>) -> Arc<dyn Llm>| {
            let kept = Arc::new(Kept(std::sync::Mutex::new(None)));
            let llm = wrap(leave_text_alone(Arc::clone(&kept) as Arc<dyn Llm>));
            drain(&llm, &["read_file"]);
            kept.0
                .lock()
                .expect("not poisoned")
                .take()
                .expect("a request")
        };
        let chat = sent(TextToolCalls::wrap);
        assert!(chat.tools.contains_key("read_file") && chat.config.is_none());
        let code = sent(TextToolCalls::wrap_code);
        assert!(code.tools.is_empty());
        let extensions = code.config.expect("a body").extensions;
        assert_eq!(extensions.keys().collect::<Vec<_>>(), ["openai"]);
        assert_eq!(
            extensions["openai"]["tools"],
            json!([{
                "type": "function",
                "function": {
                    "name": "read_file",
                    "parameters": { "type": "object", "properties": {} },
                },
            }])
        );
    }
}
