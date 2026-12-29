//! `OpenRouter` chat-completions wrapper that preserves `reasoning_details` across
//! tool-call turns and never leaks thinking text into assistant `content`.
//!
//! Upstream `adk_model::openrouter::convert_chat` flattens `Part::Thinking` into
//! plain assistant text and drops `reasoning_details` on replay. Providers such
//! as Amazon Bedrock and Anthropic reject tool-result follow-ups with HTTP 400
//! when thinking is enabled and the replayed assistant turn starts with `text`
//! instead of a signed `thinking` / `redacted_thinking` block.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use adk_core::{
    AdkError, Content, DataDestination, ErrorCategory, ErrorComponent, FinishReason, Llm,
    LlmRequest, LlmResponse, LlmResponseStream, Part, SchemaAdapter, invalid_tool_arguments,
};
use adk_model::openrouter::{
    OPENROUTER_EXTENSION_NAMESPACE, OpenRouterApiMode, OpenRouterChatChoice, OpenRouterChatMessage,
    OpenRouterChatMessageContent, OpenRouterChatRequest, OpenRouterChatResponse,
    OpenRouterChatStreamItem, OpenRouterChatToolCall, OpenRouterClient,
    OpenRouterFunctionDescription, OpenRouterRequestOptions, OpenRouterResponseFormat,
    OpenRouterTool, adk_contents_to_chat_messages, augment_chat_plugins_for_contents,
    chat_usage_to_metadata,
};
use async_trait::async_trait;
use futures::stream;
use serde_json::{Map, Value, json};

/// Prefix stored on `Part::Thinking::signature` carrying serialized `OpenRouter`
/// `reasoning_details` blocks so `adk-agent` keeps them in session history
/// without exposing them in message text.
pub(crate) const REASONING_DETAILS_PREFIX: &str = "openrouter_reasoning_details:";

/// Wraps [`OpenRouterClient`] to replay `reasoning_details` on chat completions
/// and disable `reasoning` on unsigned tool-call follow-up turns.
pub(crate) struct ReasoningOpenRouterClient {
    client: OpenRouterClient,
}

impl ReasoningOpenRouterClient {
    pub(crate) fn wrap(client: OpenRouterClient) -> Arc<dyn Llm> {
        Arc::new(Self { client })
    }
}

#[async_trait]
impl Llm for ReasoningOpenRouterClient {
    fn name(&self) -> &str {
        self.client.model()
    }

    fn data_destinations(&self) -> Vec<DataDestination> {
        self.client.data_destinations()
    }

    fn schema_adapter(&self) -> &dyn SchemaAdapter {
        self.client.schema_adapter()
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        stream_output: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let request_options =
            OpenRouterRequestOptions::from_generate_config(request.config.as_ref())?
                .unwrap_or_default();
        let api_mode = request_options
            .api_mode
            .unwrap_or(self.client.config().default_api_mode);
        if api_mode == OpenRouterApiMode::Responses {
            return self.client.generate_content(request, stream_output).await;
        }

        let native_request =
            build_chat_request(&self.client, request, &request_options, stream_output)?;

        if stream_output {
            let native_stream = self.client.send_chat_stream(native_request).await?;
            let state = ChatStreamState {
                stream: native_stream,
                pending: VecDeque::new(),
                reasoning_details: ReasoningDetailsAccumulator::default(),
                tool_calls: BTreeMap::new(),
                final_usage: None,
                final_finish_reason: None,
                finished: false,
                refused: false,
                done_emitted: false,
            };
            Ok(Box::pin(stream::unfold(state, next_stream_item)))
        } else {
            let response = self.client.send_chat(native_request).await?;
            let mapped = chat_response_to_llm_response(&response);
            Ok(Box::pin(stream::once(async move { Ok(mapped) })))
        }
    }
}

struct ChatStreamState {
    stream: adk_model::openrouter::OpenRouterChatStream,
    pending: VecDeque<LlmResponse>,
    reasoning_details: ReasoningDetailsAccumulator,
    tool_calls: BTreeMap<usize, AccumulatedToolCall>,
    final_usage: Option<adk_core::UsageMetadata>,
    final_finish_reason: Option<FinishReason>,
    finished: bool,
    refused: bool,
    done_emitted: bool,
}

#[derive(Default)]
struct AccumulatedToolCall {
    id: Option<String>,
    name: String,
    arguments: String,
}

