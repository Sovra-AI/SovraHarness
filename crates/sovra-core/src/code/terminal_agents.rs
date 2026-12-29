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

/// A bounded preview of public conversation turns. Never log message contents.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub role: String,
    pub text: String,
}

impl Entry {
    pub fn checked(role: &str, text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty()
            || text.len() > 256 * 1024
            || super::visible::hides_something(text)
            || hooks::sensitive(text)
            || internal(text)
            || internal(role)
            || hooks::sensitive(role)
            || role.len() > 64
            || super::visible::hides_something(role)
        {
            return None;
        }
        let mut preview: String = text.chars().take(4096).collect();
        if preview.len() < text.len() {
            preview.push('…');
        }
        Some(Self {
            role: role.to_owned(),
            text: preview,
        })
    }
}

/// Only complete, readable one-time requests can be offered on the desktop.
pub fn reviewable(tool: &str, detail: &str) -> bool {
    !tool.trim().is_empty()
        && tool.len() <= 160
        && detail.len() <= 8192
        && [tool, detail]
            .iter()
            .all(|s| !super::visible::hides_something(s) && !hooks::sensitive(s))
}

fn internal(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "<system-reminder",
        "<system_instruction",
        "<system>",
        "<developer",
        "<environment_context",
        "<instructions>",
        "<turn_aborted",
        "<subagent_notification",
        "<tool_result",
        "<thinking>",
        "<task-notification",
        "<agent-message",
        "<session-message",
        "<local-command-",
        "<command-name>",
        "<command-message>",
        "<monitor-event",
        "<user_query>",
        "<user_info>",
        "<background_context>",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Entry([private])")
    }
}

#[derive(Default, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub entries: Vec<Entry>,
    pub sending: bool,
    pub notice: Option<String>,
    pub send_label: Option<String>,
    pub help: String,
    pub delivered: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Message(pub String);

/// A name the person gives a session of another program. Sovra keeps it; the
/// program's own records are never changed. Empty takes the name away again.
/// Like every session label, it stays out of the logs.
#[derive(Clone, PartialEq, Eq)]
pub struct Name(pub String);

impl Name {
    /// The name to keep, `None` to go back to the program's own, or why it
    /// cannot be used.
    pub fn checked(&self) -> Result<Option<String>, &'static str> {
        if self.0.trim().is_empty() {
            return Ok(None);
        }
        super::normalize_session_title(&self.0)
            .filter(|name| !super::visible::hides_something(name))
            .map(Some)
            .ok_or("Use a session name of 1–200 characters on one line.")
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Name([private])")
    }
}

impl std::fmt::Debug for Conversation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conversation")
            .field("entries", &self.entries.len())
            .field("sending", &self.sending)
            .finish_non_exhaustive()
    }
}
impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Message([private])")
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Agent {
    pub parent_session_id: Option<String>,
    pub is_subagent: bool,
    pub conversation: Option<Arc<Conversation>>,
    /// Provider metadata. A process with no known thread still has a card.
    pub session_id: Option<String>,
    /// What the person calls it in Sovra ([`Name`]); shown instead of `title`.
    pub name: Option<String>,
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
    pub fn needs_input(&self) -> bool {
        !self.saved
            && (!self.approvals.is_empty() || self.activity.as_deref() == Some("Waiting for input"))
    }

    /// What a name for this session is kept under. A program that has not said
    /// which session it is in yet has nothing lasting to keep a name for.
    pub fn name_key(&self) -> Option<String> {
        self.session_id
            .as_deref()
            .map(|id| format!("{}:{id}", self.provider.program()))
    }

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
                || internal(text)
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

/// What became of the person's own request to look for sessions again. Sovra also
/// looks by itself all the time; that is not said, or the page would never be still.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Search {
    #[default]
    Idle,
    Looking,
    Done {
        /// Sessions of other programs in the open projects.
        found: usize,
        /// How many of them were not known before.
        new: usize,
    },
}

impl Search {
    /// What to tell the person, in a few words; `None` until they ask.
    pub fn words(self) -> Option<String> {
        let sessions = |count: usize| {
            if count == 1 {
                "1 session".to_owned()
            } else {
                format!("{count} sessions")
            }
        };
        Some(match self {
            Self::Idle => return None,
            Self::Looking => "Looking for sessions…".into(),
            Self::Done { found: 0, .. } => {
                "Up to date. No sessions from other apps in your projects.".into()
            }
            Self::Done { found, new: 0 } => {
                format!(
                    "Up to date. Nothing new; {} from other apps.",
                    sessions(found)
                )
            }
            Self::Done { new, .. } => format!("Up to date. Found {} more.", sessions(new)),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub agents: Vec<Agent>,
    pub setup: Vec<Setup>,
    pub message: Option<String>,
    pub search: Search,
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
            search: self.search,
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
    fn message_content_is_private_and_control_records_are_excluded() {
        let entry = Entry::checked("You", "A private message").unwrap();
        assert!(!format!("{entry:?}").contains("A private"));
        assert!(Entry::checked("Helper", "<system-reminder>Hidden").is_none());
        assert!(Entry::checked("You", "<task-notification>Hidden").is_none());
        assert!(Entry::checked("You", "<agent-message from=\"abc\">Hidden").is_none());
        assert!(Entry::checked("You", "<monitor-event task_id=\"1\">Hidden").is_none());
        assert!(Entry::checked("You", "<user_query>Hidden").is_none());
        assert!(Entry::checked("You", "bearer sensitive").is_none());
        let mut a = Agent {
            title: Some("<system-reminder>".into()),
            ..Agent::default()
        };
        a.check_labels();
        assert!(a.title.is_none());
        let mut b = Agent {
            title: Some("<cross-session-message from=\"uds\">".into()),
            ..Agent::default()
        };
        b.check_labels();
        assert_eq!(
            b.title.as_deref(),
            Some("<cross-session-message from=\"uds\">")
        );
    }

    #[test]
    fn a_name_is_one_readable_line_and_stays_out_of_the_logs() {
        assert_eq!(
            Name("  Sign-up page ".into()).checked(),
            Ok(Some("Sign-up page".into()))
        );
        assert_eq!(Name("   ".into()).checked(), Ok(None));
        for refused in ["two\nlines", "hidden\u{202e}text", &"x".repeat(201)] {
            assert!(Name(refused.into()).checked().is_err(), "{refused:?}");
        }
        assert!(!format!("{:?}", Name("Private work".into())).contains("Private"));
        let named = Agent {
            session_id: Some("0f1e".into()),
            provider: Provider::Codex,
            ..Agent::default()
        };
        assert_eq!(named.name_key().as_deref(), Some("codex:0f1e"));
        assert_eq!(Agent::default().name_key(), None);
    }

    #[test]
    fn looking_again_says_that_it_looks_and_what_it_found() {
        assert_eq!(Search::Idle.words(), None);
        assert_eq!(
            Search::Looking.words().as_deref(),
            Some("Looking for sessions…")
        );
        for (found, new, words) in [
            (
                0,
                0,
                "Up to date. No sessions from other apps in your projects.",
            ),
            (1, 0, "Up to date. Nothing new; 1 session from other apps."),
            (3, 1, "Up to date. Found 1 session more."),
            (5, 2, "Up to date. Found 2 sessions more."),
        ] {
            assert_eq!(Search::Done { found, new }.words().as_deref(), Some(words));
        }
    }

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
