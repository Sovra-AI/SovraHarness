//! `Llm` decorator: a turn that is there to plan or to fill a workflow is asked
//! once more when its reply does neither.
//!
//! Small models that run on the person's own computer write the plan as text,
//! read a tool's answer out loud, or say that it is done. Told that nothing was
//! called, they call. Nothing is planned, approved or built by this: it is one
//! more question to the model, and the person sees only the reply that counts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use adk_core::{
    Content, FinishReason, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part, SchemaAdapter,
};
use futures::stream::{self, StreamExt as _};
use sovra_core::code::retry::Failure;
use sovra_core::workflow_builder::only_asks;

use crate::code_retry::classify;
use crate::workflows::{CREATE, EDIT, PLAN, Went, went};

/// The call a turn is there for, and what is said when it does not come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub tool: &'static str,
    /// No call was made. `None` when the turn can be right without one.
    pub not_called: Option<&'static str>,
    /// The last call was refused, and the model leaves it at that.
    pub refused: &'static str,
    /// Whether a question for the person will do as well.
    pub may_ask: bool,
    /// What the person reads when the second reply is nothing to read either.
    pub instead: &'static str,
}

/// Said when a turn can be right without a call, and the reply was neither a call nor
/// words: a step alone, or a call that nobody could read.
const NOT_READ: &str = "Sovra: that was no call, and the person cannot read it. For a change of the \
     workflow, send one call of workflow_edit. Otherwise answer in one or two short sentences.";

/// How much of the first reply the model is shown again.
const MAX_SHOWN_CHARS: usize = 1_000;

pub(crate) struct AskedAgain {
    inner: Arc<dyn Llm>,
    wanted: Wanted,
    /// Whether this turn was asked once more already.
    asked: AtomicBool,
}

impl AskedAgain {
    pub(crate) fn wrap(inner: Arc<dyn Llm>, wanted: Wanted) -> Arc<dyn Llm> {
        Arc::new(Self {
            inner,
            wanted,
            asked: AtomicBool::new(false),
        })
    }

    /// What to say when this request brings no call, and whether words for the person
    /// will do instead of one. `None` when the call the turn is there for was made.
    fn due(&self, request: &LlmRequest) -> Option<(&'static str, bool)> {
        let answers = || {
            request
                .contents
                .iter()
                .flat_map(|content| &content.parts)
                .filter_map(|part| match part {
                    Part::FunctionResponse {
                        function_response, ..
                    } => Some(function_response),
                    _ => None,
                })
        };
        if answers().next().is_none() {
            // A turn begins.
            self.asked.store(false, Ordering::Relaxed);
        }
        // A plan is shown, or a workflow was changed.
        let is_done = answers().any(|answer| {
            [PLAN, CREATE, EDIT].contains(&answer.name.as_str())
                && went(&answer.name, &answer.response) == Went::Well
        });
        if is_done {
            return None;
        }
        let last = answers()
            .filter(|answer| answer.name == self.wanted.tool)
            .last();
        match last.map(|answer| went(self.wanted.tool, &answer.response)) {
            None => Some(match self.wanted.not_called {
                Some(say) => (say, false),
                None => (NOT_READ, true),
            }),
            Some(Went::TurnedDown) => Some((self.wanted.refused, false)),
            Some(Went::Well | Went::Badly) => None,
        }
    }

    async fn reply(&self, request: LlmRequest, stream: bool) -> adk_core::Result<Vec<LlmResponse>> {
        self.inner
            .generate_content(request, stream)
            .await?
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect()
    }
}

#[async_trait::async_trait]
impl Llm for AskedAgain {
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
        let Some((say, words_will_do)) = self.due(&request) else {
            return self.inner.generate_content(request, stream).await;
        };
        let mut again = request.clone();
        // The reply may not be the one that counts, so it is gathered before
        // anything of it is shown.
        let first = self.reply(request, stream).await;
        let words = match &first {
            Ok(chunks) if calls(chunks) => return Ok(given(chunks.clone())),
            Ok(chunks) => text_of(chunks),
            // Ollama gives up on a whole reply when a call in it was not
            // closed. Another reply may be whole.
            Err(error) => match classify(error) {
                Failure::ProviderInternal { .. } | Failure::Retryable => String::new(),
                _ => return first.map(given),
            },
        };
        if (self.wanted.may_ask && only_asks(&words)) || (words_will_do && can_be_read(&words)) {
            return first.map(given);
        }
        if self.asked.swap(true, Ordering::Relaxed) {
            return first.map(|chunks| given(self.readable(chunks)));
        }
        tracing::info!(tool = %self.wanted.tool, "no call came; asking once more");
        let shown: String = words.trim().chars().take(MAX_SHOWN_CHARS).collect();
        let shown = if shown.is_empty() {
            "…".to_owned()
        } else {
            shown
        };
        again.contents.push(Content::new("model").with_text(shown));
        again.contents.push(Content::new("user").with_text(say));
        let second = self.reply(again, stream).await?;
        Ok(given(if calls(&second) {
            second
        } else {
            self.readable(second)
        }))
    }
}

impl AskedAgain {
    /// `chunks`, unless they hold nothing a person can read: no words at all, or
    /// what was meant for a tool.
    fn readable(&self, chunks: Vec<LlmResponse>) -> Vec<LlmResponse> {
        if can_be_read(&text_of(&chunks)) {
            return chunks;
        }
        vec![LlmResponse {
            content: Some(Content::new("model").with_text(self.wanted.instead)),
            finish_reason: Some(FinishReason::Stop),
            partial: false,
            turn_complete: true,
            ..LlmResponse::default()
        }]
    }
}

/// Whether `words` are for a person: not nothing, and not what was meant for a tool.
fn can_be_read(words: &str) -> bool {
    let words = words.trim();
    !words.is_empty() && !words.starts_with(['{', '[', '<']) && !words.starts_with("```")
}

fn given(chunks: Vec<LlmResponse>) -> LlmResponseStream {
    Box::pin(stream::iter(chunks.into_iter().map(Ok)))
}

fn parts(chunks: &[LlmResponse]) -> impl Iterator<Item = &Part> {
    chunks
        .iter()
        .filter_map(|chunk| chunk.content.as_ref())
        .flat_map(|content| &content.parts)
}

fn calls(chunks: &[LlmResponse]) -> bool {
    parts(chunks).any(|part| matches!(part, Part::FunctionCall { .. }))
}

fn text_of(chunks: &[LlmResponse]) -> String {
    crate::text_tool_calls::whole_text(chunks)
}

#[cfg(test)]
#[path = "asked_again_tests.rs"]
mod tests;
