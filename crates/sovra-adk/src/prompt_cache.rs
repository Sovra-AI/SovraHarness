//! Lets Claude on `OpenRouter` read what it was already sent at a tenth of the price.
//!
//! Every step of a message that uses tools sends the whole conversation again. Most
//! services keep the part they have seen by themselves. For Claude `OpenRouter` does so
//! only when a request asks, and keeping costs a quarter more than sending. So a
//! request asks once it carries a tool's result: another step nearly always follows.
//! The cache holds for five minutes and never leaves the service that answers.
//! <https://openrouter.ai/docs/features/prompt-caching>

use std::sync::Arc;

use adk_core::{Llm, LlmRequest, LlmResponseStream, Part};
use serde_json::{Map, Value, json};
use sovra_core::models::{ModelInfo, ProviderKind};

struct Cached(Arc<dyn Llm>);

/// `inner`, asking for the cache where the service waits to be asked.
pub(crate) fn wrap(inner: Arc<dyn Llm>, kind: ProviderKind, model: &ModelInfo) -> Arc<dyn Llm> {
    if kind == ProviderKind::OpenRouter && model.id.starts_with("anthropic/") {
        Arc::new(Cached(inner))
    } else {
        inner
    }
}

/// Whether a tool has answered in this conversation.
fn has_worked(request: &LlmRequest) -> bool {
    request
        .contents
        .iter()
        .flat_map(|content| &content.parts)
        .any(|part| matches!(part, Part::FunctionResponse { .. }))
}

#[async_trait::async_trait]
impl Llm for Cached {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn schema_adapter(&self) -> &dyn adk_core::SchemaAdapter {
        self.0.schema_adapter()
    }
    fn uses_interactions_api(&self) -> bool {
        self.0.uses_interactions_api()
    }
    async fn generate_content(
        &self,
        mut request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        if has_worked(&request) {
            let options = request
                .config
                .get_or_insert_default()
                .extensions
                .entry(adk_model::openrouter::OPENROUTER_EXTENSION_NAMESPACE)
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(options) = options.as_object_mut() {
                options.insert("cache_control".into(), json!({ "type": "ephemeral" }));
            }
        }
        self.0.generate_content(request, stream).await
    }
}