impl ChatStreamState {
    fn capture_tool_calls(&mut self, deltas: &[OpenRouterChatToolCall]) {
        for (fallback_index, delta) in deltas.iter().enumerate() {
            let index = delta.index.unwrap_or(fallback_index);
            let entry = self.tool_calls.entry(index).or_default();
            if let Some(id) = delta.id.as_ref().filter(|id| !id.is_empty()) {
                entry.id = Some(id.clone());
            }
            if let Some(function) = delta.function.as_ref() {
                if let Some(name) = function.name.as_ref().filter(|name| !name.is_empty()) {
                    entry.name.clone_from(name);
                }
                if let Some(args) = function.arguments.as_ref() {
                    entry.arguments.push_str(args);
                }
            }
        }
    }

    fn take_terminal_response(&mut self) -> Option<LlmResponse> {
        let mut parts = Vec::new();
        if let Some(sig) = self.reasoning_details.take_encoded_signature() {
            // Must come first so `adk-agent` merges the signature onto the open
            // `Part::Thinking` or preserves an encrypted/redacted block.
            parts.push(Part::Thinking {
                thinking: String::new(),
                signature: Some(sig),
            });
        }
        let tool_calls = std::mem::take(&mut self.tool_calls);
        for (_, call) in tool_calls {
            if call.name.is_empty() {
                continue;
            }
            let args = parse_tool_arguments(&call.arguments);
            parts.push(Part::FunctionCall {
                name: call.name,
                args,
                id: call.id,
                thought_signature: None,
            });
        }
        let usage = self.final_usage.take();
        let finish_reason = self.final_finish_reason.take();
        if parts.is_empty() && usage.is_none() && finish_reason.is_none() {
            return None;
        }
        Some(LlmResponse {
            content: (!parts.is_empty()).then_some(Content {
                role: "model".to_owned(),
                parts,
            }),
            usage_metadata: usage,
            finish_reason,
            partial: false,
            turn_complete: true,
            ..Default::default()
        })
    }
}

async fn next_stream_item(
    mut state: ChatStreamState,
) -> Option<(adk_core::Result<LlmResponse>, ChatStreamState)> {
    use futures::StreamExt as _;

    loop {
        if let Some(response) = state.pending.pop_front() {
            return Some((Ok(response), state));
        }
        if state.done_emitted {
            return None;
        }
        match state.stream.next().await {
            Some(Ok(OpenRouterChatStreamItem::Chunk(chunk))) => {
                if let Some(usage) = chunk.usage.as_ref().map(chat_usage_to_metadata) {
                    state.final_usage = Some(usage);
                }
                if let Some(choice) = chunk.choices.first() {
                    if let Some(delta) = choice.delta.as_ref() {
                        if let Some(details) = delta.reasoning_details.as_ref() {
                            state.reasoning_details.push(details);
                        }
                        if let Some(reasoning) = delta.reasoning.as_ref().filter(|r| !r.is_empty())
                        {
                            state.pending.push_back(LlmResponse {
                                content: Some(Content {
                                    role: "model".to_owned(),
                                    parts: vec![Part::Thinking {
                                        thinking: reasoning.clone(),
                                        signature: None,
                                    }],
                                }),
                                partial: true,
                                turn_complete: false,
                                ..Default::default()
                            });
                        }
                        let mut text_parts = chat_content_to_parts(delta.content.as_ref());
                        if let Some(refusal) = delta.refusal.as_ref().filter(|r| !r.is_empty()) {
                            state.refused = true;
                            text_parts.push(Part::Text {
                                text: refusal.clone(),
                            });
                        }
                        if !text_parts.is_empty() {
                            state.pending.push_back(LlmResponse {
                                content: Some(Content {
                                    role: "model".to_owned(),
                                    parts: text_parts,
                                }),
                                partial: true,
                                turn_complete: false,
                                ..Default::default()
                            });
                        }
                        if let Some(tool_calls) = delta.tool_calls.as_ref() {
                            state.capture_tool_calls(tool_calls);
                        }
                    }
                    if let Some(finish_reason) = choice.finish_reason.as_deref() {
                        if finish_reason == "error" {
                            state.done_emitted = true;
                            return Some((
                                Err(AdkError::new(
                                    ErrorComponent::Model,
                                    ErrorCategory::Internal,
                                    "model.openrouter.stream_error",
                                    "OpenRouter reported a stream error",
                                )
                                .with_provider("openrouter")),
                                state,
                            ));
                        }
                        state.final_finish_reason =
                            Some(chat_finish_reason(choice, finish_reason, state.refused));
                        state.finished = true;
                    }
                }
            }
            Some(Ok(OpenRouterChatStreamItem::Done)) => {
                state.finished = true;
                state.done_emitted = true;
                if let Some(terminal) = state.take_terminal_response() {
                    return Some((Ok(terminal), state));
                }
                return None;
            }
            Some(Ok(OpenRouterChatStreamItem::Error(err))) => {
                state.done_emitted = true;
                return Some((
                    Err(AdkError::new(
                        ErrorComponent::Model,
                        ErrorCategory::Internal,
                        "model.openrouter.stream_error",
                        format!("OpenRouter stream error: {}", err.message),
                    )
                    .with_provider("openrouter")),
                    state,
                ));
            }
            Some(Err(err)) => {
                state.done_emitted = true;
                return Some((Err(err), state));
            }
            None => {
                state.done_emitted = true;
                if !state.finished {
                    return Some((
                        Err(AdkError::new(
                            ErrorComponent::Model,
                            ErrorCategory::Internal,
                            "model.openrouter.chat_stream_incomplete",
                            "OpenRouter chat stream ended before the response finished",
                        )
                        .with_provider("openrouter")),
                        state,
                    ));
                }
                if let Some(terminal) = state.take_terminal_response() {
                    return Some((Ok(terminal), state));
                }
                return None;
            }
        }
    }
}

