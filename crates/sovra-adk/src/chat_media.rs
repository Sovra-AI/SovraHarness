//! The `list_viewable_items` and `show_in_chat` tools: let agents discover
//! recordings, saved artifacts, project documents, and chat attachments for the
//! current conversation and present them as interactive inline cards.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use adk_core::{Tool, ToolContext};
use serde_json::{Value, json};
use sovra_core::AgUiWidget;
use sovra_core::chat_media::{ChatMediaItem, ChatMediaProvider};

pub(crate) const LIST_VIEWABLE_ITEMS_TOOL: &str = "list_viewable_items";
pub(crate) const SHOW_IN_CHAT_TOOL: &str = "show_in_chat";

const KIND_FILTERS: &[&str] = &[
    "recording",
    "artifact",
    "project_source",
    "attachment",
    "audio",
    "video",
    "image",
    "pdf",
    "document",
    "code",
    "table",
    "webpage",
    "diagram",
    "screen",
    "file",
];

const SOURCE_KINDS: &[&str] = &["recording", "artifact", "project_source", "attachment"];

pub(crate) const INSTRUCTION: &str = "\
When the person asks to play a recording, view or show a document, open an attachment, or see an \
artifact in chat, call list_viewable_items first to find the exact source_kind, id, and optional \
scope_id, then call show_in_chat to place the playable or viewable card inline in the reply. Do \
not dump raw file text or claim you cannot play recordings when show_in_chat is available. Never \
invent IDs or file paths, and never claim you played audio on this computer's speakers — the \
inline card plays or opens on whichever device the person is using (phone or computer).";

/// Thread-safe per-session queue of `ChatMediaItem`s produced by `show_in_chat`
/// during a turn, drained into `Event::AgUiSurface` events as the turn streams.
#[derive(Clone, Default)]
pub(crate) struct CollectedMedia(Arc<Mutex<HashMap<String, Vec<ChatMediaItem>>>>);

impl CollectedMedia {
    pub(crate) fn push(&self, session_id: &str, item: ChatMediaItem) {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.entry(session_id.to_owned()).or_default().push(item);
    }

    pub(crate) fn drain(&self, session_id: &str) -> Vec<AgUiWidget> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .remove(session_id)
            .unwrap_or_default()
            .into_iter()
            .map(AgUiWidget::MediaItem)
            .collect()
    }
}

impl crate::AdkHarness {
    /// Attaches a runtime-owned [`ChatMediaProvider`] and registers
    /// `list_viewable_items` and `show_in_chat` when tools are enabled.
    #[must_use]
    pub fn with_chat_media_provider(mut self, provider: Arc<dyn ChatMediaProvider>) -> Self {
        let collector = CollectedMedia::default();
        self.chat_media_provider = Some(Arc::clone(&provider));
        self.chat_media_widgets = collector.clone();
        if !self.tools_enabled {
            return self;
        }
        let mut tools = self.base_tools.clone();
        tools.retain(|tool| !is_chat_media_tool(tool.name()));
        tools.push(list_viewable_items_tool(Arc::clone(&provider)));
        tools.push(show_in_chat_tool(provider, collector));
        match self.rebuild(self.base_instruction.clone(), tools) {
            Ok(mut harness) => {
                harness.chat_media_provider = self.chat_media_provider;
                harness.chat_media_widgets = self.chat_media_widgets;
                harness
            }
            Err(error) => {
                tracing::warn!(%error, "failed to rebuild harness with chat media tools");
                self
            }
        }
    }
}

pub(crate) fn is_chat_media_tool(name: &str) -> bool {
    matches!(name, LIST_VIEWABLE_ITEMS_TOOL | SHOW_IN_CHAT_TOOL)
}

fn list_viewable_items_tool(provider: Arc<dyn ChatMediaProvider>) -> Arc<dyn Tool> {
    Arc::new(ListViewableItemsTool {
        provider,
        fixed_session_id: None,
    })
}

fn show_in_chat_tool(
    provider: Arc<dyn ChatMediaProvider>,
    collector: CollectedMedia,
) -> Arc<dyn Tool> {
    Arc::new(ShowInChatTool {
        provider,
        collector,
        fixed_session_id: None,
    })
}

/// Lists recordings, artifacts, project documents, and chat attachments that
/// may be shown inline in the current chat. Never returns raw paths or bytes.
pub(crate) struct ListViewableItemsTool {
    provider: Arc<dyn ChatMediaProvider>,
    fixed_session_id: Option<String>,
}

