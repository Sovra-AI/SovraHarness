//! What the driver hands to the task that carries one run: a stop, an answer,
//! a nudge to look at the clock.
//!
//! A stop is a latch and a nudge is a flag, so neither can ever be full or be
//! lost behind other messages. Only answers queue, and that queue is bounded.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use sovra_core::group::ContentHash;
use sovra_core::workflows::{ActedFrom, Answer, WaitId, Who};
use tokio::sync::{Notify, oneshot};

use super::DriverError;

/// Where the caller of a stop or an answer hears how it went.
pub(super) type Reply = oneshot::Sender<Result<(), DriverError>>;

/// Answers one run may have waiting at once. A person answers a question once;
/// more than this at a time is a mistake somewhere else.
const ANSWERS_WAITING: usize = 8;
/// Callers that may wait on one stop. A stop is recorded once whoever asked.
const STOP_CALLERS: usize = 16;

/// Who pressed **Stop**, and where they were.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StoppedBy {
    pub(super) who: Who,
    pub(super) from: ActedFrom,
}

pub(super) struct StopAsk {
    pub(super) by: StoppedBy,
    pub(super) replies: Vec<Reply>,
}

impl StopAsk {
    /// Tells everyone who asked how it went.
    pub(super) fn tell(self, how: &Result<(), DriverError>) {
        for reply in self.replies {
            let _ = reply.send(how.clone());
        }
    }
}

/// What is said about one open question.
pub(super) enum Said {
    /// A person's answer.
    Answer {
        by: Who,
        /// Where they answered.
        from: ActedFrom,
        answer: Answer,
        /// The hash of the question the person was shown.
        content: ContentHash,
    },
    /// Treat it as unanswered now, without waiting out its time. Only a
    /// trial run takes this.
    FinishNow,
}

pub(super) struct AnswerAsk {
    pub(super) wait: WaitId,
    pub(super) said: Said,
    pub(super) reply: Reply,
}

/// Everything waiting for one run.
#[derive(Default)]
pub(super) struct Pending {
    pub(super) stop: Option<StopAsk>,
    /// Look at the run again: a time it was waiting for may have come.
    pub(super) wake: bool,
    pub(super) answers: VecDeque<AnswerAsk>,
}

impl Pending {
    pub(super) fn stop(by: StoppedBy, reply: Option<Reply>) -> Self {
        Self {
            stop: Some(StopAsk {
                by,
                replies: reply.into_iter().collect(),
            }),
            ..Self::default()
        }
    }

    pub(super) fn wake() -> Self {
        Self {
            wake: true,
            ..Self::default()
        }
    }

    pub(super) fn answer(ask: AnswerAsk) -> Self {
        Self {
            answers: VecDeque::from([ask]),
            ..Self::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.stop.is_none() && !self.wake && self.answers.is_empty()
    }

    /// Adds `more`. The first stop keeps its name and its place; later
    /// callers wait on the same stop. Whatever does not fit is told so at once.
    pub(super) fn merge(&mut self, more: Self) {
        self.wake |= more.wake;
        if let Some(stop) = more.stop {
            match &mut self.stop {
                None => self.stop = Some(stop),
                Some(held) => {
                    for reply in stop.replies {
                        if held.replies.len() < STOP_CALLERS {
                            held.replies.push(reply);
                        } else {
                            // The stop itself is held; only this caller's
                            // wait for the news is turned away.
                            let _ = reply.send(Err(DriverError::Busy));
                        }
                    }
                }
            }
        }
        for ask in more.answers {
            if self.answers.len() < ANSWERS_WAITING {
                self.answers.push_back(ask);
            } else {
                let _ = ask.reply.send(Err(DriverError::Busy));
            }
        }
    }

    /// Tells every caller still waiting that nothing was done, and why.
    pub(super) fn refuse(self, why: &DriverError) {
        self.refuse_each(why, why);
    }

    /// [`Self::refuse`], with another reason for whoever asked for a stop.
    pub(super) fn refuse_each(self, stop_why: &DriverError, why: &DriverError) {
        if let Some(stop) = self.stop {
            stop.tell(&Err(stop_why.clone()));
        }
        for ask in self.answers {
            let _ = ask.reply.send(Err(why.clone()));
        }
    }
}

struct Inner {
    pending: Pending,
    /// The task has gone. What arrives now is handed back to the sender.
    closed: bool,
}

/// The one place a run's task is reached while it lives.
pub(super) struct Mailbox {
    inner: Mutex<Inner>,
    arrived: Notify,
}

impl Mailbox {
    pub(super) fn new(first: Pending) -> Self {
        Self {
            inner: Mutex::new(Inner {
                pending: first,
                closed: false,
            }),
            arrived: Notify::new(),
        }
    }

    /// Hands `more` to the task. `Err` gives it back when the task has gone,
    /// so the sender can start the run's task again with it.
    pub(super) fn put(&self, more: Pending) -> Result<(), Pending> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.closed {
            return Err(more);
        }
        inner.pending.merge(more);
        drop(inner);
        self.arrived.notify_one();
        Ok(())
    }

    pub(super) fn take(&self) -> Pending {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut inner.pending)
    }

    pub(super) fn has_any(&self) -> bool {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        !inner.pending.is_empty()
    }

    /// Resolves once something is waiting. A wake-up that comes first is kept
    /// by the `Notify`, so none is missed between the look and the wait.
    pub(super) async fn arrived(&self) {
        while !self.has_any() {
            self.arrived.notified().await;
        }
    }

    /// The task is going: nothing more is taken, and what was not looked at
    /// is handed back.
    pub(super) fn close(&self) -> Pending {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.closed = true;
        std::mem::take(&mut inner.pending)
    }
}