/// Merges streamed `delta.reasoning_details` array entries across SSE chunks.
#[derive(Debug, Default)]
pub(crate) struct ReasoningDetailsAccumulator {
    items: Vec<Map<String, Value>>,
}

impl ReasoningDetailsAccumulator {
    pub(crate) fn push(&mut self, value: &Value) {
        let Some(entries) = value.as_array() else {
            return;
        };
        for entry in entries {
            let Some(incoming) = entry.as_object() else {
                continue;
            };
            self.merge_entry(incoming);
        }
    }

    fn merge_entry(&mut self, incoming: &Map<String, Value>) {
        let kind = incoming.get("type").and_then(Value::as_str);
        let index = incoming.get("index").and_then(Value::as_u64);
        let id = incoming.get("id").and_then(Value::as_str);

        let target_pos = self.items.iter().rposition(|existing| {
            let same_kind = existing.get("type").and_then(Value::as_str) == kind;
            if let Some(index) = index {
                same_kind && existing.get("index").and_then(Value::as_u64) == Some(index)
            } else if let Some(id) = id {
                same_kind && existing.get("id").and_then(Value::as_str) == Some(id)
            } else {
                same_kind
            }
        });

        let Some(pos) = target_pos else {
            self.items.push(incoming.clone());
            return;
        };

        let target = &mut self.items[pos];
        for (key, value) in incoming {
            match (key.as_str(), target.get_mut(key), value.as_str()) {
                ("text" | "summary" | "signature" | "data", Some(Value::String(buf)), Some(s)) => {
                    buf.push_str(s);
                }
                _ => {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
    }

    pub(crate) fn take_encoded_signature(&mut self) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let items: Vec<Value> = std::mem::take(&mut self.items)
            .into_iter()
            .map(Value::Object)
            .collect();
        encode_reasoning_details(&Value::Array(items))
    }
}

fn encode_reasoning_details(details: &Value) -> Option<String> {
    let entries = details.as_array().filter(|entries| !entries.is_empty())?;
    let json = serde_json::to_string(entries).ok()?;
    Some(format!("{REASONING_DETAILS_PREFIX}{json}"))
}

fn decode_reasoning_details(signature: &str) -> Option<Vec<Value>> {
    let json = signature.strip_prefix(REASONING_DETAILS_PREFIX)?;
    match serde_json::from_str::<Value>(json).ok()? {
        Value::Array(entries) if !entries.is_empty() => Some(entries),
        _ => None,
    }
}

fn parse_tool_arguments(raw: &str) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return json!({});
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) if value.is_object() => value,
        Ok(_) => invalid_tool_arguments("tool arguments must be a JSON object", raw),
        Err(_) => invalid_tool_arguments("tool arguments are not valid JSON", raw),
    }
}