impl ListViewableItemsTool {
    #[cfg(test)]
    pub(crate) fn new(provider: Arc<dyn ChatMediaProvider>, session_id: impl Into<String>) -> Self {
        Self {
            provider,
            fixed_session_id: Some(session_id.into()),
        }
    }
}

#[async_trait::async_trait]
impl Tool for ListViewableItemsTool {
    fn name(&self) -> &str {
        LIST_VIEWABLE_ITEMS_TOOL
    }

    fn description(&self) -> &'static str {
        "List recordings, saved artifacts, project documents, and chat attachments you can show inline in this conversation. Returns summaries with source_kind, id, and optional scope_id (never raw paths or audio bytes)."
    }

    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "properties": {
                "kind_filter": {
                    "type": "string",
                    "enum": KIND_FILTERS,
                    "description": "Optional filter by source kind or media kind."
                },
                "query": {
                    "type": "string",
                    "description": "Optional search words to narrow results by title or filename."
                }
            }
        }))
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn is_concurrency_safe(&self) -> bool {
        true
    }

    async fn execute(&self, ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        let session_id = self
            .fixed_session_id
            .as_deref()
            .unwrap_or_else(|| ctx.session_id());
        let kind_filter = args
            .get("kind_filter")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(kind) = kind_filter
            && !KIND_FILTERS.contains(&kind)
        {
            return Ok(json!({
                "items": [],
                "error": format!("Unsupported kind_filter \"{kind}\"."),
            }));
        }
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match self
            .provider
            .list_viewable(session_id, kind_filter, query)
            .await
        {
            Ok(items) => Ok(json!({ "items": items })),
            Err(error) => Ok(json!({ "items": [], "error": error })),
        }
    }
}

/// Resolves an authorized recording, artifact, project document, or attachment
/// and attaches an inline playable/viewable card to the current reply.
pub(crate) struct ShowInChatTool {
    provider: Arc<dyn ChatMediaProvider>,
    collector: CollectedMedia,
    fixed_session_id: Option<String>,
}

impl ShowInChatTool {
    #[cfg(test)]
    pub(crate) fn new(
        provider: Arc<dyn ChatMediaProvider>,
        session_id: impl Into<String>,
        collector: CollectedMedia,
    ) -> Self {
        Self {
            provider,
            collector,
            fixed_session_id: Some(session_id.into()),
        }
    }
}

#[async_trait::async_trait]
impl Tool for ShowInChatTool {
    fn name(&self) -> &str {
        SHOW_IN_CHAT_TOOL
    }

