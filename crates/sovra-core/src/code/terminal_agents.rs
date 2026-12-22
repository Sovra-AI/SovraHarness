//! Live terminal sessions belong to their CLI. They are never saved, resumed as
//! another agent, given a prompt automatically or stopped with the workspace.
use std::sync::Arc;

pub mod hooks;
pub mod settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Provider {
    #[default]
    Claude,
    Codex,
    Grok,
    Antigravity,
    Gemini,
    OpenCode,
}

impl Provider {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Grok => "Grok",
            Self::Antigravity => "Google Antigravity",
            Self::Gemini => "Gemini CLI",
            Self::OpenCode => "OpenCode",
        }
    }

    pub const fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Grok => "grok",
            Self::Antigravity => "agy",
            Self::Gemini => "gemini",
            Self::OpenCode => "opencode",
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Approval {
    pub id: String,
    pub tool: String,
    pub detail: String,
}

impl std::fmt::Debug for Approval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Approval")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Agent {
    /// Provider metadata. A process with no known thread still has a card.
    pub session_id: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    /// Last reported activity as Unix seconds, independent of discovery time.
    pub updated_at: Option<u64>,
    /// A saved session has no live connection and cannot receive decisions.
    pub saved: bool,
    pub id: String,
    pub pid: u32,
    pub provider: Provider,
    pub folder: String,
    pub project: String,
    pub branch: Option<String>,
    pub worktree_root: Option<String>,
    pub terminal: Option<String>,
    pub approvals: Vec<Approval>,
    pub connected: bool,
    pub activity: Option<String>,
    pub claude_job: Option<String>,
}

// Session labels can describe private work. Keep them out of command/event logs.
impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("provider", &self.provider)
            .field("pid", &self.pid)
            .field("saved", &self.saved)
            .field("requests", &self.approvals.len())
            .finish_non_exhaustive()
    }
}

impl Agent {
    /// Never infer control of a session from the presence of a history record.
    pub fn can_receive_request(&self) -> bool {
        !self.saved && self.pid != 0
    }

    pub fn check_labels(&mut self) {
        fn checked(label: &mut Option<String>) {
            let Some(text) = label.as_mut() else { return };
            if text.trim().is_empty()
                || text.chars().any(char::is_control)
                || super::visible::hides_something(text)
                || hooks::sensitive(text)
            {
                *label = None;
            } else if let Some((end, _)) = text.char_indices().nth(200) {
                text.truncate(end);
                text.push('…');
            }
        }
        checked(&mut self.title);
        checked(&mut self.summary);
        checked(&mut self.activity);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    pub provider: Provider,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub agents: Vec<Agent>,
    pub setup: Vec<Setup>,
    pub message: Option<String>,
}

impl Snapshot {
    pub fn in_project(self: &Arc<Self>, project: &str) -> Arc<Self> {
        let matches = |agent: &Agent| super::projects::same(&agent.project, project);
        if self.agents.iter().all(matches) {
            return self.clone();
        }
        Arc::new(Self {
            agents: self.agents.iter().filter(|a| matches(a)).cloned().collect(),
            setup: self.setup.clone(),
            message: self.message.clone(),
        })
    }

    pub fn waiting(&self, agent: &str, request: &str) -> bool {
        self.agents
            .iter()
            .any(|a| a.id == agent && a.approvals.iter().any(|p| p.id == request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_session_metadata_is_never_an_approval_target_or_logged() {
        let mut a = Agent {
            title: Some("Private work".into()),
            summary: Some("bearer secret".into()),
            activity: Some("Hidden\u{202e}text".into()),
            saved: true,
            pid: 42,
            ..Agent::default()
        };
        assert!(!a.can_receive_request());
        assert!(!format!("{a:?}").contains("Private work"));
        a.check_labels();
        assert!(a.activity.is_none() && a.summary.is_none());
        assert_eq!(a.title.as_deref(), Some("Private work"));
    }

    #[test]
    fn project_scopes_a_live_decision_to_one_agent_and_drops_it_on_exit() {
        let mut board = crate::code::board::AgentBoard::default();
        let snapshot = Snapshot {
            agents: vec![
                Agent {
                    id: "a".into(),
                    project: "/left/shop".into(),
                    approvals: vec![Approval {
                        id: "one".into(),
                        ..Approval::default()
                    }],
                    ..Agent::default()
                },
                Agent {
                    id: "b".into(),
                    project: "/right/shop".into(),
                    ..Agent::default()
                },
            ],
            ..Snapshot::default()
        };
        let update = |s| super::super::CodeEvent::TerminalAgents(Arc::new(s));
        board.apply(&update(snapshot), crate::Timestamp(1));
        assert!(
            board
                .in_project(Some("/left/shop"))
                .terminal
                .waiting("a", "one")
        );
        assert!(
            !board
                .in_project(Some("/right/shop"))
                .terminal
                .waiting("a", "one")
        );
        assert!(!board.terminal.waiting("b", "one"));
        assert!(!board.terminal.waiting("a", "two"));
        board.apply(&update(Snapshot::default()), crate::Timestamp(2));
        assert!(!board.terminal.waiting("a", "one"));
    }
}