fn build_chat_request(
    client: &OpenRouterClient,
    mut request: LlmRequest,
    request_options: &OpenRouterRequestOptions,
    stream_output: bool,
) -> adk_core::Result<OpenRouterChatRequest> {
    let model_name = if request.model.trim().is_empty() {
        client.model().to_owned()
    } else {
        request.model.clone()
    };
    adk_core::history::retain_replayable(
        &mut request.contents,
        &adk_core::history::ProviderOrigin::new("openrouter", &model_name),
    );

    let messages = build_chat_messages(&request.contents)?;
    let plugins = {
        let list = augment_chat_plugins_for_contents(
            &request.contents,
            request_options.plugins.clone().unwrap_or_default(),
        );
        (!list.is_empty()).then_some(list)
    };

    let mut chat_request = OpenRouterChatRequest {
        model: model_name,
        messages,
        tools: chat_tools_from_llm_request(&request.tools),
        tool_choice: request_options.tool_choice.clone(),
        parallel_tool_calls: request_options.parallel_tool_calls,
        plugins,
        provider: request_options.provider.clone(),
        models: request_options.models.clone(),
        route: request_options.route.clone(),
        reasoning: request_options.reasoning.clone(),
        reasoning_content: request_options.reasoning_content.clone(),
        reasoning_details: request_options.reasoning_details.clone(),
        response_format: request_options.response_format.clone(),
        modalities: request_options.modalities.clone(),
        image_config: request_options.image_config.clone(),
        metadata: request_options.metadata.clone(),
        session_id: request_options.session_id.clone(),
        trace: request_options.trace.clone(),
        stream: stream_output.then_some(true),
        stream_options: stream_output.then_some(json!({ "include_usage": true })),
        user: request_options.user.clone(),
        extra: request_options.extra.clone(),
        ..Default::default()
    };

    if let Some(config) = request.config.as_ref() {
        apply_generate_config(&mut chat_request, config, &request.model);
    }

    // Safety net: if any assistant tool-call message in the current turn lacks
    // `reasoning_details`, omit `reasoning` so Bedrock/Anthropic does not fail
    // the follow-up with HTTP 400 expecting a signed thinking block.
    if has_unsigned_assistant_tool_call(&chat_request.messages) {
        chat_request.reasoning = None;
        chat_request.extra.remove("reasoning");
    }

    Ok(chat_request)
}

/// Converts ADK contents to `OpenRouter` chat messages, stripping all
/// `Part::Thinking` parts so reasoning never leaks into `content`, and
/// restoring serialized `reasoning_details` onto assistant messages.
pub(crate) fn build_chat_messages(
    contents: &[Content],
) -> adk_core::Result<Vec<OpenRouterChatMessage>> {
    let mut messages = Vec::with_capacity(contents.len());
    for content in contents {
        let mut details = Vec::new();
        let mut cleaned_parts = Vec::with_capacity(content.parts.len());
        let is_assistant = content.role == "model" || content.role == "assistant";
        for part in &content.parts {
            match part {
                Part::Thinking {
                    signature: Some(sig),
                    ..
                } if is_assistant => {
                    if let Some(decoded) = decode_reasoning_details(sig) {
                        details.extend(decoded);
                    }
                }
                Part::Thinking { .. } => {}
                other => cleaned_parts.push(other.clone()),
            }
        }
        if cleaned_parts.is_empty() && details.is_empty() {
            continue;
        }
        let cleaned = Content {
            role: content.role.clone(),
            parts: cleaned_parts,
        };
        let mut converted = adk_contents_to_chat_messages(std::slice::from_ref(&cleaned))?;
        if is_assistant && !details.is_empty() {
            if let Some(first) = converted.first_mut() {
                first.reasoning_details = Some(Value::Array(details));
            } else {
                converted.push(OpenRouterChatMessage {
                    role: "assistant".to_owned(),
                    reasoning_details: Some(Value::Array(details)),
                    ..Default::default()
                });
            }
        }
        messages.extend(converted);
    }
    Ok(messages)
}

/// True when an assistant message strictly after the last `user` message calls
/// a tool without carrying `reasoning_details`.
fn has_unsigned_assistant_tool_call(messages: &[OpenRouterChatMessage]) -> bool {
    let start = messages
        .iter()
        .rposition(|message| message.role == "user")
        .map_or(0, |index| index + 1);
    messages[start..].iter().any(|message| {
        message.role == "assistant"
            && message
                .tool_calls
                .as_ref()
                .is_some_and(|calls| !calls.is_empty())
            && message.reasoning_details.is_none()
    })
}

