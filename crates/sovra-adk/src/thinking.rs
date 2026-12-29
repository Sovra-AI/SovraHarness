//! Translate Sovra's [`ThinkingLevel`] into each service's own setting.
//!
//! - `OpenRouter`: the request's `reasoning.effort` (`none`…`max`), only for models
//!   whose catalog lists the `reasoning` parameter. Claude's `none` is sent as
//!   `minimal`.
//! - Ollama: `reasoning_effort` (`none`/`low`/`medium`/`high`; `max` becomes `high`),
//!   only for models whose details list thinking. Ollama refuses thinking settings
//!   for models that cannot think.
//! - OpenAI-compatible servers: `reasoning_effort` named `none`, `low`, `medium`,
//!   `high`, or `max`. They advertise no capabilities, so an explicit choice is sent.
//! - Grok and xAI ids, on `OpenRouter` and on compatible servers: follow the current
//!   reasoning guide. `grok-3`, `grok-4`, `grok-4-fast-reasoning`, and a multi-agent
//!   Grok get no parameter (it errors, or it means how many agents). `grok-4.3` can
//!   use `none`. `grok-4.5` and later cannot turn thinking off, so "No thinking" is
//!   `low`. "Think deeply" is `high` until `grok-4.6`, then `xhigh`. Any other id
//!   that contains `grok` stays on `low` / `medium` / `high`.
//! - Anthropic: adaptive thinking with `output_config.effort` on current models, a
//!   token budget on models from before adaptive thinking, only for models listing
//!   thinking. Set when the client is built ([`anthropic_config`]), because the
//!   client holds it. "No thinking" is the lowest effort, not a switch-off.
//!
//! [`ThinkingLevel::ModelDefault`] sends nothing. Structured requests (memory notes,
//! file summaries) carry a response schema and are left alone: they gain nothing
//! from deep thinking and would pay for it.

use std::sync::Arc;

use adk_core::{Llm, LlmRequest, LlmResponseStream};
use adk_model::anthropic::{AnthropicConfig, Effort, ThinkingMode};
use serde_json::{Map, Value, json};
use sovra_core::ai_tiers::ThinkingLevel;
use sovra_core::models::{ModelInfo, ProviderKind};

/// What a Grok id does with one explicit effort name (`none`…`max`).
enum GrokWire {
    /// Not a Grok id; the caller's own rule applies.
    NotGrok,
    /// Leave the parameter off. Sending it errors, or it does not mean depth.
    Omit,
    /// Send this value, which this id accepts.
    Send(&'static str),
}

/// Maps one explicit effort onto the current xAI reasoning guide.
///
/// `grok-4.6` and later means 4.6 through 4.9 and any later major (`grok-5`).
/// A two-digit minor such as `grok-4.20` is a different line: multi-agent ids
/// omit the parameter, and any other such id stays on `low` / `medium` / `high`
/// so `none` and `max` are not sent to a model the guide does not list.
fn grok_wire(model_id: &str, effort: &str) -> GrokWire {
    let id = model_id.to_ascii_lowercase();
    if !id.contains("grok") {
        return GrokWire::NotGrok;
    }
    if id.contains("multi-agent") || id.contains("multi_agent") || id.contains("multiagent") {
        return GrokWire::Omit;
    }
    if id.contains("grok-4-fast-reasoning") || is_plain_grok(&id, "grok-3") || is_plain_grok_4(&id)
    {
        return GrokWire::Omit;
    }
    let (none, max) = match grok_release(&id) {
        Some((4, 3)) => ("none", "high"),
        Some((4, 5)) => ("low", "high"),
        Some((4, minor)) if (6..=9).contains(&minor) => ("low", "xhigh"),
        Some((major, _)) if major > 4 => ("low", "xhigh"),
        _ => ("low", "high"),
    };
    GrokWire::Send(match effort {
        "none" => none,
        "low" => "low",
        "medium" => "medium",
        "high" => "high",
        "max" => max,
        _ => return GrokWire::Omit,
    })
}

/// `grok-3` and its aliases (`grok-3-latest`, `grok-3-fast`), not `grok-3-mini`.
fn is_plain_grok(id: &str, family: &str) -> bool {
    let Some(after) = family_tail(id, family) else {
        return false;
    };
    if after.starts_with("-mini") {
        return false;
    }
    after.is_empty() || after.starts_with('-')
}

/// `grok-4` and dated aliases such as `grok-4-0709`. Not `grok-4.x` or `grok-4-fast`.
fn is_plain_grok_4(id: &str) -> bool {
    let Some(after) = family_tail(id, "grok-4") else {
        return false;
    };
    if after.starts_with('.') || after.starts_with("-fast") || after.starts_with("-1") {
        return false;
    }
    after.is_empty() || after.starts_with('-')
}

fn family_tail<'a>(id: &'a str, family: &str) -> Option<&'a str> {
    let at = id.find(family)?;
    if at > 0 && id.as_bytes()[at - 1].is_ascii_alphanumeric() {
        return None;
    }
    Some(&id[at + family.len()..])
}

