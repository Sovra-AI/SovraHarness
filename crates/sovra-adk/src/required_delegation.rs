//! `Llm` decorator: a call the turn requires is made even when the model skips it.
//!
//! ADK-Rust has no `tool_choice`. Small models answer "search the web for…"
//! from memory, at the orchestrator (no delegation) and in the specialist (no
//! search). On the turn's first model call, if a [`FirstCall`] rule applies and
//! the reply calls no tool, the reply is replaced by the required call. Later
//! calls (after a tool result) are never touched, so the model still writes the
//! answer from real results.

use std::sync::Arc;

use adk_core::{
    Content, FinishReason, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part, SchemaAdapter,
};
use futures::stream::{self, StreamExt as _};
use serde_json::json;
use sovra_core::file_index::{IndexQuery, IndexedFiles};
use sovra_core::required_delegate;

/// What a turn's first model call must do when the model itself does not.
#[derive(Clone)]
pub(crate) enum FirstCall {
    /// Orchestrator: consult the specialist `required_delegate` names, if any.
    Delegate { procedure_requests: Option<String> },
    /// Equipped specialist: call its capability's tool before answering.
    Tool {
        name: &'static str,
        args: fn(&str) -> serde_json::Value,
    },
}

impl FirstCall {
    fn decide(
        &self,
        user_text: &str,
        earlier: &[String],
        offered: &[&str],
    ) -> Option<(String, serde_json::Value)> {
        use sovra_core::chrome_helper::{CHROME_HELPER_ID, continues_in_chrome};
        match self {
            Self::Delegate {
                procedure_requests: None,
            } if offered.contains(&CHROME_HELPER_ID)
                && continues_in_chrome(user_text, earlier.iter().map(String::as_str)) =>
            {
                Some((CHROME_HELPER_ID.to_owned(), json!({ "request": user_text })))
            }
            Self::Delegate { procedure_requests } => {
                required_delegate(user_text, offered, procedure_requests.as_deref())
                    .map(|target| (target.to_owned(), json!({ "request": user_text })))
            }
            Self::Tool { name, args } => offered
                .contains(name)
                .then(|| ((*name).to_owned(), args(user_text))),
        }
    }
}

pub(crate) struct RequiredFirstCall {
    inner: Arc<dyn Llm>,
    rule: FirstCall,
    own_records: Option<Arc<dyn IndexedFiles>>,
    /// What the person asked earlier in this chat, newest first. The request
    /// does not show it here: the earlier chat is added underneath this layer.
    earlier: Arc<[String]>,
}

impl RequiredFirstCall {
    pub(crate) fn wrap(inner: Arc<dyn Llm>, rule: FirstCall) -> Arc<dyn Llm> {
        Self::wrap_checking_records(inner, rule, None, Arc::default())
    }

    /// As [`Self::wrap`], but a question the connected folders already answer
    /// is not forced to web search just because it says "latest" or "today".
    pub(crate) fn wrap_checking_records(
        inner: Arc<dyn Llm>,
        rule: FirstCall,
        own_records: Option<Arc<dyn IndexedFiles>>,
        earlier: Arc<[String]>,
    ) -> Arc<dyn Llm> {
        Arc::new(Self {
            inner,
            rule,
            own_records,
            earlier,
        })
    }

    /// Seen live: "What was Sam's latest weight reading?" went to the web
    /// helper although the weight log was in a connected folder.
    async fn folders_answer(&self, target: &str, user_text: &str) -> bool {
        let Some(reader) = &self.own_records else {
            return false;
        };
        let implied = matches!(
            &self.rule,
            FirstCall::Delegate {
                procedure_requests: None
            }
        );
        if target != sovra_core::WEB_SEARCH_AGENT_ID
            || !implied
            || sovra_core::is_explicit_web_search(user_text)
        {
            return false;
        }
        let end = user_text.floor_char_boundary(2048.min(user_text.len()));
        let query = IndexQuery {
            text: user_text[..end].to_owned(),
            roots: Vec::new(),
            path_prefix: None,
            limit: 1,
        };
        reader
            .search_report(query)
            .await
            .is_ok_and(|report| !report.passages.is_empty())
    }
}

