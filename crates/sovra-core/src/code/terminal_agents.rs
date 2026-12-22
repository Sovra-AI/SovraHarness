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
            Self::Antigravity => "Antigravity",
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

    pub const fn dashboard(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("Open Claude"),
            Self::Codex => Some("Open Codex agents"),
            Self::Grok => Some("Open Grok dashboard"),
            Self::Antigravity => Some("Open Agent View"),
            Self::Gemini | Self::OpenCode => None,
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agent {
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