/// `(major, minor)` from the first `grok-N` or `grok-N.M` in `id`.
fn grok_release(id: &str) -> Option<(u32, u32)> {
    let rest = family_tail(id, "grok-")?;
    let (major, rest) = take_digits(rest)?;
    let minor = if let Some(rest) = rest.strip_prefix('.') {
        take_digits(rest)?.0
    } else {
        0
    };
    Some((major, minor))
}

fn take_digits(text: &str) -> Option<(u32, &str)> {
    let end = text
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    Some((text[..end].parse().ok()?, &text[end..]))
}

/// The effort string this service should send, or `None` to leave the parameter off.
fn effort_name(
    kind: ProviderKind,
    model: &ModelInfo,
    level: ThinkingLevel,
) -> Option<&'static str> {
    let effort = level.wire_name()?;
    match kind {
        ProviderKind::OpenRouter => {
            if !model.supports("reasoning") {
                return None;
            }
            match grok_wire(&model.id, effort) {
                GrokWire::NotGrok => {
                    // OpenRouter rejects `none` for Claude, whose newer models always
                    // think; `minimal` is its lightest accepted level.
                    Some(if effort == "none" && model.id.starts_with("anthropic/") {
                        "minimal"
                    } else {
                        effort
                    })
                }
                GrokWire::Omit => None,
                GrokWire::Send(effort) => Some(effort),
            }
        }
        ProviderKind::Ollama => {
            if !model.supports("reasoning") {
                return None;
            }
            Some(if effort == "max" { "high" } else { effort })
        }
        ProviderKind::OpenAiCompatible => match grok_wire(&model.id, effort) {
            GrokWire::NotGrok => Some(effort),
            GrokWire::Omit => None,
            GrokWire::Send(effort) => Some(effort),
        },
        // Configured on the client instead.
        ProviderKind::Anthropic => None,
    }
}

/// Request-level fields one service needs for one level, or `None` to send nothing.
fn request_fields(
    kind: ProviderKind,
    model: &ModelInfo,
    level: ThinkingLevel,
) -> Option<(&'static str, Map<String, Value>)> {
    let effort = effort_name(kind, model, level)?;
    let mut fields = Map::new();
    match kind {
        ProviderKind::OpenRouter => {
            fields.insert("reasoning".into(), json!({ "effort": effort }));
            Some((
                adk_model::openrouter::OPENROUTER_EXTENSION_NAMESPACE,
                fields,
            ))
        }
        ProviderKind::Ollama | ProviderKind::OpenAiCompatible => {
            fields.insert("reasoning_effort".into(), json!(effort));
            Some(("openai", fields))
        }
        ProviderKind::Anthropic => None,
    }
}

struct ThinkingModel {
    inner: Arc<dyn Llm>,
    namespace: &'static str,
    fields: Map<String, Value>,
}

/// Adds the level's request fields to every chat request this model sends.
pub(crate) fn wrap(
    inner: Arc<dyn Llm>,
    kind: ProviderKind,
    model: &ModelInfo,
    level: ThinkingLevel,
) -> Arc<dyn Llm> {
    match request_fields(kind, model, level) {
        Some((namespace, fields)) => Arc::new(ThinkingModel {
            inner,
            namespace,
            fields,
        }),
        None => inner,
    }
}

/// The level a Code session uses when the person left it at the model's default:
/// light reasoning, on whatever service and model this is. Reasoning models' defaults
/// think for tens of thousands of tokens before each file write (minutes of silence
/// per step), while the light level makes the same tool calls in seconds; anyone who
/// wants deeper thought picks a level, and that choice wins.
pub(crate) fn code_level(level: ThinkingLevel) -> Option<ThinkingLevel> {
    (level == ThinkingLevel::ModelDefault).then_some(ThinkingLevel::Low)
}

/// The Code session's reasoning default for this service and model, honouring a level
/// the person chose and models or services without a reasoning setting.
pub(crate) fn code_default(
    inner: Arc<dyn Llm>,
    kind: ProviderKind,
    model: &ModelInfo,
    level: ThinkingLevel,
) -> Arc<dyn Llm> {
    match code_level(level) {
        Some(level) => wrap(inner, kind, model, level),
        None => inner,
    }
}