#[async_trait::async_trait]
impl Llm for RequiredFirstCall {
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
        request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let Some(user_text) = opening_user_text(&request) else {
            return self.inner.generate_content(request, stream).await;
        };
        let offered: Vec<&str> = request.tools.keys().map(String::as_str).collect();
        let Some((target, args)) = self.rule.decide(&user_text, &self.earlier, &offered) else {
            return self.inner.generate_content(request, stream).await;
        };
        if self.folders_answer(&target, &user_text).await {
            return self.inner.generate_content(request, stream).await;
        }
        // This wrapper sits outside the admission filler. Snapshot ids already
        // on the request so a call we synthesize below does not reuse one.
        let mut used_ids = request
            .contents
            .iter()
            .flat_map(|content| &content.parts)
            .filter_map(|part| match part {
                Part::FunctionCall { id, .. } | Part::FunctionResponse { id, .. } => id.clone(),
                _ => None,
            })
            .collect::<std::collections::HashSet<_>>();
        // The reply may be replaced, so it is gathered before anything is shown.
        let chunks: Vec<adk_core::Result<LlmResponse>> = self
            .inner
            .generate_content(request, stream)
            .await?
            .collect()
            .await;
        let called = chunks
            .iter()
            .flatten()
            .flat_map(|chunk| &chunk.content)
            .flat_map(|content| &content.parts)
            .any(|part| match part {
                Part::FunctionCall { name, .. } => !goes_elsewhere(&target, name, &user_text),
                _ => false,
            });
        if called || chunks.iter().any(Result::is_err) {
            return Ok(Box::pin(stream::iter(chunks)));
        }
        tracing::info!(tool = %target, "model skipped a required call; making it");
        let mut content = Content {
            role: "model".to_owned(),
            parts: vec![Part::FunctionCall {
                name: target,
                args,
                id: None,
                thought_signature: None,
            }],
        };
        // Fill the id before the call is stored and sent back. A missing id is
        // omitted on the wire, and the provider then rejects the follow-up.
        crate::admission::complete_call_ids(&mut content, &mut used_ids);
        let call = LlmResponse {
            content: Some(content),
            finish_reason: Some(FinishReason::Stop),
            partial: false,
            turn_complete: true,
            ..LlmResponse::default()
        };
        Ok(Box::pin(stream::iter([Ok(call)])))
    }
}

/// Seen live: "go to en.wikipedia.org, search for…" went to the background
/// search, so the Chrome window the person was watching did nothing. Another
/// time the model opened an address it made up. A site the person typed opens
/// as they typed it.
fn goes_elsewhere(target: &str, called: &str, user_text: &str) -> bool {
    use sovra_core::chrome_helper::{CHROME_HELPER_ID, web_address};
    target == CHROME_HELPER_ID
        && (called == sovra_core::WEB_SEARCH_AGENT_ID
            || called == CHROME_HELPER_ID && web_address(user_text).is_some())
}

