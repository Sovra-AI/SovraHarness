//! The developer Code tab: permission modes and rules, path confinement, checkpoints
//! and session state. Pure rules only; the runtime does the file, process and git IO,
//! and the UI renders. Unlike the rest of Sovra, the Code tab is for developers, so its
//! copy may use developer terms (diff, commit, worktree, sandbox).

mod checkpoints;
mod glob;
mod mode;
mod path;
mod permissions;
mod tools;

pub use checkpoints::{Before, Checkpoint, CheckpointLog};
pub use glob::PathPattern;
pub use mode::PermissionMode;
pub use path::{ProjectPath, resolve};
pub use permissions::{
    AskReason, CheckContext, Decision, DenyReason, PermissionRule, RuleEffect, RuleTarget,
    ToolAction, decide,
};
use serde::{Deserialize, Serialize};

/// A project-owned instruction file, ordered from the git root to the session folder.
/// Its content is context for the helper, never permission to bypass tool checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectInstruction {
    pub path: String,
    pub text: String,
}
pub use tools::{
    CodeToolOutcome, CodeToolRequest, DEFAULT_READ_LINES, EditError, FolderEntry, Found, GrepMatch,
    MAX_LINE_CHARS, MAX_RESULTS, MAX_TEXT_BYTES, MAX_TODOS, ProjectAccess, ProjectFileError,
    ProjectFiles, TodoItem, TodoStatus, apply_edit, glob_patterns, number_lines, readable,
    validate_todos,
};

/// One Code session as the session sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeSessionSummary {
    pub id: String,
    pub title: String,
    /// The project folder as an absolute path.
    pub folder: String,
    pub mode: PermissionMode,
    pub archived: bool,
}

/// Requests from the Code tab to the runtime. Wired into `Command` in sub-plan 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeCommand {
    Load,
    Open {
        folder: String,
    },
    SetMode {
        session_id: String,
        mode: PermissionMode,
    },
    Archive {
        session_id: String,
    },
}

/// Runtime notifications for the Code tab. Wired into `Event` in sub-plan 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeEvent {
    Loaded {
        sessions: Vec<CodeSessionSummary>,
        /// Whether the OS sandbox is active on this computer.
        sandboxed: bool,
    },
    Opened(CodeSessionSummary),
    ModeChanged {
        session_id: String,
        mode: PermissionMode,
    },
    Archived {
        session_id: String,
    },
    Error(String),
}

/// The Code tab's sessions, folded from [`CodeEvent`]s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeState {
    /// Most recently opened first.
    pub sessions: Vec<CodeSessionSummary>,
    pub active: Option<String>,
    pub sandboxed: bool,
    pub loaded: bool,
    pub error: Option<String>,
}

impl CodeState {
    pub fn apply(&mut self, event: &CodeEvent) {
        match event {
            CodeEvent::Loaded {
                sessions,
                sandboxed,
            } => {
                self.sandboxed = *sandboxed;
                self.sessions = sessions
                    .iter()
                    .cloned()
                    .map(|mut session| {
                        session.mode = session.mode.effective(*sandboxed);
                        session
                    })
                    .collect();
                self.loaded = true;
                self.error = None;
                let keep = self
                    .active
                    .as_deref()
                    .is_some_and(|id| self.open_session(id).is_some());
                if !keep {
                    self.active = self.first_open();
                }
            }
            CodeEvent::Opened(session) => {
                self.sessions.retain(|existing| existing.id != session.id);
                let mut session = session.clone();
                session.mode = session.mode.effective(self.sandboxed);
                self.active = Some(session.id.clone());
                self.sessions.insert(0, session);
                self.error = None;
            }
            CodeEvent::ModeChanged { session_id, mode } => {
                let sandboxed = self.sandboxed;
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                {
                    session.mode = mode.effective(sandboxed);
                }
            }
            CodeEvent::Archived { session_id } => {
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                {
                    session.archived = true;
                }
                if self.active.as_deref() == Some(session_id.as_str()) {
                    self.active = self.first_open();
                }
            }
            CodeEvent::Error(message) => self.error = Some(message.clone()),
        }
    }

    /// The session the tab shows, when one is open.
    pub fn active_session(&self) -> Option<&CodeSessionSummary> {
        self.active.as_deref().and_then(|id| self.open_session(id))
    }

    fn open_session(&self, id: &str) -> Option<&CodeSessionSummary> {
        self.sessions
            .iter()
            .find(|session| session.id == id && !session.archived)
    }

    fn first_open(&self) -> Option<String> {
        self.sessions
            .iter()
            .find(|session| !session.archived)
            .map(|session| session.id.clone())
    }
}

#[cfg(test)]
mod tests;
