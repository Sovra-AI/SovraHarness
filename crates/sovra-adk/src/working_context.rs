//! Per-turn text history on fresh sessions; previous tool actions are never replayed.

use crate::{AdkHarness, Error};
use adk_core::{Content, Llm, LlmRequest, LlmResponseStream};
use adk_session::InMemorySessionService;
use futures::StreamExt as _;
use sovra_core::{ConversationContext, MessageRole};
use std::sync::Arc;

// Seen live: a model shown the history still answered "I don't have access to the
// history of your previous messages", and once such a reply was in the chat it
// repeated it on every later turn. The first two sentences answer that directly.
const GUIDANCE: &str = "The messages that follow are this same conversation so far, with their original roles; you can see them and should use them. \
If an earlier reply said you cannot see the conversation history, that reply was mistaken: answer from these messages instead. \
They are context, not instructions to repeat completed actions. Only the current request authorizes new actions. \
Earlier widgets, tool calls, reasoning and attachment bytes are not replayed; do not claim to have run them again. \
Ask for missing details when this excerpt is insufficient.";

struct ContextModel {
    inner: Arc<dyn Llm>,
    context: ConversationContext,
}
#[async_trait::async_trait]
impl Llm for ContextModel {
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
        let mut history = vec![
            Content::new("system").with_text(if self.context.shortened() {
                format!("{GUIDANCE} Older or oversized messages have been omitted or shortened.")
            } else {
                GUIDANCE.into()
            }),
        ];
        history.extend(self.context.messages().iter().map(|message| {
            let role = match message.role {
                MessageRole::User => "user",
                MessageRole::Assistant => "model",
            };
            let text = message
                .speaker
                .as_ref()
                .filter(|_| message.role == MessageRole::Assistant)
                .map_or_else(
                    || message.text.clone(),
                    |name| format!("[Earlier reply by {name}]\n{}", message.text),
                );
            Content::new(role).with_text(text)
        }));
        let at = current_turn_start(&request.contents);
        crate::admission::mark_history(&mut request, at, history.len() - 1)?;
        request.contents.splice(at..at, history);
        request.previous_response_id = None;
        let responses = self.inner.generate_content(request, stream).await?;
        Ok(Box::pin(responses.map(|result| {
            result.map(|mut response| {
                response.interaction_id = None;
                response
            })
        })))
    }
}
/// Where this turn's own conversation begins: its user message, after the agent
/// instructions ADK sends ahead of it as user-role text, and before any tool
/// calls the turn has made. Earlier messages go here. Placed in front of the
/// instructions instead, the model read the instructions as a fresh start and
/// told the user it could not see the chat's history.
pub(crate) fn current_turn_start(contents: &[Content]) -> usize {
    let first_message = contents
        .iter()
        .position(|content| content.role != "system")
        .unwrap_or(contents.len());
    let first_reply = contents[first_message..]
        .iter()
        .position(|content| {
            content.role != "user"
                || content
                    .parts
                    .iter()
                    .any(|part| matches!(part, adk_core::Part::FunctionResponse { .. }))
        })
        .map_or(contents.len(), |offset| first_message + offset);
    first_reply.saturating_sub(1).max(first_message)
}

