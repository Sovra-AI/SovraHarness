//! The lines in chats that ask what a run asks, and that say what became of it.
//!
//! A question is one line, and its end is another directly under it. Both have
//! names made from the question ([`question_line_id`], [`answer_line_id`]), so
//! one that is written again, as after a restart, is still there once. The
//! question itself is in the run's history, and is asked and answered whether or
//! not it could be written in a chat.
//!
//! A question of a try is written nowhere: nothing in a try is real.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use sovra_core::workflow_chat::{
    answer_line_id, lines_stay_apart, question_line_id, workflow_chat_line,
};
use sovra_core::workflow_runs::MAX_QUESTIONS_SHOWN;
use sovra_core::workflows::{OpenWait, RunId, WaitId, WorkflowId};
use tokio::task::JoinSet;

use super::{AskingRun, Parts, Reads};
use crate::chat_history::NotSaid;
use crate::workflow_talk::Saying;
use crate::workflows::{DriverSettings, WorkflowDriver};

/// How often a line is tried before the chat goes without it.
const TRIES: u32 = 5;
/// How long lines that are being written have when Sovra closes.
const LAST_LINES: Duration = Duration::from_secs(2);

/// One question of one run.
type Asks = (RunId, WaitId);

/// Where a question stands in a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stands {
    NotYet,
    In(String),
    /// Chats take nothing in, so nothing is written about it.
    Nowhere,
}

struct Question {
    workflow: WorkflowId,
    /// The chat its run was started from.
    started_from: Option<String>,
    words: String,
    stands: Stands,
    /// Nobody is asked it any more.
    over: bool,
    /// A task is writing about it.
    busy: bool,
    tries: u32,
}

/// What came of writing about one question.
struct Wrote {
    question: Asks,
    went: Went,
}

enum Went {
    /// The question stands in this chat.
    Asked(String),
    /// Its end stands under it, or there is no place left to write it.
    Over,
    /// Chats take nothing in.
    Nowhere,
    /// It may go better in a moment.
    NotNow,
}

#[derive(Default)]
pub(super) struct InChats {
    questions: BTreeMap<Asks, Question>,
    writing: JoinSet<Wrote>,
}

impl InChats {
    /// The chat this question stands in.
    pub(super) fn chat_of(&self, run: &RunId, wait: &WaitId) -> Option<String> {
        match &self.questions.get(&(run.clone(), wait.clone()))?.stands {
            Stands::In(chat) => Some(chat.clone()),
            Stands::NotYet | Stands::Nowhere => None,
        }
    }

    /// Takes up which questions are open now: a new one is to be written, and
    /// the end of one that is open no more.
    pub(super) fn follow(&mut self, open: &[OpenWait], asking: &BTreeMap<RunId, AskingRun>) {
        let still: BTreeSet<Asks> = open.iter().map(named).collect();
        for (question, known) in &mut self.questions {
            known.over |= !still.contains(question);
        }
        for open in open.iter().take(MAX_QUESTIONS_SHOWN) {
            // A run that could not be read yet may be a try.
            let Some(run) = asking.get(&open.run).filter(|run| !run.trial) else {
                continue;
            };
            self.questions
                .entry(named(open))
                .or_insert_with(|| Question {
                    workflow: open.workflow.clone(),
                    started_from: run.chat.clone(),
                    words: open.wait.asked.words(),
                    stands: Stands::NotYet,
                    over: false,
                    busy: false,
                    tries: 0,
                });
        }
    }

