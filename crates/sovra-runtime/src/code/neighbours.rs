//! Tells each agent, with every request, who else works on its project.
//!
//! What is said is decided in `sovra_core::code::agent_talk` from the agent board.
//! This only remembers what each agent was told last, so the next note can say what
//! is new, and picks the words about tools that match what the agent can call.

use std::collections::HashMap;

use sovra_core::code::agent_talk::{self, Briefing, Told, Tools};

use super::events::Events;

/// What each agent was last told about the others, by session.
#[derive(Default)]
pub(super) struct Briefed(HashMap<String, Told>);

impl Briefed {
    /// The note for this agent's next request, from the board as it stands now.
    pub(super) fn next(&mut self, events: &Events, session_id: &str) -> Option<Briefing> {
        let told = self.0.entry(session_id.to_owned()).or_default();
        events.with_board(|board| agent_talk::brief(board, session_id, told))
    }

    /// The request that carried the last note failed, so the note may not have
    /// reached the agent: the next one describes everybody in full again.
    pub(super) fn again(&mut self, session_id: &str) {
        if let Some(told) = self.0.get_mut(session_id) {
            told.describe_again();
        }
    }

    /// An archived agent is told nothing more.
    pub(super) fn forget(&mut self, session_id: &str) {
        self.0.remove(session_id);
    }
}

/// The note for an outside engine. `tools`: it accepted Sovra's tool server, so it
/// can call `list_agents` and `message_agent`; otherwise it gets the list as text
/// and is not told to call what it does not have.
pub(super) fn for_engine(briefing: Option<&Briefing>, tools: bool) -> Option<String> {
    briefing.map(|briefing| briefing.text(if tools { Tools::Server } else { Tools::None }))
}

/// The note for Sovra's own helper, whose two tools are its own.
pub(super) fn for_helper(briefing: Option<&Briefing>) -> Option<String> {
    briefing.map(|briefing| briefing.text(Tools::Own))
}

/// What goes before a request: results that came in since the last one, then the
/// note about the other agents.
pub(super) fn after(mut notices: Vec<String>, note: Option<String>) -> Vec<String> {
    notices.extend(note);
    notices
}
