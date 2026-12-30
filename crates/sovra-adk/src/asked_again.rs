//! `Llm` decorator: a turn that is there to plan or to fill a workflow is asked
//! once more when its reply does neither.
//!
//! Small models that run on the person's own computer write the plan as text,
//! read a tool's answer out loud, or say that it is done. Told that nothing was
//! called, they call. Nothing is planned, approved or built by this: it is one
//! more question to the model, and the person sees only the reply that counts.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use adk_core::{
    Content, FinishReason, FunctionResponseData, Llm, LlmRequest, LlmResponse, LlmResponseStream,
    Part, SchemaAdapter,
};
use futures::stream::{self, StreamExt as _};
use serde_json::Value;
use sovra_core::code::retry::Failure;
use sovra_core::models::{Authentication, ModelConnection, ModelInfo};
use sovra_core::workflow_builder::{asks_something, asks_the_person, is_one_step, only_asks};

use crate::admission::ModelSize;
use crate::code_retry::classify;
use crate::workflows::{CREATE, EDIT, PLAN, Went, went};

/// The call a turn is there for, and what is said when it does not come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub tool: &'static str,
    /// No call was made. `None` when the turn can be right without one.
    pub not_called: Option<&'static str>,
    /// Said in place of [`NOT_READ`] when the person asked for a change and the reply was
    /// one step with nothing around it. `None` where no step can be put in its place so.
    pub a_step_alone: Option<&'static str>,
    /// The last call was refused, and the model leaves it at that.
    pub refused: &'static str,
    /// Whether a reply in words may claim that the call was made. An AI on the person's
    /// own computer writes what its earlier replies said, "The workflow now …", and
    /// calls nothing.
    pub may_claim: bool,
    /// Whether a question for the person will do as well.
    pub may_ask: bool,
    /// What the person reads when the second reply is nothing to read either.
    pub instead: &'static str,
}

/// Said when a turn can be right without a call, and the reply was neither a call nor
/// words: a step alone, or a call that nobody could read.
const NOT_READ: &str = "Sovra: that was no call, and the person cannot read it. For a change of the \
     workflow, send one call of workflow_edit. Otherwise answer in one or two short sentences.";

/// Under this name a tool's answer says that what was built may fall short of its plan.
pub(crate) const LOOK_AGAIN: &str = "look_again";

/// Said when what was built may fall short of its plan and the reply was words. Seen live
/// with qwen3-coder:30b: it made the step that counts, and then told the person that the
/// workflow will let them know how many there are.
const FALLS_SHORT: &str = "Sovra: your reply added no step, and the workflow may not do everything \
     under quoted.plan yet. What you write to the person is no step: a workflow tells them \
     something only with a step such as chat.say or notify.show. Send one call of workflow_edit \
     with only the missing steps in \"steps\", and nothing else. When every line is done by a \
     step that is there, say so in one short sentence.";

/// How much of the first reply the model is shown again.
const MAX_SHOWN_CHARS: usize = 1_000;

/// What is done about a reply in words that may claim a change it did not make.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Claims {
    /// It is believed. An AI of a provider was not seen to claim one, and asking it again
    /// costs money.
    #[default]
    Believed,
    /// The AI is asked once more without its earlier replies, and a call is taken.
    Checked,
    /// Its words are taken as well: what a small AI says without its earlier replies in
    /// front of it is nearer to the truth. A larger one may need them for its answer.
    Replaced,
}

impl Claims {
    pub(crate) fn of(connection: &ModelConnection, model: &ModelInfo) -> Self {
        match ModelSize::of(connection, model) {
            ModelSize::Small => Self::Replaced,
            // A server that asks for no key is on this computer or beside it.
            ModelSize::Large if connection.authentication == Authentication::None => Self::Checked,
            ModelSize::Large => Self::Believed,
        }
    }
}

pub(crate) struct AskedAgain {
    inner: Arc<dyn Llm>,
    wanted: Wanted,
    claims: Claims,
    /// Whether this turn was asked once more already.
    asked: AtomicBool,
}

impl AskedAgain {
    pub(crate) fn wrap(inner: Arc<dyn Llm>, wanted: Wanted, claims: Claims) -> Arc<dyn Llm> {
        Arc::new(Self {
            inner,
            wanted,
            claims,
            asked: AtomicBool::new(false),
        })
    }

