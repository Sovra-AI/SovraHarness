//! One direct request to an AI, with no tools, no helpers and no chat behind it.

use adk_core::{Content, ErrorCategory, Llm, LlmRequest, Part};
use futures::StreamExt as _;

use crate::AdkHarness;

/// The most of an answer that is taken in. An AI that goes on past this has lost its way.
const MAX_ANSWER_BYTES: usize = 256 * 1024;

/// Why there is no answer, in words for the person. They name no model, address or
/// account: the real error can, so it stays in this computer's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoAnswer {
    #[error("The text is too long for the AI you chose for your chats.")]
    TooLong,
    #[error("The AI you chose for your chats would not take this question.")]
    NotAllowed,
    #[error("The AI you chose for your chats could not be reached, or it stopped halfway.")]
    NotReached,
    #[error("The AI you chose for your chats did not come to an end.")]
    NoEnd,
}

impl From<&adk_core::AdkError> for NoAnswer {
    fn from(error: &adk_core::AdkError) -> Self {
        tracing::warn!(%error, "the AI gave no answer to one question");
        if error.code == crate::admission::ERROR_CODE {
            Self::TooLong
        } else if matches!(
            error.category,
            ErrorCategory::Forbidden | ErrorCategory::Unauthorized
        ) {
            Self::NotAllowed
        } else {
            Self::NotReached
        }
    }
}

/// Asks `llm` one thing: `told` is what Sovra says to it and `asked` what it answers.
/// Only the words of its answer are given back, and none of what it thought.
pub(crate) async fn ask(llm: &dyn Llm, told: &str, asked: &str) -> Result<String, NoAnswer> {
    let request = LlmRequest::new(
        llm.name(),
        vec![
            Content::new("system").with_text(told),
            Content::new("user").with_text(asked),
        ],
    );
    let mut responses = llm
        .generate_content(request, false)
        .await
        .map_err(|error| NoAnswer::from(&error))?;
    let mut answer = String::new();
    let mut streamed = false;
    while let Some(response) = responses.next().await {
        let response = response.map_err(|error| NoAnswer::from(&error))?;
        // A closing whole-reply item repeats what the pieces already said.
        if !response.partial && streamed {
            continue;
        }
        streamed |= response.partial;
        for part in response.content.iter().flat_map(|content| &content.parts) {
            if let Part::Text { text } = part {
                answer.push_str(text);
            }
        }
        if answer.len() > MAX_ANSWER_BYTES {
            return Err(NoAnswer::NoEnd);
        }
    }
    Ok(answer)
}

impl AdkHarness {
    /// How many tokens this AI can take in, when that is known.
    pub fn reads_tokens(&self) -> Option<u64> {
        self.room.within(self.context_window)
    }

    /// Asks this AI one thing. It gets `told` and `asked` and nothing else: no tool, no
    /// helper, no memory, no chat. So whatever the text it reads says, all that can come
    /// back is words. Dropping the future stops the AI.
    pub async fn answer_once(&self, told: &str, asked: &str) -> Result<String, NoAnswer> {
        ask(self.tool_model().as_ref(), told, asked).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use adk_core::{ErrorComponent, LlmResponse, LlmResponseStream};
    use sovra_core::AgentConfig;

    use super::*;

    /// Gives back what it was made with, and keeps what it was asked.
    struct Scripted {
        gives: Mutex<Vec<adk_core::Result<LlmResponse>>>,
        seen: Mutex<Vec<LlmRequest>>,
    }

    impl Scripted {
        fn giving(gives: Vec<adk_core::Result<LlmResponse>>) -> Arc<Self> {
            Arc::new(Self {
                gives: Mutex::new(gives),
                seen: Mutex::default(),
            })
        }
    }

    #[async_trait::async_trait]
    impl Llm for Scripted {
        fn name(&self) -> &'static str {
            "scripted"
        }

        async fn generate_content(
            &self,
            request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            self.seen.lock().unwrap().push(request);
            let gives = std::mem::take(&mut *self.gives.lock().unwrap());
            Ok(Box::pin(futures::stream::iter(gives)))
        }
    }

    fn piece(text: &str, partial: bool) -> LlmResponse {
        LlmResponse {
            content: Some(Content::new("model").with_text(text)),
            partial,
            ..LlmResponse::default()
        }
    }

    fn failed(category: ErrorCategory) -> adk_core::Result<LlmResponse> {
        Err(adk_core::AdkError::new(
            ErrorComponent::Model,
            category,
            "model.test",
            "no such key sk-123 at http://10.0.0.1",
        ))
    }

    fn answer_of(gives: Vec<adk_core::Result<LlmResponse>>) -> Result<String, NoAnswer> {
        futures::executor::block_on(ask(Scripted::giving(gives).as_ref(), "Told.", "Asked?"))
    }

    #[test]
    fn it_gets_what_it_is_told_and_asked_and_nothing_to_act_with() {
        let llm = Scripted::giving(vec![Ok(piece("The rent.", false))]);
        let harness = AdkHarness::with_llm_and_tools(
            &AgentConfig::default(),
            Arc::clone(&llm) as Arc<dyn Llm>,
            vec![],
        )
        .unwrap()
        .with_schedules(Some(&crate::ScheduleTools::from_fn(|_command| async {
            Ok(serde_json::json!({ "ok": true }))
        })))
        .unwrap();
        assert!(!harness.offered_tools().is_empty());
        let answer = futures::executor::block_on(harness.answer_once("Told.", "Asked?"));
        assert_eq!(answer.as_deref(), Ok("The rent."));
        let seen = llm.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].tools.is_empty(), "{:?}", seen[0].tools);
        let roles: Vec<&str> = seen[0]
            .contents
            .iter()
            .map(|content| content.role.as_str())
            .collect();
        assert_eq!(roles, ["system", "user"]);
    }

    #[test]
    fn an_answer_in_pieces_is_put_together_once() {
        assert_eq!(
            answer_of(vec![
                Ok(piece("The ", true)),
                Ok(piece("rent.", true)),
                Ok(piece("The rent.", false)),
            ])
            .as_deref(),
            Ok("The rent.")
        );
    }

    #[test]
    fn why_there_is_no_answer_gives_nothing_away() {
        for (category, why) in [
            (ErrorCategory::Forbidden, NoAnswer::NotAllowed),
            (ErrorCategory::Unauthorized, NoAnswer::NotAllowed),
            (ErrorCategory::Unavailable, NoAnswer::NotReached),
        ] {
            let answer = answer_of(vec![Ok(piece("The ", true)), failed(category)]);
            assert_eq!(answer, Err(why));
            let said = why.to_string();
            assert!(
                !said.contains("sk-123") && !said.contains("10.0.0.1"),
                "{said}"
            );
        }
        let endless = "x".repeat(MAX_ANSWER_BYTES);
        assert_eq!(
            answer_of(vec![Ok(piece(&endless, true)), Ok(piece("x", true))]),
            Err(NoAnswer::NoEnd)
        );
    }
}
