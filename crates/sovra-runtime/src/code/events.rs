//! Runtime-owned transcript projection for persistence. The UI receives the same
//! ordered events and folds its own state; no mutable state crosses that boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use async_channel::{SendError, Sender};
use sovra_core::{
    Event, Timestamp,
    code::{CallState, CodeEntry, CodeEvent, CodeState, CodeTranscript, unfinished::can_change},
};

#[derive(Clone)]
pub(super) struct Events {
    outgoing: Sender<Event>,
    state: Arc<Mutex<CodeState>>,
    /// Sessions whose agent started, asked or stopped since this was last read.
    worked: Arc<Mutex<BTreeSet<String>>>,
    /// Rung when there is something new in `worked`, or a conversation to save soon.
    news: Arc<tokio::sync::Notify>,
    /// Conversations that changed since they were last saved, and whether something
    /// happened in them that is worth saving soon.
    unsaved: Arc<Mutex<BTreeMap<String, bool>>>,
    /// What each agent is in the middle of.
    pub(super) records: Arc<super::unfinished::Records>,
    /// Hears which pages the helpers name.
    pub(super) pages: super::live_output::Pages,
}

/// What an event means for saving: the agent's record must tell it, and the
/// conversation is worth saving soon.
#[derive(Default)]
struct Change {
    record: bool,
    soon: bool,
}

/// `None` when the event changes nothing that is saved. `state` is from before it.
fn change<'e>(state: &CodeState, event: &'e CodeEvent) -> Option<(&'e str, Change)> {
    let later = Change::default();
    Some(match event {
        CodeEvent::Call { session_id, call } => {
            // Output arriving line by line repeats the state the step is in.
            let was = state.transcripts.get(session_id).and_then(|transcript| {
                transcript
                    .entries
                    .iter()
                    .rev()
                    .find_map(|entry| match entry {
                        CodeEntry::Call(known) if known.call_id == call.call_id => {
                            Some(known.state)
                        }
                        _ => None,
                    })
            });
            let moved = was != Some(call.state);
            let asking = CallState::Asking;
            (
                session_id,
                Change {
                    record: moved
                        && (can_change(call.kind) || call.state == asking || was == Some(asking)),
                    soon: moved && (call.state == asking || call.state.settled()),
                },
            )
        }
        CodeEvent::Question {
            session_id,
            questions,
            ..
        } => (
            session_id,
            Change {
                record: true,
                soon: questions.is_some(),
            },
        ),
        CodeEvent::Inbox { session_id, .. } => (
            session_id,
            Change {
                record: true,
                soon: false,
            },
        ),
        CodeEvent::Steered { session_id, .. } => (
            session_id,
            Change {
                record: false,
                soon: true,
            },
        ),
        CodeEvent::Delta { session_id, .. }
        | CodeEvent::Todos { session_id, .. }
        | CodeEvent::Notice { session_id, .. } => (session_id, later),
        _ => return None,
    })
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
            unsaved: Arc::default(),
            records: Arc::default(),
            pages: super::live_output::Pages::default(),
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
            let changed = change(&state, event);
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
            match event {
                CodeEvent::Call { session_id, call } => self.records.began(session_id, call),
                CodeEvent::Inbox {
                    session_id,
                    messages,
                } => self.records.requeue(session_id, messages),
                _ => {}
            }
            if let Some((session, change)) = changed {
                if change.record {
                    self.records.touch(session);
                }
                self.save_later(session, change.soon);
            }
            // After the transcript has taken it in: the end of a turn is where its
            // whole answer can be read.
            if let CodeEvent::Call { session_id, .. } | CodeEvent::TurnEnded { session_id, .. } =
                event
            {
                self.pages
                    .overheard(event, state.transcripts.get(session_id));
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

    /// Notes that a conversation has changed since it was last saved.
    pub(super) fn save_later(&self, session: &str, soon: bool) {
        let mut unsaved = self.unsaved.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = unsaved.get_mut(session) {
            *known |= soon;
        } else {
            unsaved.insert(session.to_owned(), soon);
        }
        if soon {
            self.news.notify_one();
        }
    }

    /// Whether the conversation has changed since it was last saved, and whether that
    /// is worth saving soon.
    pub(super) fn unsaved(&self, session: &str) -> Option<bool> {
        self.unsaved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(session)
            .copied()
    }

    /// The conversation is being saved as it is now.
    pub(super) fn saving(&self, session: &str) {
        self.unsaved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session);
    }

    /// Has the actor look again at what there is to save.
    pub(super) fn ring(&self) {
        self.news.notify_one();
    }

    /// An engine opened its own conversation, whose name is needed to reopen it.
    pub(super) fn engine_opened(&self, session: &str) {
        self.records.touch(session);
        self.save_later(session, true);
    }

    /// Waits until there is something new to save.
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

    /// Reads the sessions as of the last event sent.
    pub(super) fn with_state<R>(&self, read: impl FnOnce(&CodeState) -> R) -> R {
        read(&self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Reads the agent board as of the last event sent.
    pub(super) fn with_board<R>(
        &self,
        read: impl FnOnce(&sovra_core::code::board::AgentBoard) -> R,
    ) -> R {
        self.with_state(|state| read(&state.board))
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
        // What the ending adds is as old as now, like everything folded here.
        let mut preview = CodeState {
            clock: crate::now(),
            ..CodeState::default()
        };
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
            feature: None,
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
            surface: sovra_core::code::Surface::Transcript,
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

    /// What is kept for saving says when each entry first appeared, so a
    /// conversation restored later can be read in time order with the others.
    #[test]
    fn what_is_kept_for_saving_holds_when_each_entry_appeared() {
        let (outgoing, _screen) = async_channel::unbounded();
        let events = Events::from(outgoing);
        let send = |event| events.try_send(Event::Code(event)).unwrap();
        let before = crate::now();
        send(CodeEvent::Loaded {
            sessions: vec![session("a")],
            sandboxed: false,
        });
        send(CodeEvent::TurnStarted {
            session_id: "a".into(),
            prompt: "Fix the login".into(),
        });
        for text in ["All ", "done."] {
            send(CodeEvent::Delta {
                session_id: "a".into(),
                thinking: false,
                text: text.into(),
            });
        }
        // The end of a turn that failed, as it is saved before it is folded.
        let ending = CodeEvent::TurnEnded {
            session_id: "a".into(),
            error: Some("The model could not be reached.".into()),
            undoable: false,
        };
        let kept = events.transcript("a", Some(&ending));
        assert_eq!(kept.entries.len(), 3, "{:?}", kept.entries);
        let times: Vec<_> = (0..kept.entries.len())
            .map(|index| kept.time(index))
            .collect();
        assert!(
            times
                .iter()
                .all(|at| at.is_some_and(|at| at >= before && at <= crate::now())),
            "{times:?}"
        );
        assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{times:?}");
    }
}