    /// Begins to write what is to be written, each on a task of its own.
    pub(super) fn write(
        &mut self,
        parts: &Parts,
        driver: &WorkflowDriver,
        settings: &DriverSettings,
    ) {
        // One that was over before it stood in a chat is not asked there now.
        self.questions
            .retain(|_, known| known.busy || !known.over || matches!(known.stands, Stands::In(_)));
        for (question, known) in &mut self.questions {
            let chat = match &known.stands {
                Stands::NotYet => None,
                Stands::In(chat) if known.over => Some(chat.clone()),
                Stands::In(_) | Stands::Nowhere => continue,
            };
            if std::mem::replace(&mut known.busy, true) {
                continue;
            }
            let (parts, question) = (parts.clone(), question.clone());
            let (workflow, words) = (known.workflow.clone(), known.words.clone());
            let started_from = known.started_from.clone();
            let (driver, retry) = (driver.clone(), settings.retry_nap);
            self.writing.spawn(async move {
                let went = match chat {
                    None => ask(&parts, &question, workflow, started_from, &words).await,
                    Some(chat) => end(&parts, &driver, &question, workflow, chat).await,
                };
                if matches!(went, Went::NotNow) {
                    tokio::time::sleep(retry).await;
                }
                Wrote { question, went }
            });
        }
    }

    /// Waits for something to be written, and says whether a question now
    /// stands in a chat.
    pub(super) async fn written(&mut self) -> bool {
        let Some(wrote) = self.writing.join_next().await else {
            return std::future::pending().await;
        };
        let Ok(Wrote { question, went }) = wrote else {
            return false;
        };
        let Some(known) = self.questions.get_mut(&question) else {
            return false;
        };
        known.busy = false;
        match went {
            Went::Asked(chat) => {
                known.stands = Stands::In(chat);
                known.tries = 0;
                return true;
            }
            Went::NotNow if known.tries < TRIES => known.tries += 1,
            Went::NotNow | Went::Nowhere if !known.over => known.stands = Stands::Nowhere,
            Went::NotNow | Went::Nowhere | Went::Over => {
                self.questions.remove(&question);
            }
        }
        false
    }

    /// Sovra closes: what is being written is given a moment.
    pub(super) async fn finish(&mut self) {
        let _ = tokio::time::timeout(LAST_LINES, async {
            while self.writing.join_next().await.is_some() {}
        })
        .await;
        self.writing.shutdown().await;
    }
}

fn named(open: &OpenWait) -> Asks {
    (open.run.clone(), open.wait.wait.clone())
}

/// Writes the question into the chat its run talks in.
async fn ask(
    parts: &Parts,
    (run, wait): &Asks,
    workflow: WorkflowId,
    started_from: Option<String>,
    words: &str,
) -> Went {
    let id = question_line_id(run, wait);
    say(parts, id, words, workflow, started_from, None).await
}

/// Writes what became of the question under it, in the chat it stands in.
async fn end(
    parts: &Parts,
    driver: &WorkflowDriver,
    (run, wait): &Asks,
    workflow: WorkflowId,
    chat: String,
) -> Went {
    let Ok(snapshot) = Reads::new(driver).run(run).await else {
        return Went::NotNow;
    };
    let Some(words) = snapshot.state.end_of_question(wait) else {
        return Went::NotNow;
    };
    let under = Some(question_line_id(run, wait));
    let id = answer_line_id(run, wait);
    match say(parts, id, &words, workflow, Some(chat), under).await {
        Went::Asked(_) => Went::Over,
        went @ (Went::Over | Went::Nowhere | Went::NotNow) => went,
    }
}

async fn say(
    parts: &Parts,
    id: String,
    words: &str,
    workflow: WorkflowId,
    started_from: Option<String>,
    under: Option<String>,
) -> Went {
    let at = parts.clock.now();
    let standing = parts.desk.standing(&workflow).await;
    let title = standing.map(|standing| standing.title).unwrap_or_default();
    let line = workflow_chat_line(&workflow, id, lines_stay_apart(words), at);
    let saying = Saying {
        workflow,
        title,
        started_from,
        line,
        under,
        at,
    };
    let Some(heard) = parts.talk.say(saying).await else {
        return Went::Nowhere;
    };
    match heard.await {
        Ok(Ok(written)) => Went::Asked(written.chat),
        // The chat was deleted, or the line in it.
        Ok(Err(NotSaid::NothingToFollow)) => Went::Over,
        Ok(Err(NotSaid::NowhereToKeep)) | Err(_) => Went::Nowhere,
        Ok(Err(NotSaid::CouldNotOpen | NotSaid::NotConfirmed)) => Went::NotNow,
    }
}