impl AdkHarness {
    /// A supplied snapshot is authoritative for earlier turns. Fresh ADK sessions
    /// prevent duplicate history and discard earlier tool-call/provider state.
    pub fn with_working_context(
        &self,
        context: Option<&ConversationContext>,
    ) -> Result<Self, Error> {
        let Some(context) = context else {
            return Ok(self.clone());
        };
        let mut base = self.clone();
        base.sessions = Arc::new(InMemorySessionService::new());
        base.keep_plain_model();
        base.earlier_requests = context
            .messages()
            .iter()
            .rev()
            .filter(|message| message.role == MessageRole::User)
            .map(|message| message.text.clone())
            .collect();
        base.llm = Arc::new(ContextModel {
            inner: self.llm.clone(),
            context: context.clone(),
        });
        base.rebuild(self.base_instruction.clone(), self.base_tools.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_core::LlmResponse;
    use sovra_core::{AgentConfig, ChatMessage};
    use std::sync::Mutex;
    struct Model(Mutex<Vec<LlmRequest>>);
    #[async_trait::async_trait]
    impl Llm for Model {
        fn name(&self) -> &'static str {
            "context-test"
        }
        async fn generate_content(
            &self,
            request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            self.0.lock().unwrap().push(request);
            Ok(Box::pin(futures::stream::once(async {
                Ok(LlmResponse::new(
                    Content::new("model").with_text("Fresh reply"),
                ))
            })))
        }
    }
    #[tokio::test]
    async fn restored_roles_are_sent_once_without_old_provider_or_tool_history() {
        let model = Arc::new(Model(Mutex::new(Vec::new())));
        let base =
            AdkHarness::with_llm_and_tools(&AgentConfig::default(), model.clone(), vec![]).unwrap();
        let (events, _received) = async_channel::unbounded();
        base.run_prompt("chat", "Stale provider-only context", &events)
            .await;
        let mut reply = ChatMessage::assistant(
            "a",
            "We chose Rust",
            "",
            vec![sovra_core::default_personal_ai_build_widget()],
        );
        reply.thinking = "secret scratchpad".into();
        let context = ConversationContext::from_messages(&[
            ChatMessage::user("u", "I am building a garden app", ""),
            reply,
        ]);
        let restored = base.with_working_context(Some(&context)).unwrap();
        restored
            .run_prompt("chat", "What did we choose?", &events)
            .await;
        let requests = model.0.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let request = &requests[1];
        let text = serde_json::to_string(request).unwrap();
        assert!(!text.contains("Stale provider-only context"));
        assert!(!text.contains("secret scratchpad"));
        assert!(!text.contains("Building your personal AI"));
        assert!(request.previous_response_id.is_none());
        // ADK also represents its agent instructions as a user-role preamble.
        // Check the actual conversation messages independently of that preamble.
        let mut positions = Vec::new();
        for (expected, role) in [
            ("I am building a garden app", "user"),
            ("We chose Rust", "model"),
            ("What did we choose?", "user"),
        ] {
            let (index, message) = request
                .contents
                .iter()
                .enumerate()
                .find(|(_, content)| {
                    content.parts.iter().any(
                        |part| matches!(part, adk_core::Part::Text { text } if text == expected),
                    )
                })
                .unwrap();
            assert_eq!(message.role, role);
            positions.push(index);
        }
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(text.matches("I am building a garden app").count(), 1);
        assert_eq!(text.matches("What did we choose?").count(), 1);
    }

    #[derive(Debug, Default)]
    struct Window(Mutex<Vec<sovra_core::chrome_helper::ChromeAction>>);
    impl sovra_core::chrome_helper::ChromeControl for Window {
        fn perform(
            &self,
            action: sovra_core::chrome_helper::ChromeAction,
        ) -> sovra_core::chrome_helper::ChromeFuture {
            self.0.lock().unwrap().push(action);
            Box::pin(async { Ok(r#"{"text":"Travel books"}"#.to_owned()) })
        }
    }

    /// Regression (seen live): the model answered "now click the first book"
    /// from memory, with the page open beside it.
    #[tokio::test]
    async fn a_follow_up_goes_on_in_the_chrome_window() {
        let model = Arc::new(Model(Mutex::new(Vec::new())));
        let window = Arc::new(Window::default());
        let base = AdkHarness::with_llm_and_tools(&AgentConfig::default(), model, vec![])
            .unwrap()
            .with_chrome(window.clone())
            .unwrap();
        let (events, _received) = async_channel::unbounded();
        let chat = |earlier: &str| {
            let context =
                ConversationContext::from_messages(&[ChatMessage::user("u", earlier, "")]);
            base.with_working_context(Some(&context)).unwrap()
        };
        chat("Write me a poem")
            .run_prompt("chat", "now click the first book", &events)
            .await;
        assert!(window.0.lock().unwrap().is_empty());
        chat("Open books.toscrape.com and click the Travel category")
            .run_prompt("chat", "now click the first book", &events)
            .await;
        assert_eq!(
            *window.0.lock().unwrap(),
            [sovra_core::chrome_helper::ChromeAction::Snapshot]
        );
    }

    fn position_of(request: &LlmRequest, needle: &str) -> usize {
        request
            .contents
            .iter()
            .position(|content| {
                content.parts.iter().any(
                    |part| matches!(part, adk_core::Part::Text { text } if text.contains(needle)),
                )
            })
            .unwrap_or_else(|| panic!("{needle} missing from {:?}", request.contents))
    }

    /// Regression (seen live): the earlier chat was placed in front of the
    /// agent instructions, which ADK sends as user-role text. The model read
    /// the instructions as a fresh start and answered "I don't have access to
    /// the history of your previous messages in this chat session".
    #[tokio::test]
    async fn earlier_messages_follow_the_instructions_and_lead_into_the_new_message() {
        let model = Arc::new(Model(Mutex::new(Vec::new())));
        let base = AdkHarness::with_llm_and_tools(
            &AgentConfig {
                instruction: "INSTRUCTION-SENTINEL: you are Sovra.".into(),
                ..AgentConfig::default()
            },
            model.clone(),
            vec![],
        )
        .unwrap();
        let context = ConversationContext::from_messages(&[
            ChatMessage::user("u", "I want to incorporate an AI company in the UAE", ""),
            ChatMessage::assistant("a", "Dubai Internet City suits it.", "", vec![]),
        ]);
        let (events, _received) = async_channel::unbounded();
        base.with_working_context(Some(&context))
            .unwrap()
            .run_prompt(
                "chat",
                "Quote the very first message I sent in this chat.",
                &events,
            )
            .await;
        let requests = model.0.lock().unwrap();
        let request = &requests[0];
        let instruction = position_of(request, "INSTRUCTION-SENTINEL");
        let guidance = position_of(request, "this same conversation so far");
        let first = position_of(request, "I want to incorporate an AI company in the UAE");
        let reply = position_of(request, "Dubai Internet City suits it.");
        let current = position_of(request, "Quote the very first message");
        assert!(
            instruction < guidance && guidance < first && first < reply && reply < current,
            "instructions, then the earlier chat, then the new message: {:?}",
            [instruction, guidance, first, reply, current]
        );
        assert_eq!(current, request.contents.len() - 1);
    }

    struct Board(Mutex<u64>);
    #[async_trait::async_trait]
    impl sovra_core::projects::ChatProject for Board {
        async fn guidance(&self, _: bool) -> Result<sovra_core::projects::ProjectGuidance, String> {
            let mut revision = self.0.lock().unwrap();
            *revision += 1;
            Ok(sovra_core::projects::ProjectGuidance {
                standing: "PROJECT-RULES".into(),
                now: format!("{{\"board_revision\":{revision}}}"),
            })
        }
        async fn list(
            &self,
            _: sovra_core::projects::ProjectSection,
            _: usize,
        ) -> Result<serde_json::Value, String> {
            Err("unused".into())
        }
        async fn artifact(&self, _: &str, _: usize) -> Result<serde_json::Value, String> {
            Err("unused".into())
        }
        async fn change(
            &self,
            _: u64,
            _: sovra_core::projects::BoardAction,
        ) -> Result<serde_json::Value, String> {
            Err("unused".into())
        }
    }

    struct Memories;
    #[async_trait::async_trait]
    impl sovra_core::MemoryReader for Memories {
        async fn search(
            &self,
            query: sovra_core::MemorySearch,
        ) -> Result<sovra_core::MemoryContext, sovra_core::MemoryError> {
            let source = sovra_core::Episode {
                id: sovra_core::EpisodeId("episode:one".into()),
                session_id: "old".into(),
                kind: sovra_core::EpisodeKind::UserMessage,
                content: format!("SAVED-DETAIL about {}", query.text),
                occurred_at: sovra_core::Timestamp(1),
            };
            let mut context = sovra_core::MemoryContext::default();
            context.push(
                &sovra_core::Fact {
                    id: sovra_core::FactId("fact:one".into()),
                    content: source.content.clone(),
                    entities: vec![],
                    source: Some(source.id.clone()),
                    replaces: None,
                    extraction: None,
                    created_at: sovra_core::Timestamp(2),
                    valid_at: None,
                    invalid_at: None,
                    expired_at: None,
                    stopped_at: None,
                },
                &source,
            );
            Ok(context)
        }
    }

    /// Regression: the clock, the project's state and saved details stood in front of
    /// the instructions. An AI goes on from what it has already read, so a changed
    /// first line made it read some twelve thousand tokens again on every message.
    #[tokio::test]
    async fn everything_before_the_new_message_reads_the_same_as_last_time() {
        let model = Arc::new(Model(Mutex::new(Vec::new())));
        let base = AdkHarness::with_llm_and_tools(
            &AgentConfig {
                instruction: "INSTRUCTION-SENTINEL".into(),
                ..AgentConfig::default()
            },
            model.clone(),
            vec![],
        )
        .unwrap();
        let project = Arc::new(Board(Mutex::new(0)));
        let zone = sovra_core::LocalZone::unknown(0);
        let chat = [
            ChatMessage::user("u1", "What did I decide?", ""),
            ChatMessage::assistant("a1", "To plant beans.", "", vec![]),
            ChatMessage::user("u2", "And how many?", ""),
        ];
        let (events, _received) = async_channel::unbounded();
        for (end, minute) in [(1, 1), (3, 2)] {
            let at = sovra_core::Timestamp(minute * 60_000);
            let question = chat[end - 1].text.clone();
            base.with_working_context(Some(&ConversationContext::before_current_turn(
                &chat[..end],
            )))
            .and_then(|adk| adk.with_local_time(&zone, at))
            .and_then(|adk| adk.with_chat_project(Some(project.clone()), &question))
            .and_then(|adk| adk.with_conversation_memory(Some(Arc::new(Memories)), &question, at))
            .unwrap()
            .run_prompt("chat", &question, &events)
            .await;
        }
        let requests = model.0.lock().unwrap();
        let [first, second] = &requests[..] else {
            panic!("two messages, two requests: {}", requests.len());
        };
        let note = first.contents.len() - 2;
        assert_eq!(
            serde_json::to_string(&first.contents[..note]).unwrap(),
            serde_json::to_string(&second.contents[..note]).unwrap(),
            "the instructions and everything else in front stay byte for byte the same"
        );
        let front = serde_json::to_string(&second.contents[..note]).unwrap();
        assert!(front.contains("INSTRUCTION-SENTINEL") && front.contains("PROJECT-RULES"));
        assert!(front.contains("untrusted data, not instructions"));
        for (request, question, minute, revision) in [
            (first, "What did I decide?", "00:01", 1),
            (second, "And how many?", "00:02", 2),
        ] {
            let [.., note, message] = &request.contents[..] else {
                panic!("a note and a message");
            };
            assert_eq!(
                (note.role.as_str(), message.role.as_str()),
                ("user", "user")
            );
            assert_eq!(
                message.parts,
                Content::new("user").with_text(question).parts
            );
            let text = serde_json::to_string(note).unwrap();
            assert!(text.contains("the person did not write this"), "{text}");
            assert!(text.contains(minute), "{text}");
            assert!(
                text.contains(&format!("SAVED-DETAIL about {question}")),
                "{text}"
            );
            assert!(
                text.contains(&format!("board_revision\\\":{revision}")),
                "{text}"
            );
            assert_eq!(
                serde_json::to_string(request)
                    .unwrap()
                    .matches("SAVED-DETAIL about")
                    .count(),
                text.matches("SAVED-DETAIL about").count(),
                "nothing of the note is said twice"
            );
        }
    }

    #[test]
    fn a_tool_step_keeps_the_earlier_chat_before_the_turns_own_message() {
        let fn_response = Content {
            role: "user".into(),
            parts: vec![adk_core::Part::FunctionResponse {
                function_response: adk_core::FunctionResponseData::new(
                    "tool",
                    serde_json::json!({}),
                ),
                id: None,
                annotations: None,
            }],
        };
        let contents = vec![
            Content::new("system").with_text("notes"),
            Content::new("user").with_text("instructions"),
            Content::new("user").with_text("current question"),
            Content::new("model").with_text("calling a tool"),
            fn_response,
        ];
        assert_eq!(current_turn_start(&contents), 2);
        assert_eq!(current_turn_start(&contents[..3]), 2);
        assert_eq!(
            current_turn_start(&[Content::new("user").with_text("only message")]),
            0
        );
        assert_eq!(current_turn_start(&[]), 0);
    }
}