    /// What to say when this request brings no call, and whether words for the person
    /// will do instead of one. `None` when the call the turn is there for was made.
    fn due(&self, request: &LlmRequest) -> Option<(&'static str, bool)> {
        let answers = || answers_in(request);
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

    /// Asks once more for the steps that may be missing, when the reply to a call that
    /// fell short of the plan is words. Those words stay the reply unless a call comes:
    /// nobody can tell from outside whether a step does what a line says. It ends by
    /// itself, because the plan is compared at most twice in a turn.
    async fn ask_for_the_rest(
        &self,
        request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let mut again = request.clone();
        let first = self.reply(request, stream).await?;
        if calls(&first) {
            return Ok(given(first));
        }
        tracing::info!("the workflow may fall short of its plan; asking once more");
        ask(&mut again, &text_of(&first), FALLS_SHORT);
        match self.reply(again, stream).await {
            Ok(second) if calls(&second) => Ok(given(second)),
            Ok(_) | Err(_) => Ok(given(first)),
        }
    }

    async fn reply(&self, request: LlmRequest, stream: bool) -> adk_core::Result<Vec<LlmResponse>> {
        gathered(&*self.inner, request, stream).await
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
        if falls_short(&request) {
            return self.ask_for_the_rest(request, stream).await;
        }
        let Some((say, words_will_do)) = self.due(&request) else {
            return self.inner.generate_content(request, stream).await;
        };
        let mut again = request.clone();
        let wants_a_change = self.wanted.may_claim && may_ask_for_a_change(&request);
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
        if self.wanted.may_ask && only_asks(&words) {
            return first.map(given);
        }
        if words_will_do && can_be_read(&words) {
            if wants_a_change && self.claims != Claims::Believed {
                crate::admission::without_conversation(&mut again)?;
                match self.reply(again, stream).await {
                    Ok(second)
                        if calls(&second)
                            || (self.claims == Claims::Replaced
                                && can_be_read(&text_of(&second))) =>
                    {
                        return Ok(given(second));
                    }
                    Ok(_) | Err(_) => {}
                }
            }
            return first.map(given);
        }
        if self.asked.swap(true, Ordering::Relaxed) {
            return first.map(|chunks| given(self.readable(chunks)));
        }
        tracing::info!(tool = %self.wanted.tool, "no call came; asking once more");
        let say = self
            .wanted
            .a_step_alone
            .filter(|_| words_will_do && wants_a_change && is_one_step(&words))
            .unwrap_or(say);
        ask(&mut again, &words, say);
        let second = self.reply(again, stream).await?;
        let tried = words_will_do && !words.trim().is_empty();
        Ok(given(if calls(&second) {
            second
        } else if tried && wants_a_change && !only_asks(&text_of(&second)) {
            // It wrote a part of a call and then, in words, that the change is made. "Is
            // this correct?" after that makes no question of it.
            vec![in_words(self.wanted.instead)]
        } else {
            self.readable(second)
        }))
    }
}

/// Puts what Sovra has to `say` after the `words` the model replied with.
fn ask(request: &mut LlmRequest, words: &str, say: &str) {
    let mut shown: String = words.trim().chars().take(MAX_SHOWN_CHARS).collect();
    if shown.is_empty() {
        "…".clone_into(&mut shown);
    }
    request
        .contents
        .push(Content::new("model").with_text(shown));
    request.contents.push(Content::new("user").with_text(say));
}

/// Whether the last thing in `request` is a change that may fall short of the plan.
fn falls_short(request: &LlmRequest) -> bool {
    let last = request.contents.last().and_then(|last| last.parts.last());
    matches!(last, Some(Part::FunctionResponse { function_response: answer, .. })
        if answer.name == EDIT && answer.response.get(LOOK_AGAIN) == Some(&Value::Bool(true)))
}

/// Under this name a tool's answer holds the words that end the reply, when nothing is
/// left for the model to say or do.
pub(crate) const CLOSING: &str = "closing";

/// Under this name a tool's answer holds what Sovra says of a workflow that was changed.
/// The model may go on: call once more, or ask what only the person can decide.
pub(crate) const SOVRA_SAYS: &str = "sovra_says";

/// Tells the person what was made in Sovra's own words, where a tool's answer holds them.
///
/// A plan is on its card and a workflow stands beside the chat, so most often one more
/// question to the model would only have it say so ([`CLOSING`]). After a change it may
/// have more to do. What it writes then is not shown, but for a question it asks the
/// person: small AIs say that a workflow does what was asked, whatever is in it. Nor is
/// what it writes beside a call, before anything is made ([`UntilThen`]).
pub(crate) struct SaidBySovra {
    inner: Arc<dyn Llm>,
    until_then: UntilThen,
}

/// What becomes of the words a model writes beside its calls before a workflow is made. One
/// reply says one thing: seen live with qwen3-coder:30b, a reply of three rounds said the
/// same three times.
#[derive(Debug)]
pub(crate) enum UntilThen {
    /// Nobody reads them. The turn is there for a workflow and nothing else.
    Dropped,
    /// An ordinary turn that may come to a workflow. They are kept back, and said at the end
    /// when none was made.
    Held(Mutex<Vec<String>>),
    /// Any other ordinary turn: they are shown as they come.
    Shown,
}

impl UntilThen {
    pub(crate) fn held() -> Self {
        Self::Held(Mutex::default())
    }
}

impl SaidBySovra {
    pub(crate) fn wrap(inner: Arc<dyn Llm>, until_then: UntilThen) -> Arc<dyn Llm> {
        Arc::new(Self { inner, until_then })
    }

    /// The words kept back in this turn. They are gone from here then.
    fn kept_back(&self) -> Vec<String> {
        match &self.until_then {
            UntilThen::Held(held) => {
                std::mem::take(&mut *held.lock().unwrap_or_else(PoisonError::into_inner))
            }
            UntilThen::Dropped | UntilThen::Shown => Vec::new(),
        }
    }

