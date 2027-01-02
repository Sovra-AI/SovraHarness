//! Which messages the person typed themselves. A button or a task also sends a message in
//! their name, and its words can be the AI's or somebody else's.

use super::WorkspaceState;

impl WorkspaceState {
    /// Says whether the person typed what is sent from now on. Gives back what held
    /// before, to be put back once it is sent.
    pub fn typing(&mut self, typing: bool) -> bool {
        std::mem::replace(&mut self.person_types, typing)
    }

    /// Keeps for a message that waits whether the person typed it.
    pub(super) fn queue_typed(&mut self, prompt: &str) {
        if self.person_types {
            self.queued_typed
                .insert((self.session_id.clone(), prompt.to_owned()));
        }
    }

    /// The messages that wait in the open chat and that the person did not type.
    pub fn waiting_not_typed(&self) -> Vec<String> {
        (self.queued_prompts.iter())
            .filter(|prompt| {
                let waiting = (self.session_id.clone(), (*prompt).clone());
                !self.queued_typed.contains(&waiting)
            })
            .cloned()
            .collect()
    }

    /// Whether the person typed the message that begins a turn.
    pub(super) fn turn_is_typed(&mut self, prompt: &str) -> bool {
        let queued = (self.queued_typed).remove(&(self.session_id.clone(), prompt.to_owned()));
        queued || self.person_types
    }
}