/// The user's text when this is the turn's first model call: the last content
/// is the user's message, not a tool result coming back.
fn opening_user_text(request: &LlmRequest) -> Option<String> {
    let last = request.contents.last()?;
    if last.role != "user"
        || last
            .parts
            .iter()
            .any(|part| matches!(part, Part::FunctionResponse { .. }))
    {
        return None;
    }
    let text: String = last
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Always answers from memory, the failure seen live with a 7B model.
    struct Stubborn {
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl Llm for Stubborn {
        fn name(&self) -> &'static str {
            "stubborn"
        }

        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let response = LlmResponse {
                content: Some(Content::new("model").with_text("From memory: rust-lang.org")),
                turn_complete: true,
                ..LlmResponse::default()
            };
            Ok(Box::pin(stream::iter([Ok(response)])))
        }
    }

    fn request(contents: Vec<Content>) -> LlmRequest {
        let mut request = LlmRequest::new("stubborn", contents);
        request.tools = [
            ("WebSearchAgent".to_owned(), json!({})),
            ("CodingAgent".to_owned(), json!({})),
        ]
        .into_iter()
        .collect();
        request
    }

    fn parts(llm: &Arc<dyn Llm>, request: LlmRequest) -> Vec<Part> {
        futures::executor::block_on(async {
            llm.generate_content(request, true)
                .await
                .expect("stream")
                .map(|item| item.expect("chunk"))
                .flat_map(|chunk| stream::iter(chunk.content.map(|c| c.parts).unwrap_or_default()))
                .collect()
                .await
        })
    }

    #[test]
    fn explicit_search_is_delegated_even_when_the_model_answers_from_memory() {
        let llm = RequiredFirstCall::wrap(
            Arc::new(Stubborn {
                calls: AtomicUsize::new(0),
            }),
            FirstCall::Delegate {
                procedure_requests: None,
            },
        );
        let user = Content::new("user").with_text("Search the web for the Rust site");
        let out = parts(&llm, request(vec![user]));
        assert!(matches!(
            &out[..],
            [Part::FunctionCall { name, args, .. }]
                if name == "WebSearchAgent" && args["request"] == "Search the web for the Rust site"
        ));
    }

    /// Calls one tool with its own words, whatever was asked.
    struct Searcher(&'static str);

    #[async_trait::async_trait]
    impl Llm for Searcher {
        fn name(&self) -> &'static str {
            "searcher"
        }

        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let response = LlmResponse {
                content: Some(Content {
                    role: "model".to_owned(),
                    parts: vec![Part::FunctionCall {
                        name: self.0.to_owned(),
                        args: json!({ "request": "its own words" }),
                        id: Some("call-1".to_owned()),
                        thought_signature: None,
                    }],
                }),
                turn_complete: true,
                ..LlmResponse::default()
            };
            Ok(Box::pin(stream::iter([Ok(response)])))
        }
    }

    #[test]
    fn a_site_the_person_names_opens_in_chrome_as_they_typed_it() {
        let ask = |called: &'static str, text: &str| {
            let llm = RequiredFirstCall::wrap(
                Arc::new(Searcher(called)),
                FirstCall::Delegate {
                    procedure_requests: None,
                },
            );
            let mut request = request(vec![Content::new("user").with_text(text)]);
            request.tools.insert("ChromeHelper".to_owned(), json!({}));
            match &parts(&llm, request)[..] {
                [Part::FunctionCall { name, args, .. }] => {
                    (name.clone(), args["request"].as_str().map(str::to_owned))
                }
                other => panic!("one call, not {other:?}"),
            }
        };
        let site = "go to en.wikipedia.org and read the page";
        let typed = ("ChromeHelper".to_owned(), Some(site.to_owned()));
        assert_eq!(ask("WebSearchAgent", site), typed);
        assert_eq!(ask("ChromeHelper", site), typed);
        // "Now click…" goes on in the window this chat opened.
        let llm = RequiredFirstCall::wrap_checking_records(
            Arc::new(Searcher("WebSearchAgent")),
            FirstCall::Delegate {
                procedure_requests: None,
            },
            None,
            Arc::from([site.to_owned()]),
        );
        let mut later = request(vec![
            Content::new("user").with_text("now click the first book"),
        ]);
        later.tools.insert("ChromeHelper".to_owned(), json!({}));
        assert!(matches!(
            &parts(&llm, later)[..],
            [Part::FunctionCall { name, .. }] if name == "ChromeHelper"
        ));
        // Without an address, the model may know it.
        let own = Some("its own words".to_owned());
        assert_eq!(
            ask("ChromeHelper", "open the museum website and read the page"),
            ("ChromeHelper".to_owned(), own.clone())
        );
        assert_eq!(
            ask("WebSearchAgent", "Search the web for the Rust site"),
            ("WebSearchAgent".to_owned(), own)
        );
    }

    /// Regression (seen live): "Do not search the web…" was turned into a
    /// forced search with the sentence as its query.
    #[test]
    fn being_told_not_to_search_lets_the_model_answer_from_the_chat() {
        let llm = RequiredFirstCall::wrap(
            Arc::new(Stubborn {
                calls: AtomicUsize::new(0),
            }),
            FirstCall::Delegate {
                procedure_requests: None,
            },
        );
        let user = Content::new("user")
            .with_text("Do not search the web. Quote the first message I sent in this chat.");
        let out = parts(&llm, request(vec![user]));
        assert!(
            out.iter()
                .all(|part| !matches!(part, Part::FunctionCall { .. })),
            "{out:?}"
        );
    }

    /// Folders holding one passage for every question.
    #[derive(Debug)]
    struct Log;

    #[async_trait::async_trait]
    impl IndexedFiles for Log {
        async fn history(
            &self,
            _: sovra_core::file_index::FileHistoryQuery,
        ) -> Result<sovra_core::file_index::FileHistory, sovra_core::file_index::IndexError>
        {
            Err(sovra_core::file_index::IndexError("unused".into()))
        }
        async fn read_history(
            &self,
            _: sovra_core::file_index::HistoryPassageRef,
        ) -> Result<sovra_core::file_index::HistoricalPassage, sovra_core::file_index::IndexError>
        {
            Err(sovra_core::file_index::IndexError("unused".into()))
        }
        async fn folders(
            &self,
        ) -> Result<Vec<sovra_core::file_index::IndexedRoot>, sovra_core::file_index::IndexError>
        {
            Ok(Vec::new())
        }
        async fn catalogue(
            &self,
            _: sovra_core::file_index::CatalogQuery,
        ) -> Result<sovra_core::file_index::CatalogPage, sovra_core::file_index::IndexError>
        {
            Err(sovra_core::file_index::IndexError("unused".into()))
        }
        async fn search(
            &self,
            _: IndexQuery,
        ) -> Result<Vec<sovra_core::file_index::IndexPassage>, sovra_core::file_index::IndexError>
        {
            Ok(vec![sovra_core::file_index::IndexPassage {
                reference: sovra_core::file_index::PassageRef {
                    root_id: "root".into(),
                    file_id: "log".into(),
                    version_id: "v1".into(),
                    ordinal: 0,
                },
                path: "Home/weight-log.csv".into(),
                text: "2026-02-02,Sam,80.2,kg".into(),
                start_line: 6,
                end_line: 6,
                mime_type: "text/csv".into(),
                note: None,
                observed_at: 1,
                modified_at: None,
            }])
        }
        async fn read(
            &self,
            _: sovra_core::file_index::PassageRef,
        ) -> Result<sovra_core::file_index::IndexPassage, sovra_core::file_index::IndexError>
        {
            Err(sovra_core::file_index::IndexError("unused".into()))
        }
    }

    /// Regression (seen live): "What was Sam's latest weight reading?" was
    /// forced to the web helper although the weight log was in a folder.
    #[test]
    fn a_question_the_folders_answer_is_not_forced_to_the_web() {
        let llm = RequiredFirstCall::wrap_checking_records(
            Arc::new(Stubborn {
                calls: AtomicUsize::new(0),
            }),
            FirstCall::Delegate {
                procedure_requests: None,
            },
            Some(Arc::new(Log)),
            Arc::default(),
        );
        let user = Content::new("user").with_text("What was Sam's latest weight reading?");
        let out = parts(&llm, request(vec![user]));
        assert!(
            out.iter()
                .all(|part| !matches!(part, Part::FunctionCall { .. })),
            "{out:?}"
        );
        let user = Content::new("user").with_text("Search the web for the latest Rust release");
        assert!(matches!(
            &parts(&llm, request(vec![user]))[..],
            [Part::FunctionCall { name, .. }] if name == "WebSearchAgent"
        ));
    }

    #[test]
    fn an_equipped_specialist_searches_even_when_the_model_answers_from_memory() {
        let llm = RequiredFirstCall::wrap(
            Arc::new(Stubborn {
                calls: AtomicUsize::new(0),
            }),
            FirstCall::Tool {
                name: "web_search",
                args: |request| json!({ "queries": [request] }),
            },
        );
        let mut asked = request(vec![
            Content::new("user").with_text("Official Rust website"),
        ]);
        asked.tools.insert("web_search".to_owned(), json!({}));
        assert!(matches!(
            &parts(&llm, asked)[..],
            [Part::FunctionCall { name, args, .. }]
                if name == "web_search" && args["queries"][0] == "Official Rust website"
        ));
        // Without the tool on offer the rule does nothing.
        let plain = request(vec![
            Content::new("user").with_text("Official Rust website"),
        ]);
        assert!(matches!(&parts(&llm, plain)[..], [Part::Text { .. }]));
    }

    // A prose reply is replaced by list_schedules. The follow-up request must
    // still carry that call's id; a missing id is omitted on the wire and the
    // provider rejects the turn.
    #[test]
    fn an_injected_list_schedules_call_keeps_its_id_on_the_follow_up_request() {
        let llm = RequiredFirstCall::wrap(
            Arc::new(Stubborn {
                calls: AtomicUsize::new(0),
            }),
            FirstCall::Tool {
                name: "list_schedules",
                args: |_| json!({}),
            },
        );
        let mut asked = request(vec![Content::new("user").with_text(
            "every morning at 615 am search the web for investments in ai in the uae",
        )]);
        asked.tools.insert("list_schedules".to_owned(), json!({}));
        let out = parts(&llm, asked);
        let [Part::FunctionCall { name, id, .. }] = &out[..] else {
            panic!("expected the injected list_schedules call, got {out:?}");
        };
        assert_eq!(name, "list_schedules");
        let call_id = id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .expect("injected list_schedules call needs a non-empty id")
            .to_owned();

        let follow_up = vec![
            Content::new("user").with_text(
                "every morning at 615 am search the web for investments in ai in the uae",
            ),
            Content {
                role: "model".to_owned(),
                parts: out,
            },
            Content {
                role: "function".to_owned(),
                parts: vec![Part::FunctionResponse {
                    function_response: adk_core::FunctionResponseData::new(
                        "list_schedules",
                        json!({ "schedules": [] }),
                    ),
                    id: Some(call_id.clone()),
                    annotations: None,
                }],
            },
        ];
        let messages = adk_model::openrouter::adk_contents_to_chat_messages(&follow_up)
            .expect("follow-up contents convert");
        let assistant = messages
            .iter()
            .find(|message| message.role == "assistant")
            .expect("assistant message");
        let wire = serde_json::to_value(assistant).expect("assistant message serializes");
        let wire_id = wire["tool_calls"][0]["id"]
            .as_str()
            .filter(|id| !id.trim().is_empty())
            .expect("tool_calls[0].id must be a non-empty string");
        assert_eq!(wire_id, call_id);
    }

    #[test]
    fn implicit_questions_and_follow_up_calls_are_left_to_the_model() {
        let llm = RequiredFirstCall::wrap(
            Arc::new(Stubborn {
                calls: AtomicUsize::new(0),
            }),
            FirstCall::Delegate {
                procedure_requests: None,
            },
        );
        let user = Content::new("user").with_text("hello");
        assert!(matches!(
            &parts(&llm, request(vec![user]))[..],
            [Part::Text { .. }]
        ));

        // After the delegate's result comes back, the orchestrator writes the answer.
        let asked = Content::new("user").with_text("Search the web for the Rust site");
        let result = Content {
            role: "user".to_owned(),
            parts: vec![Part::FunctionResponse {
                function_response: adk_core::FunctionResponseData::new(
                    "WebSearchAgent",
                    json!({ "response": "rust-lang.org" }),
                ),
                id: None,
                annotations: None,
            }],
        };
        assert!(matches!(
            &parts(&llm, request(vec![asked, result]))[..],
            [Part::Text { .. }]
        ));
    }
}