    fn keep_back(&self, reply: &[LlmResponse]) {
        let words = text_of(reply);
        if let UntilThen::Held(held) = &self.until_then
            && !words.trim().is_empty()
        {
            let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
            held.push(words.trim().to_owned());
        }
    }
}

/// The words that end the reply, when the last thing in `request` is an answer that holds
/// them.
fn closing(request: &LlmRequest) -> Option<&str> {
    match request.contents.last()?.parts.last()? {
        Part::FunctionResponse {
            function_response: answer,
            ..
        } if [PLAN, EDIT].contains(&answer.name.as_str()) => answer.response.get(CLOSING)?.as_str(),
        _ => None,
    }
}

/// Said after what was made, when a call after it was refused.
const NOT_THE_REST: &str = "I could not make the rest of the change.";

/// What Sovra says of the workflow as this turn has left it, and whether something is
/// asked of the person in it already.
fn says_now(request: &LlmRequest) -> Option<(String, bool)> {
    let mut now = None;
    for answer in answers_in(request).filter(|answer| answer.name == EDIT) {
        if let Some(says) = answer.response.get(SOVRA_SAYS).and_then(Value::as_str) {
            let blanks = answer.response.pointer("/quoted/still_blank");
            let asks = blanks
                .and_then(Value::as_array)
                .is_some_and(|blanks| !blanks.is_empty());
            now = Some((says, asks, true));
        } else if let Some((_, _, all)) = &mut now {
            *all = went(EDIT, &answer.response) == Went::Well;
        }
    }
    let (says, asks, all) = now?;
    let rest = if all {
        String::new()
    } else {
        format!(" {NOT_THE_REST}")
    };
    Some((format!("{says}{rest}"), asks))
}

/// `chunks` without the words beside a call.
fn only_calls(mut chunks: Vec<LlmResponse>) -> Vec<LlmResponse> {
    for content in chunks.iter_mut().filter_map(|chunk| chunk.content.as_mut()) {
        content
            .parts
            .retain(|part| !matches!(part, Part::Text { .. }));
    }
    chunks.retain(|chunk| {
        let is_empty = |content: &Content| content.parts.is_empty();
        !(chunk.partial && chunk.content.as_ref().is_some_and(is_empty))
    });
    chunks
}

#[async_trait::async_trait]
impl Llm for SaidBySovra {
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
        if answers_in(&request).next().is_none() {
            // A turn begins.
            self.kept_back();
        }
        if let Some(words) = closing(&request) {
            self.kept_back();
            return Ok(given(vec![in_words(words)]));
        }
        let says = says_now(&request);
        if says.is_none() && matches!(self.until_then, UntilThen::Shown) {
            return self.inner.generate_content(request, stream).await;
        }
        let reply = gathered(&*self.inner, request, stream).await?;
        if calls(&reply) {
            self.keep_back(&reply);
            return Ok(given(only_calls(reply)));
        }
        let mut before = self.kept_back();
        let Some((mut says, asks_already)) = says else {
            if before.is_empty() {
                return Ok(given(reply));
            }
            before.push(text_of(&reply).trim().to_owned());
            return Ok(given(vec![in_words(before.join("\n\n").trim())]));
        };
        if let Some(question) = asks_the_person(&text_of(&reply)).filter(|_| !asks_already) {
            says.push(' ');
            says.push_str(&question);
        }
        Ok(given(vec![in_words(&says)]))
    }
}

/// Everything `llm` replies, before any of it is shown.
async fn gathered(
    llm: &dyn Llm,
    request: LlmRequest,
    stream: bool,
) -> adk_core::Result<Vec<LlmResponse>> {
    llm.generate_content(request, stream)
        .await?
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect()
}

/// A whole reply that is `words`.
fn in_words(words: &str) -> LlmResponse {
    LlmResponse {
        content: Some(Content::new("model").with_text(words)),
        finish_reason: Some(FinishReason::Stop),
        partial: false,
        turn_complete: true,
        ..LlmResponse::default()
    }
}

impl AskedAgain {
    /// `chunks`, unless they hold nothing a person can read: no words at all, or
    /// what was meant for a tool.
    fn readable(&self, chunks: Vec<LlmResponse>) -> Vec<LlmResponse> {
        if can_be_read(&text_of(&chunks)) {
            return chunks;
        }
        vec![in_words(self.wanted.instead)]
    }
}

/// What the tools answered in this turn.
fn answers_in(request: &LlmRequest) -> impl Iterator<Item = &FunctionResponseData> {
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
}

/// Whether a turn begins with `request` and the person's message holds no question. An
/// answer to a question has nothing to call, and may need the whole conversation.
fn may_ask_for_a_change(request: &LlmRequest) -> bool {
    let message = request
        .contents
        .last()
        .filter(|content| content.role == "user");
    message.is_some_and(|message| {
        message.parts.iter().all(|part| match part {
            Part::Text { text } => !asks_something(text),
            Part::FunctionResponse { .. } => false,
            _ => true,
        })
    })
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
