//! Runtime-owned transcript projection for persistence. The UI receives the same
//! ordered events and folds its own state; no mutable state crosses that boundary.

use std::sync::{Arc, Mutex, PoisonError};

use async_channel::{SendError, Sender};
use sovra_core::{
    Event,
    code::{CodeEvent, CodeState, CodeTranscript},
};

#[derive(Clone)]
pub(super) struct Events {
    outgoing: Sender<Event>,
    state: Arc<Mutex<CodeState>>,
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
            state.apply(event);
            // This copy exists for the transcripts alone. Opened files and
            // folder listings belong to the screen; kept here they would pile
            // up for every session opened in this run.
            state.files.clear();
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