fn apply(request: &mut LlmRequest, namespace: &str, fields: &Map<String, Value>) {
    let config = request.config.get_or_insert_default();
    if config.response_schema.is_some() {
        return;
    }
    let entry = config
        .extensions
        .entry(namespace)
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(existing) = entry.as_object_mut() {
        for (key, value) in fields {
            // A caller that already chose (for example, reasoning replay) wins.
            existing.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
}

/// True when the current turn contains an assistant tool call without a signed
/// thinking block. Sending extended thinking on that follow-up causes
/// Anthropic and Amazon Bedrock to fail with HTTP 400.
pub(crate) fn has_unsigned_tool_turn(contents: &[adk_core::Content]) -> bool {
    let start = contents
        .iter()
        .rposition(|content| {
            content.role == "user"
                && !content
                    .parts
                    .iter()
                    .any(|part| matches!(part, adk_core::Part::FunctionResponse { .. }))
        })
        .map_or(0, |index| index + 1);
    contents[start..].iter().any(|content| {
        content.role == "model"
            && content
                .parts
                .iter()
                .any(|part| matches!(part, adk_core::Part::FunctionCall { .. }))
            && !content.parts.iter().any(|part| {
                matches!(
                    part,
                    adk_core::Part::Thinking {
                        signature: Some(sig),
                        ..
                    } if !sig.is_empty()
                )
            })
    })
}

#[async_trait::async_trait]
impl Llm for ThinkingModel {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn schema_adapter(&self) -> &dyn adk_core::SchemaAdapter {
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
        if !(crate::openrouter::is_openrouter_namespace(self.namespace)
            && has_unsigned_tool_turn(&request.contents))
        {
            apply(&mut request, self.namespace, &self.fields);
        }
        self.inner.generate_content(request, stream).await
    }
}

/// Claude models released before adaptive thinking take a token budget instead.
fn needs_budget(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    id.contains("claude-3")
        || ["-4-0", "-4-1", "-4-5", "opus-4-2025", "sonnet-4-2025"]
            .iter()
            .any(|marker| id.contains(marker))
}

/// Thinking budget for a budget-only Claude model; always below `max_tokens`.
fn budget(level: ThinkingLevel, max_output: Option<u64>) -> Option<u32> {
    let wanted: u32 = match level {
        ThinkingLevel::ModelDefault | ThinkingLevel::Off => return None,
        ThinkingLevel::Low => 2_048,
        ThinkingLevel::Medium => 8_192,
        ThinkingLevel::High => 16_000,
        ThinkingLevel::Max => 32_000,
    };
    // Leave room for the visible answer inside the output limit.
    let ceiling = max_output
        .and_then(|limit| u32::try_from(limit).ok())
        .map_or(wanted, |limit| limit.saturating_sub(4_096));
    let budget = wanted.min(ceiling);
    (budget >= 1_024).then_some(budget)
}

/// The thinking budget a budget-only Claude client is built with, if any.
pub(crate) fn anthropic_budget(model: &ModelInfo, level: ThinkingLevel) -> Option<u32> {
    (model.supports("reasoning") && needs_budget(&model.id))
        .then(|| budget(level, model.max_output_tokens))
        .flatten()
}

/// Room a request must leave for the visible answer on top of the budget.
const ANSWER_ROOM: i64 = 1_024;

/// Sends each request to the Claude client it can succeed on.
///
/// A budget-only Claude model rejects a request whose output limit is not above
/// its thinking budget. The budget is fixed when the client is built, but the
/// limit is only known per request: saving memories asks for 8,192 tokens, a
/// goal review for 4,096, and a nearly full conversation gets a small allowance.
/// Those, requests for structured output, and follow-ups after an unsigned tool
/// call go to a client without thinking.
pub(crate) struct BudgetRoute {
    thinking: Arc<dyn Llm>,
    plain: Arc<dyn Llm>,
    budget: Option<u32>,
}

impl BudgetRoute {
    pub(crate) fn wrap(
        thinking: Arc<dyn Llm>,
        plain: Arc<dyn Llm>,
        budget: Option<u32>,
    ) -> Arc<dyn Llm> {
        Arc::new(Self {
            thinking,
            plain,
            budget,
        })
    }

    fn has_room(&self, request: &LlmRequest) -> bool {
        let Some(budget) = self.budget else {
            return true;
        };
        request.config.as_ref().is_none_or(|config| {
            config.response_schema.is_none()
                && config
                    .max_output_tokens
                    .is_none_or(|limit| i64::from(limit) >= i64::from(budget) + ANSWER_ROOM)
        })
    }
}

#[async_trait::async_trait]
impl Llm for BudgetRoute {
    fn name(&self) -> &str {
        self.thinking.name()
    }
    fn schema_adapter(&self) -> &dyn adk_core::SchemaAdapter {
        self.thinking.schema_adapter()
    }
    fn uses_interactions_api(&self) -> bool {
        self.thinking.uses_interactions_api()
    }
    async fn generate_content(
        &self,
        request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let model = if self.has_room(&request) && !has_unsigned_tool_turn(&request.contents) {
            &self.thinking
        } else {
            &self.plain
        };
        model.generate_content(request, stream).await
    }
}

/// Applies a level to an Anthropic client configuration.
pub(crate) fn anthropic_config(
    mut config: AnthropicConfig,
    model: &ModelInfo,
    level: ThinkingLevel,
) -> AnthropicConfig {
    if !model.supports("reasoning") {
        return config;
    }
    if needs_budget(&model.id) {
        if let Some(budget) = budget(level, model.max_output_tokens) {
            // This limit only applies to a request that carries none. Requests
            // normally carry their own, which `BudgetRoute` checks one by one.
            config = config
                .with_thinking_mode(ThinkingMode::Enabled {
                    budget_tokens: budget,
                })
                .with_max_tokens(budget.saturating_add(4_096));
        }
        return config;
    }
    let effort = match level {
        ThinkingLevel::ModelDefault => return config,
        // Newer Claude models cannot switch thinking off; the lowest effort is
        // the closest to "answer straight away".
        ThinkingLevel::Off | ThinkingLevel::Low => Effort::Low,
        ThinkingLevel::Medium => Effort::Medium,
        ThinkingLevel::High => Effort::High,
        ThinkingLevel::Max => Effort::Max,
    };
    if level == ThinkingLevel::Off {
        return config.with_effort(effort);
    }
    config
        .with_thinking_mode(ThinkingMode::Adaptive)
        .with_effort(effort)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_session_asks_for_light_reasoning_unless_a_level_was_chosen() {
        use super::code_level;
        assert_eq!(
            code_level(ThinkingLevel::ModelDefault),
            Some(ThinkingLevel::Low)
        );
        assert_eq!(code_level(ThinkingLevel::High), None);
        assert_eq!(code_level(ThinkingLevel::Off), None);
    }

    fn model(id: &str, params: &[&str]) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            supported_parameters: params.iter().map(|p| (*p).to_owned()).collect(),
            ..ModelInfo::default()
        }
    }

    fn sent(kind: ProviderKind, model: &ModelInfo, level: ThinkingLevel) -> Option<Value> {
        let (namespace, fields) = request_fields(kind, model, level)?;
        let mut request = LlmRequest::new("m", Vec::new());
        apply(&mut request, namespace, &fields);
        request.config?.extensions.get(namespace).cloned()
    }

    #[test]
    fn a_code_session_default_reaches_every_service_the_same_way() {
        use super::code_level;
        // Not tied to any model or vendor: the light level goes out through each
        // service's own setting, and a model or service without one gets nothing.
        let level = code_level(ThinkingLevel::ModelDefault).expect("light by default");
        let openrouter = model("some-vendor/some-model", &["reasoning", "tools"]);
        assert_eq!(
            sent(ProviderKind::OpenRouter, &openrouter, level),
            Some(json!({ "reasoning": { "effort": "low" } }))
        );
        let local = model("qwen3:8b", &["reasoning"]);
        assert_eq!(
            sent(ProviderKind::Ollama, &local, level),
            Some(json!({ "reasoning_effort": "low" }))
        );
        assert_eq!(
            sent(ProviderKind::OpenAiCompatible, &local, level),
            Some(json!({ "reasoning_effort": "low" }))
        );
        let plain = model("meta/llama-3", &["tools"]);
        assert_eq!(sent(ProviderKind::OpenRouter, &plain, level), None);
        assert_eq!(sent(ProviderKind::Ollama, &plain, level), None);
        // Anthropic's level lives on its client, so the request carries nothing extra.
        let claude = model("claude-opus-5-5", &["reasoning"]);
        assert_eq!(sent(ProviderKind::Anthropic, &claude, level), None);
        // A level the person chose is not overridden.
        assert_eq!(code_level(ThinkingLevel::High), None);
    }

    #[test]
    fn model_default_sends_nothing_anywhere() {
        let reasoning = model("openai/gpt-5", &["reasoning"]);
        for kind in [
            ProviderKind::OpenRouter,
            ProviderKind::Ollama,
            ProviderKind::OpenAiCompatible,
            ProviderKind::Anthropic,
        ] {
            assert_eq!(sent(kind, &reasoning, ThinkingLevel::ModelDefault), None);
        }
    }

    #[test]
    fn openrouter_uses_reasoning_effort_only_for_reasoning_models() {
        let reasoning = model("openai/gpt-5", &["reasoning", "tools"]);
        assert_eq!(
            sent(ProviderKind::OpenRouter, &reasoning, ThinkingLevel::High),
            Some(json!({ "reasoning": { "effort": "high" } }))
        );
        assert_eq!(
            sent(ProviderKind::OpenRouter, &reasoning, ThinkingLevel::Off),
            Some(json!({ "reasoning": { "effort": "none" } }))
        );
        let plain = model("meta/llama-3", &["tools"]);
        assert_eq!(
            sent(ProviderKind::OpenRouter, &plain, ThinkingLevel::Max),
            None
        );
        let claude = model("anthropic/claude-sonnet-5", &["reasoning"]);
        assert_eq!(
            sent(ProviderKind::OpenRouter, &claude, ThinkingLevel::Off),
            Some(json!({ "reasoning": { "effort": "minimal" } }))
        );
    }

    #[test]
    fn local_servers_get_reasoning_effort_in_the_body() {
        let any = model("qwen3:8b", &["reasoning"]);
        assert_eq!(
            sent(ProviderKind::Ollama, &any, ThinkingLevel::Max),
            Some(json!({ "reasoning_effort": "high" }))
        );
        assert_eq!(
            sent(ProviderKind::OpenAiCompatible, &any, ThinkingLevel::Max),
            Some(json!({ "reasoning_effort": "max" }))
        );
        assert_eq!(
            sent(ProviderKind::Ollama, &any, ThinkingLevel::Off),
            Some(json!({ "reasoning_effort": "none" }))
        );
    }

    #[test]
    fn existing_choices_and_structured_requests_are_respected() {
        let (namespace, fields) = request_fields(
            ProviderKind::OpenAiCompatible,
            &model("m", &[]),
            ThinkingLevel::High,
        )
        .expect("fields");
        let mut replay = LlmRequest::new("m", Vec::new());
        replay.config.get_or_insert_default().extensions.insert(
            "openai".into(),
            json!({ "reasoning_effort": "low", "max_tokens": 10 }),
        );
        apply(&mut replay, namespace, &fields);
        assert_eq!(
            replay.config.expect("config").extensions["openai"],
            json!({ "reasoning_effort": "low", "max_tokens": 10 })
        );

        let mut structured = LlmRequest::new("m", Vec::new());
        structured.config.get_or_insert_default().response_schema =
            Some(json!({ "type": "object" }));
        apply(&mut structured, namespace, &fields);
        assert!(structured.config.expect("config").extensions.is_empty());
    }

    #[test]
    fn anthropic_uses_adaptive_effort_on_new_models_and_budgets_on_old_ones() {
        let base = || AnthropicConfig::new("key", "m");
        let new = model("claude-opus-5-5", &["reasoning"]);
        let deep = anthropic_config(base(), &new, ThinkingLevel::High);
        assert_eq!(deep.thinking, Some(ThinkingMode::Adaptive));
        assert_eq!(deep.effort, Some(Effort::High));
        let off = anthropic_config(base(), &new, ThinkingLevel::Off);
        assert_eq!((off.thinking, off.effort), (None, Some(Effort::Low)));
        let default = anthropic_config(base(), &new, ThinkingLevel::ModelDefault);
        assert_eq!((default.thinking, default.effort), (None, None));

        let old = ModelInfo {
            max_output_tokens: Some(64_000),
            ..model("claude-sonnet-4-5-20250929", &["reasoning"])
        };
        let budgeted = anthropic_config(base(), &old, ThinkingLevel::Max);
        assert_eq!(
            budgeted.thinking,
            Some(ThinkingMode::Enabled {
                budget_tokens: 32_000
            })
        );
        assert!(budgeted.max_tokens.is_some_and(|tokens| tokens > 32_000));
        assert_eq!(budgeted.effort, None);
        let off = anthropic_config(base(), &old, ThinkingLevel::Off);
        assert_eq!(off.thinking, None);
    }

    #[test]
    fn models_that_cannot_think_get_nothing_from_ollama_or_anthropic() {
        let plain = model("qwen2.5-coder:7b", &["tools"]);
        assert_eq!(
            sent(ProviderKind::Ollama, &plain, ThinkingLevel::High),
            None
        );
        assert_eq!(sent(ProviderKind::Ollama, &plain, ThinkingLevel::Off), None);
        let haiku = model("claude-3-haiku-20240307", &[]);
        let config = anthropic_config(AnthropicConfig::new("key", "m"), &haiku, ThinkingLevel::Max);
        assert_eq!((config.thinking, config.effort), (None, None));
        // Compatible servers advertise nothing, so an explicit choice is still sent.
        assert_eq!(
            sent(ProviderKind::OpenAiCompatible, &plain, ThinkingLevel::Low),
            Some(json!({ "reasoning_effort": "low" }))
        );
    }

    #[test]
    fn budgets_stay_inside_small_output_limits() {
        assert_eq!(budget(ThinkingLevel::Max, Some(8_192)), Some(4_096));
        assert_eq!(budget(ThinkingLevel::Low, Some(4_096)), None);
        assert_eq!(budget(ThinkingLevel::High, None), Some(16_000));
    }

    fn reasoning(kind: ProviderKind, id: &str, level: ThinkingLevel) -> Option<Value> {
        sent(kind, &model(id, &["reasoning"]), level)
    }

    fn openrouter(id: &str, level: ThinkingLevel) -> Option<Value> {
        reasoning(ProviderKind::OpenRouter, id, level)
    }

    fn compatible(id: &str, level: ThinkingLevel) -> Option<Value> {
        reasoning(ProviderKind::OpenAiCompatible, id, level)
    }

    fn effort(value: &str) -> Value {
        json!({ "reasoning": { "effort": value } })
    }

    fn body(value: &str) -> Value {
        json!({ "reasoning_effort": value })
    }

    #[test]
    fn thinking_effort_matches_each_providers_current_rules() {
        let reasoning_model = model("openai/gpt-5", &["reasoning"]);
        for kind in [
            ProviderKind::OpenRouter,
            ProviderKind::Ollama,
            ProviderKind::OpenAiCompatible,
            ProviderKind::Anthropic,
        ] {
            assert_eq!(
                sent(kind, &reasoning_model, ThinkingLevel::ModelDefault),
                None,
                "AI decides sends nothing for {kind:?}"
            );
        }

        assert_eq!(
            openrouter("openai/gpt-5", ThinkingLevel::Off),
            Some(effort("none"))
        );
        assert_eq!(
            openrouter("openai/gpt-5", ThinkingLevel::Low),
            Some(effort("low"))
        );
        assert_eq!(
            openrouter("openai/gpt-5", ThinkingLevel::Medium),
            Some(effort("medium"))
        );
        assert_eq!(
            openrouter("openai/gpt-5", ThinkingLevel::High),
            Some(effort("high"))
        );
        assert_eq!(
            openrouter("openai/gpt-5", ThinkingLevel::Max),
            Some(effort("max"))
        );
        assert_eq!(
            sent(
                ProviderKind::OpenRouter,
                &model("meta/llama-3", &["tools"]),
                ThinkingLevel::Max
            ),
            None
        );
        assert_eq!(
            openrouter("anthropic/claude-sonnet-5", ThinkingLevel::Off),
            Some(effort("minimal"))
        );
        assert_eq!(
            openrouter("anthropic/claude-sonnet-5", ThinkingLevel::Max),
            Some(effort("max"))
        );

        let adaptive = model("claude-opus-5-5", &["reasoning"]);
        let base = || AnthropicConfig::new("key", "m");
        let off = anthropic_config(base(), &adaptive, ThinkingLevel::Off);
        assert_eq!((off.thinking, off.effort), (None, Some(Effort::Low)));
        let low = anthropic_config(base(), &adaptive, ThinkingLevel::Low);
        assert_eq!(
            (low.thinking, low.effort),
            (Some(ThinkingMode::Adaptive), Some(Effort::Low))
        );
        let medium = anthropic_config(base(), &adaptive, ThinkingLevel::Medium);
        assert_eq!(
            (medium.thinking, medium.effort),
            (Some(ThinkingMode::Adaptive), Some(Effort::Medium))
        );
        let high = anthropic_config(base(), &adaptive, ThinkingLevel::High);
        assert_eq!(
            (high.thinking, high.effort),
            (Some(ThinkingMode::Adaptive), Some(Effort::High))
        );
        let deep = anthropic_config(base(), &adaptive, ThinkingLevel::Max);
        assert_eq!(
            (deep.thinking, deep.effort),
            (Some(ThinkingMode::Adaptive), Some(Effort::Max))
        );
        let untouched = anthropic_config(base(), &adaptive, ThinkingLevel::ModelDefault);
        assert_eq!((untouched.thinking, untouched.effort), (None, None));
        let legacy = ModelInfo {
            max_output_tokens: Some(64_000),
            ..model("claude-3-7-sonnet", &["reasoning"])
        };
        assert_eq!(
            anthropic_config(base(), &legacy, ThinkingLevel::ModelDefault).thinking,
            None
        );
        assert_eq!(
            anthropic_config(base(), &legacy, ThinkingLevel::Off).thinking,
            None
        );
        assert_eq!(
            anthropic_config(base(), &legacy, ThinkingLevel::Low).thinking,
            Some(ThinkingMode::Enabled {
                budget_tokens: 2_048
            })
        );

        assert_eq!(
            reasoning(ProviderKind::Ollama, "qwen3:8b", ThinkingLevel::Off),
            Some(body("none"))
        );
        assert_eq!(
            reasoning(ProviderKind::Ollama, "qwen3:8b", ThinkingLevel::Max),
            Some(body("high"))
        );
        assert_eq!(
            reasoning(ProviderKind::Ollama, "qwen3:8b", ThinkingLevel::Medium),
            Some(body("medium"))
        );
        assert_eq!(
            sent(
                ProviderKind::Ollama,
                &model("qwen2.5:7b", &["tools"]),
                ThinkingLevel::High
            ),
            None
        );
        // Ollama keeps its own names even when the model id contains grok.
        assert_eq!(
            reasoning(ProviderKind::Ollama, "grok-4.6", ThinkingLevel::Off),
            Some(body("none"))
        );
        assert_eq!(
            reasoning(ProviderKind::Ollama, "grok-4.6", ThinkingLevel::Max),
            Some(body("high"))
        );

        for (level, name) in [
            (ThinkingLevel::Off, "none"),
            (ThinkingLevel::Low, "low"),
            (ThinkingLevel::Medium, "medium"),
            (ThinkingLevel::High, "high"),
            (ThinkingLevel::Max, "max"),
        ] {
            assert_eq!(
                compatible("local-model", level),
                Some(body(name)),
                "a compatible server keeps the level name {name}"
            );
        }

        let omitted = [
            "grok-3",
            "grok-3-latest",
            "grok-3-fast",
            "x-ai/grok-4",
            "grok-4-0709",
            "grok-4-latest",
            "grok-4-fast-reasoning",
            "x-ai/grok-4-fast-reasoning",
            "grok-4.20-multi-agent",
            "x-ai/grok-4.20-multi-agent",
            "grok-4.20-multi_agent",
        ];
        for id in omitted {
            for kind in [ProviderKind::OpenRouter, ProviderKind::OpenAiCompatible] {
                for level in ThinkingLevel::ALL {
                    assert_eq!(
                        reasoning(kind, id, level),
                        None,
                        "{kind:?} {id} {level:?} must not send a thinking parameter"
                    );
                }
            }
        }

        let cases = [
            ("grok-4.3", ThinkingLevel::Off, "none"),
            ("grok-4.3", ThinkingLevel::Low, "low"),
            ("grok-4.3", ThinkingLevel::Medium, "medium"),
            ("grok-4.3", ThinkingLevel::High, "high"),
            ("grok-4.3-latest", ThinkingLevel::Max, "high"),
            ("grok-4.5", ThinkingLevel::Off, "low"),
            ("grok-4.5", ThinkingLevel::Medium, "medium"),
            ("x-ai/grok-4.5", ThinkingLevel::Max, "high"),
            ("grok-4.6", ThinkingLevel::Off, "low"),
            ("grok-4.6", ThinkingLevel::Low, "low"),
            ("grok-4.6", ThinkingLevel::Medium, "medium"),
            ("grok-4.6", ThinkingLevel::High, "high"),
            ("grok-4.6", ThinkingLevel::Max, "xhigh"),
            ("x-ai/grok-4.7", ThinkingLevel::Off, "low"),
            ("grok-4.7", ThinkingLevel::Max, "xhigh"),
            ("grok-5", ThinkingLevel::Off, "low"),
            ("grok-5", ThinkingLevel::Max, "xhigh"),
            ("grok-3-mini", ThinkingLevel::Off, "low"),
            ("grok-3-mini", ThinkingLevel::Medium, "medium"),
            ("grok-3-mini", ThinkingLevel::Max, "high"),
            ("grok-4-fast-non-reasoning", ThinkingLevel::Off, "low"),
            ("grok-4-fast-non-reasoning", ThinkingLevel::Max, "high"),
            ("grok-4.20", ThinkingLevel::Off, "low"),
            ("grok-4.20", ThinkingLevel::Max, "high"),
        ];
        for (id, level, name) in cases {
            assert_eq!(
                openrouter(id, level),
                Some(effort(name)),
                "OpenRouter {id} {level:?}"
            );
            assert_eq!(
                compatible(id, level),
                Some(body(name)),
                "compatible {id} {level:?}"
            );
            assert_eq!(
                openrouter(id, ThinkingLevel::ModelDefault),
                None,
                "AI decides stays empty for {id}"
            );
        }
        assert_eq!(
            sent(
                ProviderKind::OpenRouter,
                &model("x-ai/grok-4.6", &["tools"]),
                ThinkingLevel::Max
            ),
            None,
            "OpenRouter still requires the reasoning capability"
        );

        let (namespace, fields) = request_fields(
            ProviderKind::OpenAiCompatible,
            &model("grok-4.6", &[]),
            ThinkingLevel::Max,
        )
        .expect("an explicit grok level has a field");
        let mut structured = LlmRequest::new("m", Vec::new());
        structured.config.get_or_insert_default().response_schema =
            Some(json!({ "type": "object" }));
        apply(&mut structured, namespace, &fields);
        assert!(
            structured.config.expect("config").extensions.is_empty(),
            "a structured request keeps no thinking setting"
        );
    }

    /// Says which client answered.
    struct Named(&'static str);

    #[async_trait::async_trait]
    impl Llm for Named {
        fn name(&self) -> &'static str {
            self.0
        }
        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let reply =
                adk_core::LlmResponse::new(adk_core::Content::new("model").with_text(self.0));
            Ok(Box::pin(futures::stream::once(async { Ok(reply) })))
        }
    }

    /// Regression: on Claude models that take a thinking budget, any request
    /// whose output limit was not above the budget was rejected: saving
    /// memories (8,192), the Code goal review (4,096), and a nearly full chat.
    #[test]
    fn a_request_without_room_for_the_thinking_budget_goes_out_without_thinking() {
        use futures::StreamExt as _;
        let old = ModelInfo {
            max_output_tokens: Some(64_000),
            ..model("claude-sonnet-4-5-20250929", &["reasoning"])
        };
        let answered_by = |level: ThinkingLevel, limit: Option<i32>, schema: bool| {
            let budget = anthropic_budget(&old, level).expect("a budget model");
            let route = BudgetRoute::wrap(
                Arc::new(Named("thinking")),
                Arc::new(Named("plain")),
                Some(budget),
            );
            let mut request = LlmRequest::new("m", Vec::new());
            let config = request.config.get_or_insert_default();
            config.max_output_tokens = limit;
            config.response_schema = schema.then(|| json!({"type": "object"}));
            futures::executor::block_on(async {
                let mut replies = route.generate_content(request, false).await.expect("reply");
                let reply = replies.next().await.expect("one").expect("ok");
                match &reply.content.expect("content").parts[0] {
                    adk_core::Part::Text { text } => text.clone(),
                    other => panic!("text expected, got {other:?}"),
                }
            })
        };
        for level in [
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
            ThinkingLevel::Max,
        ] {
            let budget =
                i32::try_from(anthropic_budget(&old, level).expect("budget")).expect("fits");
            // Whatever limit a request carries, thinking is only on with room above the budget.
            for limit in [4_096, 8_192, 12_000, 20_000, 50_000] {
                let thinking = answered_by(level, Some(limit), false) == "thinking";
                assert_eq!(thinking, limit >= budget + 1_024, "{level:?} {limit}");
            }
            assert_eq!(
                answered_by(level, Some(50_000), true),
                "plain",
                "structured output"
            );
            assert_eq!(answered_by(level, None, false), "thinking");
        }
        assert_eq!(
            answered_by(ThinkingLevel::Medium, Some(8_192), false),
            "plain",
            "memory"
        );
        assert_eq!(
            answered_by(ThinkingLevel::Medium, Some(4_096), false),
            "plain",
            "goal review"
        );
        assert_eq!(anthropic_budget(&old, ThinkingLevel::Off), None);
    }

    #[test]
    fn unsigned_tool_turn_detection_and_anthropic_route_guard() {
        use adk_core::{Content, Part};
        use futures::StreamExt as _;

        let call = |signature: Option<&str>| {
            let mut parts = Vec::new();
            if let Some(sig) = signature {
                parts.push(Part::Thinking {
                    thinking: "reasoning".into(),
                    signature: (!sig.is_empty()).then(|| sig.to_owned()),
                });
            }
            parts.push(Part::FunctionCall {
                name: "net".into(),
                args: json!({}),
                id: Some("c1".into()),
                thought_signature: None,
            });
            Content {
                role: "model".into(),
                parts,
            }
        };

        assert!(!has_unsigned_tool_turn(&[
            Content::new("user").with_text("hi")
        ]));
        assert!(!has_unsigned_tool_turn(&[
            Content::new("user").with_text("hi"),
            call(Some("sig-123")),
        ]));
        assert!(has_unsigned_tool_turn(&[
            Content::new("user").with_text("hi"),
            call(None),
        ]));
        assert!(has_unsigned_tool_turn(&[
            Content::new("user").with_text("hi"),
            call(Some("")),
        ]));
        // Earlier unsigned tool turn before the latest user prompt does not block this turn.
        assert!(!has_unsigned_tool_turn(&[
            Content::new("user").with_text("first"),
            call(None),
            Content::new("user").with_text("second"),
        ]));

        let route = BudgetRoute::wrap(Arc::new(Named("thinking")), Arc::new(Named("plain")), None);
        let unsigned = LlmRequest::new(
            "claude-sonnet-4-6",
            vec![Content::new("user").with_text("check"), call(None)],
        );
        let signed = LlmRequest::new(
            "claude-sonnet-4-6",
            vec![
                Content::new("user").with_text("check"),
                call(Some("sig-ok")),
            ],
        );
        let who = |req| {
            futures::executor::block_on(async {
                let mut stream = route.generate_content(req, false).await.expect("reply");
                match &stream
                    .next()
                    .await
                    .expect("one")
                    .expect("ok")
                    .content
                    .expect("content")
                    .parts[0]
                {
                    Part::Text { text } => text.clone(),
                    other => panic!("unexpected part {other:?}"),
                }
            })
        };
        assert_eq!(who(unsigned), "plain");
        assert_eq!(who(signed), "thinking");
    }
}