fn chat_tools_from_llm_request(tools: &adk_core::ToolDeclarations) -> Option<Vec<OpenRouterTool>> {
    (!tools.is_empty()).then_some(
        tools
            .iter()
            .map(|(name, declaration)| OpenRouterTool {
                kind: "function".to_owned(),
                function: Some(OpenRouterFunctionDescription {
                    name: name.clone(),
                    description: declaration
                        .get("description")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    parameters: declaration.get("parameters").cloned(),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .collect(),
    )
}

fn apply_generate_config(
    request: &mut OpenRouterChatRequest,
    config: &adk_core::GenerateContentConfig,
    model_name: &str,
) {
    if let Some(level) = config.effort {
        let mut reasoning = request.reasoning.take().unwrap_or_default();
        if reasoning.effort.is_none()
            && reasoning.max_tokens.is_none()
            && reasoning.enabled != Some(false)
        {
            reasoning.effort = Some(level.as_str().to_owned());
        }
        request.reasoning = Some(reasoning);
    }
    request.temperature = config.temperature;
    request.top_p = config.top_p;
    request.max_completion_tokens = config.max_output_tokens;
    request.frequency_penalty = config.frequency_penalty;
    request.presence_penalty = config.presence_penalty;
    request.seed = config.seed;
    request.top_logprobs = config.top_logprobs;

    if !config.stop_sequences.is_empty() {
        request.stop = Some(Value::Array(
            config
                .stop_sequences
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ));
    }

    if request.response_format.is_none() {
        request.response_format =
            config
                .response_schema
                .as_ref()
                .map(|schema| OpenRouterResponseFormat {
                    kind: "json_schema".to_owned(),
                    json_schema: Some(json!({
                        "name": model_name.replace(['-', '.', '/'], "_"),
                        "schema": schema,
                        "strict": true
                    })),
                    ..Default::default()
                });
    }
}

fn chat_response_to_llm_response(response: &OpenRouterChatResponse) -> LlmResponse {
    let mut parts = Vec::new();
    let mut refused = false;

    if let Some(choice) = response.choices.first()
        && let Some(message) = choice.message.as_ref()
    {
        let signature = message
            .reasoning_details
            .as_ref()
            .and_then(encode_reasoning_details);
        let reasoning_text = message
            .reasoning
            .as_deref()
            .filter(|text| !text.is_empty())
            .unwrap_or("");
        if !reasoning_text.is_empty() || signature.is_some() {
            parts.push(Part::Thinking {
                thinking: reasoning_text.to_owned(),
                signature,
            });
        }
        parts.extend(chat_content_to_parts(message.content.as_ref()));
        if let Some(refusal) = message.refusal.as_ref().filter(|r| !r.is_empty()) {
            refused = true;
            parts.push(Part::Text {
                text: refusal.clone(),
            });
        }
        if let Some(tool_calls) = message.tool_calls.as_ref() {
            for tool_call in tool_calls {
                let Some(function) = tool_call.function.as_ref() else {
                    continue;
                };
                let Some(name) = function.name.clone() else {
                    continue;
                };
                let args = parse_tool_arguments(function.arguments.as_deref().unwrap_or_default());
                parts.push(Part::FunctionCall {
                    name,
                    args,
                    id: tool_call.id.clone(),
                    thought_signature: None,
                });
            }
        }
    }

    let finish_reason = response
        .choices
        .first()
        .and_then(|choice| choice.finish_reason.as_deref().map(|r| (choice, r)))
        .map(|(choice, reason)| chat_finish_reason(choice, reason, refused));

    LlmResponse {
        content: (!parts.is_empty()).then_some(Content {
            role: "model".to_owned(),
            parts,
        }),
        usage_metadata: response.usage.as_ref().map(chat_usage_to_metadata),
        finish_reason,
        partial: false,
        turn_complete: true,
        ..Default::default()
    }
}

fn chat_content_to_parts(content: Option<&OpenRouterChatMessageContent>) -> Vec<Part> {
    match content {
        Some(OpenRouterChatMessageContent::Text(text)) if !text.is_empty() => {
            vec![Part::Text { text: text.clone() }]
        }
        Some(OpenRouterChatMessageContent::Parts(parts)) => parts
            .iter()
            .filter_map(|part| {
                (part.kind == "text")
                    .then_some(part.text.as_ref())
                    .flatten()
                    .filter(|text| !text.is_empty())
                    .map(|text| Part::Text { text: text.clone() })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn chat_finish_reason(
    choice: &OpenRouterChatChoice,
    finish_reason: &str,
    refused: bool,
) -> FinishReason {
    let native = choice
        .extra
        .get("native_finish_reason")
        .and_then(Value::as_str);
    match (finish_reason, native) {
        _ if refused => FinishReason::Refusal,
        (_, Some("refusal")) => FinishReason::Refusal,
        (_, Some("MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL" | "malformed_tool_use")) => {
            FinishReason::MalformedToolCall
        }
        ("stop" | "tool_calls" | "function_call", _) => FinishReason::Stop,
        ("length" | "max_tokens", _) => FinishReason::MaxTokens,
        ("content_filter" | "safety", _) => FinishReason::Safety,
        ("recitation", _) => FinishReason::Recitation,
        _ => FinishReason::Other,
    }
}

/// Ensures callers can reference the same namespace constant `OpenRouter` uses.
pub(crate) fn is_openrouter_namespace(namespace: &str) -> bool {
    namespace == OPENROUTER_EXTENSION_NAMESPACE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AdkHarness;
    use adk_core::{Tool, ToolContext};
    use adk_model::openrouter::{OpenRouterConfig, OpenRouterReasoningConfig};
    use sovra_core::AgentConfig;
    use sovra_core::ai_tiers::ThinkingLevel;
    use sovra_core::models::{ModelInfo, ProviderKind};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    #[test]
    fn reasoning_details_accumulator_merges_text_signature_and_encrypted_blocks() {
        let mut acc = ReasoningDetailsAccumulator::default();
        acc.push(&json!([
            {
                "type": "reasoning.text",
                "index": 0,
                "format": "anthropic-claude-v1",
                "text": "Checking "
            }
        ]));
        acc.push(&json!([
            {
                "type": "reasoning.text",
                "index": 0,
                "text": "network interfaces.",
                "signature": "sig-part-"
            }
        ]));
        acc.push(&json!([
            {
                "type": "reasoning.text",
                "index": 0,
                "signature": "123"
            },
            {
                "type": "reasoning.encrypted",
                "id": "enc-1",
                "data": "abc"
            }
        ]));
        acc.push(&json!([
            {
                "type": "reasoning.encrypted",
                "id": "enc-1",
                "data": "def"
            }
        ]));

        let encoded = acc.take_encoded_signature().expect("encoded signature");
        let decoded = decode_reasoning_details(&encoded).expect("decoded details");
        assert_eq!(
            decoded,
            vec![
                json!({
                    "type": "reasoning.text",
                    "index": 0,
                    "format": "anthropic-claude-v1",
                    "text": "Checking network interfaces.",
                    "signature": "sig-part-123"
                }),
                json!({
                    "type": "reasoning.encrypted",
                    "id": "enc-1",
                    "data": "abcdef"
                })
            ]
        );
        assert!(acc.take_encoded_signature().is_none());
    }

    #[test]
    fn build_chat_messages_strips_thinking_and_replays_reasoning_details() {
        let details = json!([{
            "type": "reasoning.text",
            "text": "Plan step",
            "signature": "bedrock-sig"
        }]);
        let sig = encode_reasoning_details(&details).expect("signature");
        let contents = vec![
            Content::new("user").with_text("Check the Pi"),
            Content {
                role: "model".to_owned(),
                parts: vec![
                    Part::Thinking {
                        thinking: "Internal thinking must not leak".to_owned(),
                        signature: Some(sig),
                    },
                    Part::Text {
                        text: "Let me check:".to_owned(),
                    },
                    Part::FunctionCall {
                        name: "check_net".to_owned(),
                        args: json!({}),
                        id: Some("call_1".to_owned()),
                        thought_signature: None,
                    },
                ],
            },
        ];

        let messages = build_chat_messages(&contents).expect("messages");
        assert_eq!(messages.len(), 2);
        let assistant = &messages[1];
        assert_eq!(assistant.role, "assistant");
        assert_eq!(
            assistant.content,
            Some(OpenRouterChatMessageContent::Text(
                "Let me check:".to_owned()
            ))
        );
        assert_eq!(assistant.reasoning_details, Some(details));
        assert!(assistant.tool_calls.is_some());
        let serialized = serde_json::to_string(assistant).expect("serialize");
        assert!(!serialized.contains("Internal thinking must not leak"));
        assert!(!serialized.contains(REASONING_DETAILS_PREFIX));
    }

    #[test]
    fn build_chat_request_guards_unsigned_tool_calls_only() {
        let client = OpenRouterClient::new(
            OpenRouterConfig::new("sk-test", "anthropic/claude-sonnet-4.5")
                .with_base_url("http://127.0.0.1:9"),
        )
        .expect("client");
        let options = OpenRouterRequestOptions {
            reasoning: Some(OpenRouterReasoningConfig {
                effort: Some("low".to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        };

        let signed_sig = encode_reasoning_details(&json!([{
            "type": "reasoning.text",
            "text": "ok",
            "signature": "sig-1"
        }]))
        .expect("sig");
        let signed_req = LlmRequest::new(
            "anthropic/claude-sonnet-4.5",
            vec![
                Content::new("user").with_text("Check Pi"),
                Content {
                    role: "model".to_owned(),
                    parts: vec![
                        Part::Thinking {
                            thinking: "checking".to_owned(),
                            signature: Some(signed_sig),
                        },
                        Part::FunctionCall {
                            name: "net".to_owned(),
                            args: json!({}),
                            id: Some("c1".to_owned()),
                            thought_signature: None,
                        },
                    ],
                },
            ],
        );
        let built_signed = build_chat_request(&client, signed_req, &options, false).expect("built");
        assert_eq!(
            built_signed.reasoning.and_then(|r| r.effort),
            Some("low".to_owned())
        );

        let unsigned_req = LlmRequest::new(
            "anthropic/claude-sonnet-4.5",
            vec![
                Content::new("user").with_text("Check Pi"),
                Content {
                    role: "model".to_owned(),
                    parts: vec![
                        Part::Thinking {
                            thinking: "unsigned".to_owned(),
                            signature: None,
                        },
                        Part::Text {
                            text: "Checking...".to_owned(),
                        },
                        Part::FunctionCall {
                            name: "net".to_owned(),
                            args: json!({}),
                            id: Some("c1".to_owned()),
                            thought_signature: None,
                        },
                    ],
                },
            ],
        );
        let built_unsigned =
            build_chat_request(&client, unsigned_req, &options, false).expect("built");
        assert!(built_unsigned.reasoning.is_none());
        let assistant_json = serde_json::to_string(&built_unsigned.messages[1]).expect("json");
        assert!(!assistant_json.contains("unsigned"));
    }

    struct PingTool;

    #[async_trait]
    impl Tool for PingTool {
        fn name(&self) -> &'static str {
            "check_ethernet"
        }
        fn description(&self) -> &'static str {
            "Check local ethernet interfaces."
        }
        async fn execute(
            &self,
            _ctx: Arc<dyn ToolContext>,
            _args: Value,
        ) -> adk_core::Result<Value> {
            Ok(json!({ "status": "eth0 link up" }))
        }
    }

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let n = socket.read(&mut chunk).await.expect("read");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(headers_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let header_text = String::from_utf8_lossy(&buf[..headers_end]);
                let content_length = header_text
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                let body_start = headers_end + 4;
                if buf.len() >= body_start + content_length {
                    return String::from_utf8_lossy(&buf[body_start..body_start + content_length])
                        .into_owned();
                }
            }
        }
        String::new()
    }

    async fn mock_openrouter(
        with_reasoning_details: bool,
    ) -> (String, Arc<Mutex<Vec<Value>>>, impl Future<Output = ()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen);

        let serve = async move {
            for turn in 0..2 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let body = read_http_request(&mut socket).await;
                let parsed: Value = serde_json::from_str(&body).expect("valid request json");
                seen_clone.lock().expect("lock").push(parsed);

                let sse = if turn == 0 {
                    let details_chunk = if with_reasoning_details {
                        "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning\":\"Need to inspect eth0.\",\"reasoning_details\":[{\"type\":\"reasoning.text\",\"index\":0,\"format\":\"anthropic-claude-v1\",\"text\":\"Need to inspect eth0.\",\"signature\":\"bedrock-sig-xyz\"}]},\"finish_reason\":null}]}\n\n"
                    } else {
                        ""
                    };
                    format!(
                        "{details_chunk}\
data: {{\"id\":\"1\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"Checking now: \"}},\"finish_reason\":null}}]}}\n\n\
data: {{\"id\":\"1\",\"choices\":[{{\"index\":0,\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"call_eth\",\"type\":\"function\",\"function\":{{\"name\":\"check_ethernet\",\"arguments\":\"{{}}\"}}}}]}},\"finish_reason\":null}}]}}\n\n\
data: {{\"id\":\"1\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"tool_calls\"}}]}}\n\n\
data: [DONE]\n\n"
                    )
                } else {
                    "data: {\"id\":\"2\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Ethernet eth0 is up.\"},\"finish_reason\":null}]}\n\n\
data: {\"id\":\"2\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
data: [DONE]\n\n"
                        .to_owned()
                };

                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                    sse.len()
                );
                socket.write_all(response.as_bytes()).await.expect("write");
            }
        };

        (format!("http://{addr}"), seen, serve)
    }

    #[tokio::test]
    async fn streaming_tool_turn_replays_reasoning_details_without_leaking_text() {
        let (base_url, seen, serve) = mock_openrouter(true).await;
        let client = OpenRouterClient::new(
            OpenRouterConfig::new("sk-test", "anthropic/claude-sonnet-4.5").with_base_url(base_url),
        )
        .expect("client");
        let model = ModelInfo {
            id: "anthropic/claude-sonnet-4.5".to_owned(),
            supported_parameters: vec!["reasoning".to_owned(), "tools".to_owned()],
            ..ModelInfo::default()
        };
        let llm = crate::thinking::wrap(
            ReasoningOpenRouterClient::wrap(client),
            ProviderKind::OpenRouter,
            &model,
            ThinkingLevel::Low,
        );
        let harness =
            AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm, vec![Arc::new(PingTool)])
                .expect("harness");
        let (events, rx) = async_channel::unbounded();
        let seen_requests = tokio::select! {
            () = harness.run_prompt("bedrock-signed", "Check ethernet", &events) => {
                let emitted: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
                let reqs = seen.lock().expect("lock").clone();
                assert_eq!(
                    reqs.len(),
                    2,
                    "expected tool-call and follow-up requests; events={emitted:?}"
                );
                reqs
            }
            () = serve => {
                // Server finished both turns; let the harness finish reading turn 2.
                seen.lock().expect("lock").clone()
            }
        };
        let requests = seen_requests;
        assert_eq!(
            requests.len(),
            2,
            "expected tool-call and follow-up requests"
        );
        let follow_up = &requests[1];
        assert_eq!(follow_up["reasoning"]["effort"], "low");
        let assistant = follow_up["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|m| m["role"] == "assistant")
            .expect("assistant message");
        assert_eq!(assistant["content"], "Checking now: ");
        assert!(
            !assistant["content"]
                .as_str()
                .is_some_and(|c| c.contains("Need to inspect eth0."))
        );
        assert_eq!(
            assistant["reasoning_details"][0]["signature"],
            "bedrock-sig-xyz"
        );
        assert_eq!(
            assistant["tool_calls"][0]["function"]["name"],
            "check_ethernet"
        );
    }

    #[tokio::test]
    async fn streaming_tool_turn_without_reasoning_details_omits_reasoning_on_followup() {
        let (base_url, seen, serve) = mock_openrouter(false).await;
        let client = OpenRouterClient::new(
            OpenRouterConfig::new("sk-test", "anthropic/claude-sonnet-4.5").with_base_url(base_url),
        )
        .expect("client");
        let model = ModelInfo {
            id: "anthropic/claude-sonnet-4.5".to_owned(),
            supported_parameters: vec!["reasoning".to_owned(), "tools".to_owned()],
            ..ModelInfo::default()
        };
        let llm = crate::thinking::wrap(
            ReasoningOpenRouterClient::wrap(client),
            ProviderKind::OpenRouter,
            &model,
            ThinkingLevel::Low,
        );
        let harness =
            AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm, vec![Arc::new(PingTool)])
                .expect("harness");
        let (events, rx) = async_channel::unbounded();
        let seen_requests = tokio::select! {
            () = harness.run_prompt("bedrock-unsigned", "Check ethernet", &events) => {
                let emitted: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
                let reqs = seen.lock().expect("lock").clone();
                assert_eq!(
                    reqs.len(),
                    2,
                    "expected tool-call and follow-up requests; events={emitted:?}"
                );
                reqs
            }
            () = serve => seen.lock().expect("lock").clone(),
        };
        let requests = seen_requests;
        assert_eq!(
            requests.len(),
            2,
            "expected tool-call and follow-up requests"
        );
        let follow_up = &requests[1];
        assert!(
            follow_up.get("reasoning").is_none(),
            "follow-up must omit reasoning when tool turn lacks reasoning_details: {follow_up}"
        );
    }
}
