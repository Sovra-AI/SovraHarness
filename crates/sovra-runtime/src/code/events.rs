//! Runtime-owned transcript projection for persistence. The UI receives the same
//! ordered events and folds its own state; no mutable state crosses that boundary.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use async_channel::{SendError, Sender};
use sovra_core::{
    Event, Timestamp,
    code::{CallState, CodeEvent, CodeState, CodeTranscript},
};

#[derive(Clone)]
pub(super) struct Events {
    outgoing: Sender<Event>,
    state: Arc<Mutex<CodeState>>,
    /// Sessions whose agent started, asked or stopped since this was last read.
    worked: Arc<Mutex<BTreeSet<String>>>,
    /// Rung when there is something new in `worked`.
    news: Arc<tokio::sync::Notify>,
}

impl From<Sender<Event>> for Events {
    fn from(outgoing: Sender<Event>) -> Self {
        assert!(
            outgoing.capacity().is_none(),
            "Code events use an unbounded runtime channel"
        );
        Self {
            outgoing,
            state: Arc::default(),
            worked: Arc::default(),
            news: Arc::default(),
        }
    }
}

impl Events {
    #[cfg(test)]
    pub(super) fn sender(&self) -> Sender<Event> {
        self.outgoing.clone()
    }

    pub(super) fn try_send(&self, event: Event) -> Result<(), SendError<()>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Event::Code(event) = &event {
            state.clock = crate::now();
            if let CodeEvent::Peeked { .. } = event {
                // A peek is for the screen: the end of a conversation nobody has
                // started. Kept here it would be held a second time, joined to
                // itself by a second peek, and saved as if it were the whole.
                // Only the board reads it, for the agent's last words.
                let now = state.clock;
                state.board.apply(event, now);
            } else {
                state.apply(event);
            }
            // Asking too: an agent can wait for hours, and Sovra may not get to say
            // goodbye.
            let worked = match event {
                CodeEvent::TurnStarted { session_id, .. }
                | CodeEvent::ContinuationStarted { session_id }
                | CodeEvent::CompactionStarted { session_id }
                | CodeEvent::TurnEnded { session_id, .. }
                | CodeEvent::Question { session_id, .. } => Some(session_id),
                CodeEvent::Call { session_id, call } => {
                    (call.state == CallState::Asking).then_some(session_id)
                }
                _ => None,
            };
            if let Some(id) = worked {
                self.worked
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(id.clone());
                self.news.notify_one();
            }
            // This copy exists for the transcripts alone. Opened files and
            // folder listings belong to the screen; kept here they would pile
            // up for every session opened in this run.
            state.files.clear();
            // The live tails are for the Agents page; nothing here reads them.
            state.tails.clear();
            // An archived session's history is saved; opening it again restores
            // it from there, exactly as after a restart.
            if let CodeEvent::Archived { session_id } = event {
                state.transcripts.remove(session_id);
            }
        }
        // Keep reducer and delivery order identical across concurrent tool tasks.
        self.outgoing.try_send(event).map_err(|_| SendError(()))
    }

    pub(super) fn send(&self, event: Event) -> std::future::Ready<Result<(), SendError<()>>> {
        std::future::ready(self.try_send(event))
    }

    /// Waits until [`Self::take_worked`] has something new.
    pub(super) async fn news(&self) {
        self.news.notified().await;
    }

    /// When each agent that started, asked or stopped working since the last call last did
    /// something, for saving. Not every piece of a reply: these are
    /// enough to say when it was.
    pub(super) fn take_worked(&self) -> Vec<(String, Timestamp)> {
        let worked =
            std::mem::take(&mut *self.worked.lock().unwrap_or_else(PoisonError::into_inner));
        if worked.is_empty() {
            return Vec::new();
        }
        self.with_board(|board| {
            worked
                .into_iter()
                .filter_map(|id| {
                    let at = board.get(&id)?.last_active?;
                    Some((id, at))
                })
                .collect()
        })
    }

    /// Reads the agent board as of the last event sent.
    pub(super) fn with_board<R>(
        &self,
        read: impl FnOnce(&sovra_core::code::board::AgentBoard) -> R,
    ) -> R {
        read(
            &self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .board,
        )
    }

    pub(super) fn transcript(&self, session: &str, ending: Option<&CodeEvent>) -> CodeTranscript {
        let transcript = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .transcripts
            .get(session)
            .cloned()
            .unwrap_or_default();
        let mut preview = CodeState::default();
        preview.transcripts.insert(session.to_owned(), transcript);
        if let Some(event) = ending {
            preview.apply(event);
        }
        preview.transcripts.remove(session).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::code::{CodeEntry, CodeSessionSummary, PermissionMode};

    fn session(id: &str) -> CodeSessionSummary {
        CodeSessionSummary {
            last_active: None,
            number: Some(1),
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            id: id.into(),
            title: "Fix the login".into(),
            folder: "/p".into(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
        }
    }

    #[test]
    fn a_peeked_conversation_reaches_the_board_and_is_never_kept_for_saving() {
        let (outgoing, _screen) = async_channel::unbounded();
        let events = Events::from(outgoing);
        let send = |event| events.try_send(Event::Code(event)).unwrap();
        send(CodeEvent::Loaded {
            sessions: vec![session("a")],
            sandboxed: false,
        });
        // Said about the session before anyone started it.
        send(CodeEvent::Notice {
            session_id: "a".into(),
            text: "The changes are in the project now, on main.".into(),
        });
        let noted = events.transcript("a", None);
        assert_eq!(noted.entries.len(), 1);

        let peeked = || CodeEvent::Peeked {
            session_id: "a".into(),
            transcript: Some(CodeTranscript {
                entries: vec![
                    CodeEntry::Prompt("Fix the login".into()),
                    CodeEntry::Reply {
                        text: "All done.".into(),
                        thinking: String::new(),
                    },
                ],
                ..CodeTranscript::default()
            }),
            error: None,
        };
        // Twice, as two windows would: nothing is joined to itself.
        send(peeked());
        send(peeked());
        assert_eq!(events.transcript("a", None), noted);
        assert_eq!(
            events.with_board(|board| board.get("a").map(|card| card.last_words.clone())),
            Some("All done.".to_owned())
        );
    }
}