    fn description(&self) -> &'static str {
        "Show a recording, saved artifact, project document, or chat attachment inline in this chat as an interactive playable or viewable card. Call list_viewable_items first to get source_kind, id, and optional scope_id. The card plays or opens on whichever device the person is using (phone or computer)."
    }

    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "properties": {
                "source_kind": {
                    "type": "string",
                    "enum": SOURCE_KINDS,
                    "description": "Item origin from list_viewable_items."
                },
                "id": {
                    "type": "string",
                    "description": "Exact item id from list_viewable_items."
                },
                "scope_id": {
                    "type": "string",
                    "description": "Optional project_id or chat_id scope from list_viewable_items."
                }
            },
            "required": ["source_kind", "id"]
        }))
    }

    async fn execute(&self, ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        let session_id = self
            .fixed_session_id
            .as_deref()
            .unwrap_or_else(|| ctx.session_id());
        let Some(source_kind) = args
            .get("source_kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| SOURCE_KINDS.contains(s))
        else {
            return Ok(json!({
                "shown": false,
                "error": "source_kind must be one of recording, artifact, project_source, or attachment.",
            }));
        };
        let Some(id) = args
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(json!({
                "shown": false,
                "error": "id is required.",
            }));
        };
        let scope_id = args
            .get("scope_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match self
            .provider
            .resolve_for_chat(session_id, source_kind, id, scope_id)
            .await
        {
            Ok(item) => {
                let id = item.id.clone();
                let title = item.title.clone();
                let media_kind = item.media_kind;
                let source_kind = item.source.source_kind();
                self.collector.push(session_id, item);
                Ok(json!({
                    "shown": true,
                    "id": id,
                    "title": title,
                    "media_kind": media_kind,
                    "source_kind": source_kind,
                    "message": "This item is now shown inline in the chat as an interactive card. It plays or opens on whichever device the person is using (phone or computer)."
                }))
            }
            Err(error) => Ok(json!({ "shown": false, "error": error })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_core::{Content, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part};
    use sovra_core::artifacts::ArtifactKind;
    use sovra_core::chat_media::{ChatMediaKind, ChatMediaSource, ViewableItemSummary};

    struct FakeProvider {
        items: Vec<(String, Option<String>, ChatMediaItem)>,
    }

    impl FakeProvider {
        fn sample() -> Self {
            Self {
                items: vec![
                    (
                        "sess-1".into(),
                        Some("proj-1".into()),
                        ChatMediaItem {
                            id: "rec-1".into(),
                            title: "Weekly standup".into(),
                            file_name: "standup.wav".into(),
                            mime_type: "audio/wav".into(),
                            media_kind: ChatMediaKind::Audio,
                            size_bytes: Some(4096),
                            duration_ms: Some(12_000),
                            language: None,
                            preview_text: None,
                            source: ChatMediaSource::Recording {
                                project_id: "proj-1".into(),
                                name: "standup.wav".into(),
                                recorded_at_ms: 100,
                            },
                        },
                    ),
                    (
                        "sess-1".into(),
                        None,
                        ChatMediaItem {
                            id: "art-1".into(),
                            title: "Launch plan".into(),
                            file_name: "launch-plan.md".into(),
                            mime_type: "text/markdown".into(),
                            media_kind: ChatMediaKind::Document,
                            size_bytes: Some(512),
                            duration_ms: None,
                            language: None,
                            preview_text: Some("Step 1".into()),
                            source: ChatMediaSource::Artifact {
                                artifact_id: "art-1".into(),
                                artifact_kind: ArtifactKind::Document,
                                updated_at_ms: Some(200),
                            },
                        },
                    ),
                    (
                        "sess-1".into(),
                        Some("proj-1".into()),
                        ChatMediaItem {
                            id: "src-1".into(),
                            title: "Budget PDF".into(),
                            file_name: "budget.pdf".into(),
                            mime_type: "application/pdf".into(),
                            media_kind: ChatMediaKind::Pdf,
                            size_bytes: Some(1024),
                            duration_ms: None,
                            language: None,
                            preview_text: None,
                            source: ChatMediaSource::ProjectSource {
                                project_id: "proj-1".into(),
                                source_id: "src-1".into(),
                                updated_at_ms: 300,
                            },
                        },
                    ),
                    (
                        "sess-1".into(),
                        Some("sess-1".into()),
                        ChatMediaItem {
                            id: "att-1".into(),
                            title: "Photo".into(),
                            file_name: "photo.png".into(),
                            mime_type: "image/png".into(),
                            media_kind: ChatMediaKind::Image,
                            size_bytes: Some(2048),
                            duration_ms: None,
                            language: None,
                            preview_text: None,
                            source: ChatMediaSource::Attachment {
                                chat_id: "sess-1".into(),
                                attachment_id: "att-1".into(),
                            },
                        },
                    ),
                    (
                        "other-session".into(),
                        Some("proj-secret".into()),
                        ChatMediaItem {
                            id: "secret-1".into(),
                            title: "Private recording".into(),
                            file_name: "secret.wav".into(),
                            mime_type: "audio/wav".into(),
                            media_kind: ChatMediaKind::Audio,
                            size_bytes: Some(100),
                            duration_ms: Some(5000),
                            language: None,
                            preview_text: None,
                            source: ChatMediaSource::Recording {
                                project_id: "proj-secret".into(),
                                name: "secret.wav".into(),
                                recorded_at_ms: 400,
                            },
                        },
                    ),
                ],
            }
        }
    }

    #[async_trait::async_trait]
    impl ChatMediaProvider for FakeProvider {
        async fn list_viewable(
            &self,
            session_id: &str,
            kind_filter: Option<&str>,
            query: Option<&str>,
        ) -> Result<Vec<ViewableItemSummary>, String> {
            let needle = query.map(str::to_ascii_lowercase);
            Ok(self
                .items
                .iter()
                .filter(|(owner, _, _)| owner == session_id)
                .filter(|(_, _, item)| match kind_filter {
                    None => true,
                    Some(filter) => {
                        item.source.source_kind() == filter || item.media_kind.as_wire() == filter
                    }
                })
                .filter(|(_, _, item)| match &needle {
                    None => true,
                    Some(q) => {
                        item.title.to_ascii_lowercase().contains(q)
                            || item.file_name.to_ascii_lowercase().contains(q)
                    }
                })
                .map(|(_, scope_id, item)| ViewableItemSummary {
                    source_kind: item.source.source_kind().to_owned(),
                    id: item.id.clone(),
                    scope_id: scope_id.clone(),
                    title: item.title.clone(),
                    file_name: item.file_name.clone(),
                    media_kind: item.media_kind,
                    mime_type: item.mime_type.clone(),
                    size_bytes: item.size_bytes,
                    duration_ms: item.duration_ms,
                    detail: item.media_kind.label().to_owned(),
                })
                .collect())
        }

        async fn resolve_for_chat(
            &self,
            session_id: &str,
            source_kind: &str,
            id: &str,
            scope_id: Option<&str>,
        ) -> Result<ChatMediaItem, String> {
            self.items
                .iter()
                .find(|(owner, item_scope, item)| {
                    owner == session_id
                        && item.source.source_kind() == source_kind
                        && item.id == id
                        && (scope_id.is_none() || item_scope.as_deref() == scope_id)
                })
                .map(|(_, _, item)| item.clone())
                .ok_or_else(|| "Item not found or not allowed in this chat.".to_owned())
        }
    }

    struct MediaScriptModel;

    #[async_trait::async_trait]
    impl Llm for MediaScriptModel {
        fn name(&self) -> &'static str {
            "media-script"
        }

        async fn generate_content(
            &self,
            request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let response = |name: &str| {
                request
                    .contents
                    .iter()
                    .flat_map(|content| &content.parts)
                    .find_map(|part| {
                        if let Part::FunctionResponse {
                            function_response, ..
                        } = part
                            && function_response.name == name
                        {
                            Some(function_response.response.clone())
                        } else {
                            None
                        }
                    })
            };
            let system_text: String = request
                .contents
                .iter()
                .filter(|c| c.role == "system")
                .flat_map(|c| &c.parts)
                .filter_map(|p| match p {
                    Part::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(system_text.contains("list_viewable_items"), "{system_text}");
            assert!(system_text.contains("show_in_chat"), "{system_text}");
            assert!(system_text.contains("speakers"), "{system_text}");

            let part = if let Some(shown) = response(SHOW_IN_CHAT_TOOL) {
                assert_eq!(shown["shown"], true);
                assert!(
                    shown["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("phone or computer"))
                );
                Part::Text {
                    text: "Here is your standup recording.".into(),
                }
            } else if let Some(listed) = response(LIST_VIEWABLE_ITEMS_TOOL) {
                let first = &listed["items"][0];
                assert_eq!(first["id"], "rec-1");
                Part::FunctionCall {
                    name: SHOW_IN_CHAT_TOOL.into(),
                    args: json!({
                        "source_kind": first["source_kind"],
                        "id": first["id"],
                        "scope_id": first["scope_id"],
                    }),
                    id: Some("call-show".into()),
                    thought_signature: None,
                }
            } else {
                assert!(request.tools.contains_key(LIST_VIEWABLE_ITEMS_TOOL));
                assert!(request.tools.contains_key(SHOW_IN_CHAT_TOOL));
                Part::FunctionCall {
                    name: LIST_VIEWABLE_ITEMS_TOOL.into(),
                    args: json!({ "kind_filter": "recording", "query": "standup" }),
                    id: Some("call-list".into()),
                    thought_signature: None,
                }
            };
            Ok(Box::pin(futures::stream::once(async move {
                Ok(LlmResponse::new(Content {
                    role: "model".into(),
                    parts: vec![part],
                }))
            })))
        }
    }

    struct DummyCtx {
        session_id: String,
    }

    impl adk_core::ReadonlyContext for DummyCtx {
        fn invocation_id(&self) -> &'static str {
            "inv"
        }
        fn agent_name(&self) -> &'static str {
            "test"
        }
        fn user_id(&self) -> &'static str {
            "user"
        }
        fn app_name(&self) -> &'static str {
            "app"
        }
        fn session_id(&self) -> &str {
            &self.session_id
        }
        fn branch(&self) -> &'static str {
            ""
        }
        fn user_content(&self) -> &Content {
            static EMPTY: std::sync::OnceLock<Content> = std::sync::OnceLock::new();
            EMPTY.get_or_init(|| Content::new("user"))
        }
    }

    impl adk_core::CallbackContext for DummyCtx {
        fn artifacts(&self) -> Option<Arc<dyn adk_core::Artifacts>> {
            None
        }
    }

    #[async_trait::async_trait]
    impl ToolContext for DummyCtx {
        fn function_call_id(&self) -> &'static str {
            "call-1"
        }
        fn actions(&self) -> adk_core::EventActions {
            adk_core::EventActions::default()
        }
        fn set_actions(&self, _actions: adk_core::EventActions) {}
        async fn search_memory(
            &self,
            _query: &str,
        ) -> adk_core::Result<Vec<adk_core::MemoryEntry>> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn list_viewable_items_filters_and_returns_summaries() {
        let provider: Arc<dyn ChatMediaProvider> = Arc::new(FakeProvider::sample());
        let tool = ListViewableItemsTool::new(provider, "sess-1");
        let ctx: Arc<dyn ToolContext> = Arc::new(DummyCtx {
            session_id: "sess-1".into(),
        });

        let all = tool.execute(Arc::clone(&ctx), json!({})).await.unwrap();
        assert_eq!(all["items"].as_array().unwrap().len(), 4);

        let recordings = tool
            .execute(Arc::clone(&ctx), json!({ "kind_filter": "recording" }))
            .await
            .unwrap();
        assert_eq!(recordings["items"].as_array().unwrap().len(), 1);
        assert_eq!(recordings["items"][0]["id"], "rec-1");
        assert!(recordings["items"][0].get("path").is_none());

        let pdfs = tool
            .execute(
                Arc::clone(&ctx),
                json!({ "kind_filter": "pdf", "query": "budget" }),
            )
            .await
            .unwrap();
        assert_eq!(pdfs["items"].as_array().unwrap().len(), 1);
        assert_eq!(pdfs["items"][0]["id"], "src-1");

        let bad = tool
            .execute(Arc::clone(&ctx), json!({ "kind_filter": "unknown_kind" }))
            .await
            .unwrap();
        assert_eq!(bad["items"].as_array().unwrap().len(), 0);
        assert!(bad["error"].as_str().is_some());
    }

    #[tokio::test]
    async fn show_in_chat_resolves_all_sources_and_rejects_unauthorized_ids() {
        let provider: Arc<dyn ChatMediaProvider> = Arc::new(FakeProvider::sample());
        let collector = CollectedMedia::default();
        let tool = ShowInChatTool::new(provider, "sess-1", collector.clone());
        let ctx: Arc<dyn ToolContext> = Arc::new(DummyCtx {
            session_id: "sess-1".into(),
        });

        for (source_kind, id, scope_id) in [
            ("recording", "rec-1", Some("proj-1")),
            ("artifact", "art-1", None),
            ("project_source", "src-1", Some("proj-1")),
            ("attachment", "att-1", Some("sess-1")),
        ] {
            let mut args = json!({ "source_kind": source_kind, "id": id });
            if let Some(scope) = scope_id {
                args["scope_id"] = json!(scope);
            }
            let res = tool.execute(Arc::clone(&ctx), args).await.unwrap();
            assert_eq!(res["shown"], true, "failed for {source_kind}/{id}: {res}");
            assert_eq!(res["id"], id);
        }

        let widgets = collector.drain("sess-1");
        assert_eq!(widgets.len(), 4);
        assert!(
            widgets
                .iter()
                .all(|w| matches!(w, AgUiWidget::MediaItem(_)))
        );

        // Unauthorized / cross-session / invalid source_kind emit nothing.
        let unauth = tool
            .execute(
                Arc::clone(&ctx),
                json!({ "source_kind": "recording", "id": "secret-1", "scope_id": "proj-secret" }),
            )
            .await
            .unwrap();
        assert_eq!(unauth["shown"], false);

        let missing = tool
            .execute(
                Arc::clone(&ctx),
                json!({ "source_kind": "artifact", "id": "does-not-exist" }),
            )
            .await
            .unwrap();
        assert_eq!(missing["shown"], false);

        let bad_kind = tool
            .execute(
                Arc::clone(&ctx),
                json!({ "source_kind": "local_file", "id": "/etc/passwd" }),
            )
            .await
            .unwrap();
        assert_eq!(bad_kind["shown"], false);

        assert_eq!(collector.drain("sess-1"), Vec::new());
    }

    #[tokio::test]
    async fn harness_emits_media_item_surface_and_strips_for_untrusted_sender() {
        let provider: Arc<dyn ChatMediaProvider> = Arc::new(FakeProvider::sample());
        let harness = crate::AdkHarness::with_llm_and_tools(
            &sovra_core::AgentConfig::default(),
            Arc::new(MediaScriptModel),
            crate::native_ui::tools(),
        )
        .unwrap()
        .with_chat_media_provider(provider);

        let untrusted = harness.for_untrusted_sender().unwrap();
        assert!(untrusted.offered_tools().is_empty());
        assert!(untrusted.chat_media_provider.is_none());

        let (tx, rx) = async_channel::unbounded();
        harness
            .run_prompt("sess-1", "Play my weekly standup recording", &tx)
            .await;
        let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            events.iter().any(|event| matches!(
                event,
                sovra_core::Event::AgUiSurface {
                    session_id,
                    widget: AgUiWidget::MediaItem(item),
                } if session_id == "sess-1" && item.id == "rec-1"
            )),
            "expected MediaItem surface in {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, sovra_core::Event::AgentCompleted { .. }))
        );
    }
}
