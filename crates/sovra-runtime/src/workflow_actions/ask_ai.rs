//! `ai.answer` and `ai.yes_no`: a step asks the AI about a text.
//!
//! It is the AI the person chose for their chats, whichever that is when the step runs.
//! What it is told and what its answer means are the core's rules
//! ([`AiQuestion`]). It gets no tool and no helper, so a text that was written to steer
//! it can change its words and nothing else.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sovra_adk::AdkHarness;
use sovra_core::workflows::{
    ActionCall, ActionOutcome, ActionSpec, AiAnswers, AiQuestion, Value, answer_in_words,
    answer_yes_or_no,
};
use tokio::sync::RwLock;

use super::{BuiltinActionRunner, did_not_happen, text};
use crate::models::ModelExecution;

const NO_AI: &str = "No AI is ready to answer. Choose one in Models, then try again.";
const SAID_NOTHING: &str = "The AI you chose for your chats gave no answer.";
const NEITHER: &str = "The AI answered with neither yes nor no, so Sovra did not go on with a \
                       guess. A question that can only be answered with yes or no helps.";
const TOO_SLOW: &str = "The AI did not answer in the time this step was given.";

/// What an AI said, and whether it read only a part of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Said {
    pub(crate) answer: String,
    pub(crate) cut: bool,
}

/// The AI a workflow's questions go to.
#[async_trait]
pub(crate) trait QuestionsToAi: Send + Sync {
    /// Asks `question` about `text`. `Err` says in plain words why there is no answer.
    /// Dropping the future stops the AI.
    async fn ask(&self, question: &str, text: &str, answers: AiAnswers) -> Result<Said, String>;
}

/// Nobody to ask: a runner is made without one, and is then given one.
pub(super) struct NoAi;

#[async_trait]
impl QuestionsToAi for NoAi {
    async fn ask(&self, _: &str, _: &str, _: AiAnswers) -> Result<Said, String> {
        Err(NO_AI.to_owned())
    }
}

/// The AI that is chosen for chats at the moment it is asked.
pub(crate) struct ChosenForChats {
    /// `None` when Sovra runs without its list of models.
    pub(crate) chosen: Option<Arc<RwLock<ModelExecution>>>,
    /// What answers when no choice was made.
    pub(crate) otherwise: Option<AdkHarness>,
}

#[async_trait]
impl QuestionsToAi for ChosenForChats {
    async fn ask(&self, question: &str, text: &str, answers: AiAnswers) -> Result<Said, String> {
        let chosen = match &self.chosen {
            Some(chosen) => match chosen.read().await.clone() {
                ModelExecution::Selected { harness, .. } => Some(*harness),
                ModelExecution::Legacy => self.otherwise.clone(),
                ModelExecution::Unavailable(_) => None,
            },
            None => self.otherwise.clone(),
        };
        let ai = chosen.ok_or(NO_AI)?;
        // Work that can wait, such as noting down what to remember, waits for this.
        let _first = crate::model_priority::interactive();
        let asked = AiQuestion::new(
            question,
            text,
            answers,
            crate::now(),
            &crate::user_zone(),
            ai.reads_tokens(),
        );
        let answer = ai
            .answer_once(&asked.told, &asked.asked)
            .await
            .map_err(|why| why.to_string())?;
        Ok(Said {
            answer,
            cut: asked.cut,
        })
    }
}

impl BuiltinActionRunner {
    /// Asks the AI and gives back what the step says it gives. Nothing was changed
    /// anywhere, so without a usable answer it simply did not happen.
    pub(super) async fn ask_the_ai(
        &self,
        call: &ActionCall,
        spec: &ActionSpec,
        answers: AiAnswers,
        time_left: Duration,
    ) -> ActionOutcome {
        let asking = self
            .ai
            .ask(text(call, "question"), text(call, "text"), answers);
        let said = match tokio::time::timeout(time_left, asking).await {
            Ok(Ok(said)) => said,
            Ok(Err(why)) => return did_not_happen(why),
            Err(_) => return did_not_happen(TOO_SLOW),
        };
        let result = match answers {
            AiAnswers::InWords => answer_in_words(&said.answer, said.cut)
                .map(|answer| Value::record([("answer", Value::text(answer))]))
                .ok_or(SAID_NOTHING),
            AiAnswers::WithYesOrNo => answer_yes_or_no(&said.answer)
                .map(|yes| Value::record([("yes", Value::YesNo(yes))]))
                .ok_or(NEITHER),
        };
        match result {
            Ok(result) => ActionOutcome::happened(spec, result),
            Err(why) => did_not_happen(why),
        }
    }
}
