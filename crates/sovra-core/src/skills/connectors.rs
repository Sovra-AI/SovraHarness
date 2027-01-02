//! Pure connector requirements and AG-UI setup progress models for skills.
//!
//! No IO lives here. The runtime and UI build a [`ConnectorSetup`] from live
//! connector states (Chrome helper, official plugins, Google, Microsoft, GitHub,
//! messaging channels, online storage, or voice) and share the same shape with
//! paired phones over `remote_control`.

use serde::{Deserialize, Serialize};

use super::Skill;
use crate::chrome_helper::{ChromeStatus, SetupGap};
use crate::github::GitHubState;
use crate::google::GoogleState;
use crate::microsoft::MicrosoftState;
use crate::notebooklm::NotebookLmState;
use crate::plugins::{OFFICIAL_PLUGINS, OfficialPlugin, PluginLibrary};

/// Built-in connectors and official plugins that a skill may require.
/// Only these allowlisted IDs can be triggered by an in-chat install/connect action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectorId {
    Chrome,
    Google,
    Microsoft,
    GitHub,
    NotebookLm,
    Storage,
    Messaging,
    Supabase,
    RaspberryPi,
    Voice,
}

impl ConnectorId {
    pub const ALL: [Self; 10] = [
        Self::Chrome,
        Self::Google,
        Self::Microsoft,
        Self::GitHub,
        Self::NotebookLm,
        Self::Storage,
        Self::Messaging,
        Self::Supabase,
        Self::RaspberryPi,
        Self::Voice,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Google => "google",
            Self::Microsoft => "microsoft",
            Self::GitHub => "github",
            Self::NotebookLm => "notebooklm",
            Self::Storage => "storage",
            Self::Messaging => "messaging",
            Self::Supabase => "supabase",
            Self::RaspberryPi => "raspberry-pi",
            Self::Voice => "voice",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "chrome" => Some(Self::Chrome),
            "google" => Some(Self::Google),
            "microsoft" => Some(Self::Microsoft),
            "github" => Some(Self::GitHub),
            "notebooklm" => Some(Self::NotebookLm),
            "storage" => Some(Self::Storage),
            "messaging" => Some(Self::Messaging),
            "supabase" => Some(Self::Supabase),
            "raspberry-pi" => Some(Self::RaspberryPi),
            "voice" => Some(Self::Voice),
            _ => None,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome helper",
            Self::Google => "Google",
            Self::Microsoft => "Microsoft 365",
            Self::GitHub => "GitHub",
            Self::NotebookLm => "NotebookLM",
            Self::Storage => "Online storage",
            Self::Messaging => "WhatsApp or Telegram",
            Self::Supabase => "Local database plugin",
            Self::RaspberryPi => "Raspberry Pi plugin",
            Self::Voice => "Voice plugin",
        }
    }

    pub const fn kind(self) -> ConnectorKind {
        match self {
            Self::Chrome | Self::Voice => ConnectorKind::Helper,
            Self::Google | Self::Microsoft | Self::GitHub | Self::NotebookLm => {
                ConnectorKind::Account
            }
            Self::Storage => ConnectorKind::Storage,
            Self::Messaging => ConnectorKind::Channel,
            Self::Supabase | Self::RaspberryPi => ConnectorKind::Plugin,
        }
    }

    /// Whether one click in chat can start installing or connecting this connector.
    /// Services needing an API key, bucket credentials, or QR scan open their setup page.
    pub const fn can_install_in_chat(self) -> bool {
        matches!(
            self,
            Self::Chrome
                | Self::Google
                | Self::Microsoft
                | Self::GitHub
                | Self::Supabase
                | Self::RaspberryPi
        )
    }

    pub fn official_plugin(self) -> Option<&'static OfficialPlugin> {
        let repository = match self {
            Self::Supabase => "Sovra-AI/sovra-supabase",
            Self::RaspberryPi => "Sovra-AI/sovra-raspberry-pi",
            _ => return None,
        };
        OFFICIAL_PLUGINS
            .iter()
            .find(|plugin| plugin.repository == repository)
    }

    pub const fn fallback_tab(self) -> &'static str {
        match self {
            Self::Chrome | Self::Supabase | Self::RaspberryPi | Self::Voice => "plugins",
            Self::Google
            | Self::Microsoft
            | Self::GitHub
            | Self::NotebookLm
            | Self::Storage
            | Self::Messaging => "connections",
        }
    }

    pub const fn fallback_label(self) -> &'static str {
        match self {
            Self::Chrome | Self::Supabase | Self::RaspberryPi | Self::Voice => "Open Plugins",
            Self::Google
            | Self::Microsoft
            | Self::GitHub
            | Self::NotebookLm
            | Self::Storage
            | Self::Messaging => "Open Connections",
        }
    }

    pub const fn action_label(self) -> &'static str {
        match self {
            Self::Chrome => "Install Chrome helper",
            Self::Google => "Connect Google",
            Self::Microsoft => "Connect Microsoft 365",
            Self::GitHub => "Connect GitHub",
            Self::NotebookLm => "Open NotebookLM setup",
            Self::Storage => "Open storage setup",
            Self::Messaging => "Connect chat apps",
            Self::Supabase => "Install database plugin",
            Self::RaspberryPi => "Install Raspberry Pi plugin",
            Self::Voice => "Set up Voice",
        }
    }

    pub const fn summary(self) -> &'static str {
        match self {
            Self::Chrome => {
                "Install the Chrome helper so Sovra can open websites in a visible browser window."
            }
            Self::Google => "Connect your Google account to help with Gmail, Calendar and Drive.",
            Self::Microsoft => {
                "Connect your Microsoft 365 account to help with Outlook, files and tasks."
            }
            Self::GitHub => "Connect GitHub to read issues, pull requests and repositories.",
            Self::NotebookLm => {
                "Connect Google NotebookLM (Personal or Enterprise) to manage notebooks and research sources."
            }
            Self::Storage => {
                "Link an S3 bucket, WebDAV server or Azure Blob folder to browse your files."
            }
            Self::Messaging => {
                "Link WhatsApp or Telegram so Sovra can look up chats and send approved drafts."
            }
            Self::Supabase => {
                "Install the official local database plugin to start and manage databases on this computer."
            }
            Self::RaspberryPi => {
                "Install the official Raspberry Pi plugin to set up and check on your Pi or Pico."
            }
            Self::Voice => {
                "Turn on the Voice plugin to dictate drafts and hear messages read aloud."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorKind {
    Account,
    Plugin,
    Helper,
    Channel,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorPhase {
    NotConnected,
    Installing,
    NeedsSetup,
    Connected,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorStepState {
    Pending,
    InProgress,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorStep {
    pub label: String,
    pub state: ConnectorStepState,
    #[serde(default)]
    pub detail: String,
}

impl ConnectorStep {
    pub fn new(
        label: impl Into<String>,
        state: ConnectorStepState,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            state,
            detail: detail.into(),
        }
    }
}

/// Live AG-UI card payload describing a required connector and its setup progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorSetup {
    pub id: String,
    pub skill: String,
    pub title: String,
    pub kind: ConnectorKind,
    pub phase: ConnectorPhase,
    pub ready: bool,
    pub can_install_in_chat: bool,
    pub summary: String,
    pub action_label: String,
    pub fallback_tab: String,
    pub fallback_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub steps: Vec<ConnectorStep>,
}

impl ConnectorSetup {
    pub fn default_for(id: ConnectorId, skill_name: &str) -> Self {
        Self {
            id: id.slug().to_owned(),
            skill: skill_name.to_owned(),
            title: id.title().to_owned(),
            kind: id.kind(),
            phase: ConnectorPhase::NotConnected,
            ready: false,
            can_install_in_chat: id.can_install_in_chat(),
            summary: id.summary().to_owned(),
            action_label: id.action_label().to_owned(),
            fallback_tab: id.fallback_tab().to_owned(),
            fallback_label: id.fallback_label().to_owned(),
            percent: None,
            error: None,
            steps: default_steps(id),
        }
    }

    pub fn from_chrome_status(
        skill_name: &str,
        status: Option<&ChromeStatus>,
        installing: bool,
        error: Option<&str>,
    ) -> Self {
        let mut setup = Self::default_for(ConnectorId::Chrome, skill_name);
        if let Some(error) = error {
            setup.phase = ConnectorPhase::Failed;
            setup.percent = None;
            setup.error = Some(error.to_owned());
            "Try again".clone_into(&mut setup.action_label);
            setup.steps = vec![
                ConnectorStep::new("Check Google Chrome", ConnectorStepState::Completed, ""),
                ConnectorStep::new(
                    "Install the Sovra Chrome helper",
                    ConnectorStepState::Failed,
                    error,
                ),
                ConnectorStep::new("Connect Chrome to Sovra", ConnectorStepState::Pending, ""),
            ];
            return setup;
        }
        if installing {
            setup.phase = ConnectorPhase::Installing;
            setup.percent = Some(55);
            setup.steps = vec![
                ConnectorStep::new(
                    "Check Google Chrome",
                    ConnectorStepState::Completed,
                    "Checking browser installation.",
                ),
                ConnectorStep::new(
                    "Install the Sovra Chrome helper",
                    ConnectorStepState::InProgress,
                    "Preparing the helper on this computer…",
                ),
                ConnectorStep::new("Connect Chrome to Sovra", ConnectorStepState::Pending, ""),
            ];
            return setup;
        }
        let Some(status) = status else {
            return setup;
        };
        match status.gap {
            SetupGap::Ready => {
                setup.phase = ConnectorPhase::Connected;
                setup.ready = true;
                setup.percent = Some(100);
                setup.summary.clone_from(&status.guide);
                setup.steps = vec![
                    ConnectorStep::new("Check Google Chrome", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Install the Sovra Chrome helper",
                        ConnectorStepState::Completed,
                        "",
                    ),
                    ConnectorStep::new(
                        "Connect Chrome to Sovra",
                        ConnectorStepState::Completed,
                        "Ready to use in chat.",
                    ),
                ];
            }
            SetupGap::Chrome => {
                setup.phase = ConnectorPhase::NotConnected;
                setup.summary.clone_from(&status.guide);
                setup.steps = vec![
                    ConnectorStep::new(
                        "Check Google Chrome",
                        ConnectorStepState::Pending,
                        "Google Chrome needs to be installed.",
                    ),
                    ConnectorStep::new(
                        "Install the Sovra Chrome helper",
                        ConnectorStepState::Pending,
                        "",
                    ),
                    ConnectorStep::new("Connect Chrome to Sovra", ConnectorStepState::Pending, ""),
                ];
            }
            SetupGap::Extension => {
                setup.phase = ConnectorPhase::NotConnected;
                setup.percent = Some(33);
                setup.summary.clone_from(&status.guide);
                setup.steps = vec![
                    ConnectorStep::new("Check Google Chrome", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Install the Sovra Chrome helper",
                        ConnectorStepState::Pending,
                        "Ready to install.",
                    ),
                    ConnectorStep::new("Connect Chrome to Sovra", ConnectorStepState::Pending, ""),
                ];
            }
            SetupGap::Host => {
                setup.phase = ConnectorPhase::NotConnected;
                setup.percent = Some(66);
                setup.summary.clone_from(&status.guide);
                setup.steps = vec![
                    ConnectorStep::new("Check Google Chrome", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Install the Sovra Chrome helper",
                        ConnectorStepState::Completed,
                        "",
                    ),
                    ConnectorStep::new(
                        "Connect Chrome to Sovra",
                        ConnectorStepState::Pending,
                        "Ready to link with Sovra.",
                    ),
                ];
            }
        }
        setup
    }

    pub fn from_plugin_state(
        id: ConnectorId,
        skill_name: &str,
        library: &PluginLibrary,
        installing: bool,
        error: Option<&str>,
    ) -> Self {
        let mut setup = Self::default_for(id, skill_name);
        let Some(official) = id.official_plugin() else {
            setup.can_install_in_chat = false;
            return setup;
        };
        let installed = match official.installed_in(library) {
            Ok(installed) => installed,
            Err(problem) => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.can_install_in_chat = false;
                setup.summary = problem.to_string();
                setup.steps.clear();
                return setup;
            }
        };
        if let Some(error) = error {
            setup.phase = ConnectorPhase::Failed;
            setup.error = Some(error.to_owned());
            "Try again".clone_into(&mut setup.action_label);
            setup.steps = vec![
                ConnectorStep::new(
                    "Download official plugin",
                    ConnectorStepState::Failed,
                    error,
                ),
                ConnectorStep::new("Enable plugin skills", ConnectorStepState::Pending, ""),
                ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
            ];
            return setup;
        }
        if installing {
            setup.phase = ConnectorPhase::Installing;
            setup.percent = Some(50);
            setup.steps = vec![
                ConnectorStep::new(
                    "Download official plugin",
                    ConnectorStepState::InProgress,
                    "Installing from Sovra's official list…",
                ),
                ConnectorStep::new("Enable plugin skills", ConnectorStepState::Pending, ""),
                ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
            ];
            return setup;
        }
        if installed.is_some_and(|plugin| plugin.enabled) {
            setup.phase = ConnectorPhase::Connected;
            setup.ready = true;
            setup.percent = Some(100);
            setup.steps = vec![
                ConnectorStep::new(
                    "Download official plugin",
                    ConnectorStepState::Completed,
                    "",
                ),
                ConnectorStep::new("Enable plugin skills", ConnectorStepState::Completed, ""),
                ConnectorStep::new(
                    "Ready in chat",
                    ConnectorStepState::Completed,
                    "Ready to use.",
                ),
            ];
        } else if installed.is_some() {
            setup.phase = ConnectorPhase::NeedsSetup;
            setup.percent = Some(66);
            setup.summary = format!(
                "{} is installed, but turned off. Turn it on to use this skill.",
                id.title()
            );
            setup.action_label = format!("Turn on {}", id.title());
            setup.steps = vec![
                ConnectorStep::new(
                    "Download official plugin",
                    ConnectorStepState::Completed,
                    "",
                ),
                ConnectorStep::new(
                    "Enable plugin skills",
                    ConnectorStepState::Pending,
                    "Turned off right now.",
                ),
                ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
            ];
        }
        setup
    }

    pub fn from_google_state(skill_name: &str, state: &GoogleState, error: Option<&str>) -> Self {
        let mut setup = Self::default_for(ConnectorId::Google, skill_name);
        if let Some(error) = error {
            setup.phase = ConnectorPhase::Failed;
            setup.error = Some(error.to_owned());
            "Try again".clone_into(&mut setup.action_label);
            setup.steps = vec![
                ConnectorStep::new("Check Google setup", ConnectorStepState::Completed, ""),
                ConnectorStep::new("Sign in with Google", ConnectorStepState::Failed, error),
                ConnectorStep::new(
                    "Enable Gmail, Calendar & Drive",
                    ConnectorStepState::Pending,
                    "",
                ),
            ];
            return setup;
        }
        match state {
            GoogleState::Loading => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(20);
                setup.steps = vec![
                    ConnectorStep::new(
                        "Check Google setup",
                        ConnectorStepState::InProgress,
                        "Checking saved account…",
                    ),
                    ConnectorStep::new("Sign in with Google", ConnectorStepState::Pending, ""),
                    ConnectorStep::new(
                        "Enable Gmail, Calendar & Drive",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
            GoogleState::Unavailable { reason } => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.can_install_in_chat = false;
                setup.summary.clone_from(reason);
                "Open Connections".clone_into(&mut setup.action_label);
                setup.steps = vec![
                    ConnectorStep::new(
                        "Check Google setup",
                        ConnectorStepState::Pending,
                        "Add your Google sign-in details in Connections.",
                    ),
                    ConnectorStep::new("Sign in with Google", ConnectorStepState::Pending, ""),
                    ConnectorStep::new(
                        "Enable Gmail, Calendar & Drive",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
            GoogleState::NotConnected => {}
            GoogleState::Connecting { .. } => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(60);
                setup.steps = vec![
                    ConnectorStep::new("Check Google setup", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Sign in with Google",
                        ConnectorStepState::InProgress,
                        "Finish signing in on Google's page in your browser.",
                    ),
                    ConnectorStep::new(
                        "Enable Gmail, Calendar & Drive",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
            GoogleState::Connected(account) => {
                setup.phase = ConnectorPhase::Connected;
                setup.ready = true;
                setup.percent = Some(100);
                setup.summary = format!("Connected as {}.", account.email);
                setup.steps = vec![
                    ConnectorStep::new("Check Google setup", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Sign in with Google",
                        ConnectorStepState::Completed,
                        account.email.clone(),
                    ),
                    ConnectorStep::new(
                        "Enable Gmail, Calendar & Drive",
                        ConnectorStepState::Completed,
                        "Ready to use.",
                    ),
                ];
            }
            GoogleState::NeedsSignIn(account) => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.summary = format!("Sign in again as {} to keep using Google.", account.email);
                "Reconnect Google".clone_into(&mut setup.action_label);
                setup.steps = vec![
                    ConnectorStep::new("Check Google setup", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Sign in with Google",
                        ConnectorStepState::Pending,
                        "Your previous sign-in needs renewing.",
                    ),
                    ConnectorStep::new(
                        "Enable Gmail, Calendar & Drive",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
        }
        setup
    }

    pub fn from_microsoft_state(
        skill_name: &str,
        state: &MicrosoftState,
        error: Option<&str>,
    ) -> Self {
        let mut setup = Self::default_for(ConnectorId::Microsoft, skill_name);
        if let Some(error) = error {
            setup.phase = ConnectorPhase::Failed;
            setup.error = Some(error.to_owned());
            "Try again".clone_into(&mut setup.action_label);
            setup.steps = vec![
                ConnectorStep::new("Check Microsoft setup", ConnectorStepState::Completed, ""),
                ConnectorStep::new("Sign in with Microsoft", ConnectorStepState::Failed, error),
                ConnectorStep::new(
                    "Enable Outlook, files & tasks",
                    ConnectorStepState::Pending,
                    "",
                ),
            ];
            return setup;
        }
        match state {
            MicrosoftState::Loading => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(20);
                setup.steps = vec![
                    ConnectorStep::new(
                        "Check Microsoft setup",
                        ConnectorStepState::InProgress,
                        "Checking saved account…",
                    ),
                    ConnectorStep::new("Sign in with Microsoft", ConnectorStepState::Pending, ""),
                    ConnectorStep::new(
                        "Enable Outlook, files & tasks",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
            MicrosoftState::NeedsSetup => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.can_install_in_chat = false;
                "Open Connections".clone_into(&mut setup.action_label);
                setup.steps = vec![
                    ConnectorStep::new(
                        "Check Microsoft setup",
                        ConnectorStepState::Pending,
                        "Complete Microsoft setup in Connections first.",
                    ),
                    ConnectorStep::new("Sign in with Microsoft", ConnectorStepState::Pending, ""),
                    ConnectorStep::new(
                        "Enable Outlook, files & tasks",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
            MicrosoftState::NotConnected => {}
            MicrosoftState::Connecting { .. } => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(60);
                setup.steps = vec![
                    ConnectorStep::new("Check Microsoft setup", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Sign in with Microsoft",
                        ConnectorStepState::InProgress,
                        "Finish signing in on Microsoft's page in your browser.",
                    ),
                    ConnectorStep::new(
                        "Enable Outlook, files & tasks",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
            MicrosoftState::Connected(account) => {
                setup.phase = ConnectorPhase::Connected;
                setup.ready = true;
                setup.percent = Some(100);
                setup.summary = format!("Connected as {}.", account.email);
                setup.steps = vec![
                    ConnectorStep::new("Check Microsoft setup", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Sign in with Microsoft",
                        ConnectorStepState::Completed,
                        account.email.clone(),
                    ),
                    ConnectorStep::new(
                        "Enable Outlook, files & tasks",
                        ConnectorStepState::Completed,
                        "Ready to use.",
                    ),
                ];
            }
            MicrosoftState::NeedsSignIn(account) => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.summary = format!(
                    "Sign in again as {} to keep using Microsoft 365.",
                    account.email
                );
                "Reconnect Microsoft 365".clone_into(&mut setup.action_label);
                setup.steps = vec![
                    ConnectorStep::new("Check Microsoft setup", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Sign in with Microsoft",
                        ConnectorStepState::Pending,
                        "Your previous sign-in needs renewing.",
                    ),
                    ConnectorStep::new(
                        "Enable Outlook, files & tasks",
                        ConnectorStepState::Pending,
                        "",
                    ),
                ];
            }
        }
        setup
    }

    pub fn from_github_state(skill_name: &str, state: &GitHubState, error: Option<&str>) -> Self {
        let mut setup = Self::default_for(ConnectorId::GitHub, skill_name);
        if let Some(error) = error {
            setup.phase = ConnectorPhase::Failed;
            setup.error = Some(error.to_owned());
            "Try again".clone_into(&mut setup.action_label);
            setup.steps = vec![
                ConnectorStep::new("Start GitHub sign-in", ConnectorStepState::Completed, ""),
                ConnectorStep::new("Approve on GitHub", ConnectorStepState::Failed, error),
                ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
            ];
            return setup;
        }
        match state {
            GitHubState::Loading | GitHubState::CheckingKey => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(40);
                setup.steps = vec![
                    ConnectorStep::new(
                        "Start GitHub sign-in",
                        ConnectorStepState::InProgress,
                        "Checking GitHub access…",
                    ),
                    ConnectorStep::new("Approve on GitHub", ConnectorStepState::Pending, ""),
                    ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
                ];
            }
            GitHubState::NotConnected => {}
            GitHubState::Connecting { code, url } => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(60);
                setup.summary = format!("Open {url} and enter code {code} to finish connecting.");
                setup.steps = vec![
                    ConnectorStep::new("Start GitHub sign-in", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Approve on GitHub",
                        ConnectorStepState::InProgress,
                        format!("Code: {code}"),
                    ),
                    ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
                ];
            }
            GitHubState::Connected(account) => {
                setup.phase = ConnectorPhase::Connected;
                setup.ready = true;
                setup.percent = Some(100);
                setup.summary = format!("Connected as @{}.", account.login);
                setup.steps = vec![
                    ConnectorStep::new("Start GitHub sign-in", ConnectorStepState::Completed, ""),
                    ConnectorStep::new(
                        "Approve on GitHub",
                        ConnectorStepState::Completed,
                        format!("@{}", account.login),
                    ),
                    ConnectorStep::new(
                        "Ready in chat",
                        ConnectorStepState::Completed,
                        "Ready to use.",
                    ),
                ];
            }
            GitHubState::NeedsSignIn(account) => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.summary = format!("Reconnect @{} to keep using GitHub.", account.login);
                "Reconnect GitHub".clone_into(&mut setup.action_label);
            }
        }
        setup
    }

    pub fn from_notebooklm_state(
        skill_name: &str,
        state: &NotebookLmState,
        error: Option<&str>,
    ) -> Self {
        let mut setup = Self::default_for(ConnectorId::NotebookLm, skill_name);
        if let Some(error) = error {
            setup.phase = ConnectorPhase::Failed;
            setup.error = Some(error.to_owned());
            "Open Connections".clone_into(&mut setup.action_label);
            return setup;
        }
        match state {
            NotebookLmState::Loading => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(25);
            }
            NotebookLmState::Unavailable { reason } => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.summary.clone_from(reason);
            }
            NotebookLmState::NotConnected => {}
            NotebookLmState::Connecting { .. } => {
                setup.phase = ConnectorPhase::Installing;
                setup.percent = Some(60);
            }
            NotebookLmState::Connected(account) => {
                setup.phase = ConnectorPhase::Connected;
                setup.ready = !account.paused;
                setup.percent = Some(100);
                setup.summary = if account.paused {
                    format!("Connected as {} (paused).", account.email)
                } else {
                    format!("Connected as {} ({}).", account.email, account.mode.label())
                };
                setup.steps = vec![
                    ConnectorStep::new(
                        "Choose mode and project",
                        ConnectorStepState::Completed,
                        "",
                    ),
                    ConnectorStep::new(
                        "Sign in with Google",
                        ConnectorStepState::Completed,
                        account.email.clone(),
                    ),
                    ConnectorStep::new(
                        "Ready in chat",
                        ConnectorStepState::Completed,
                        if account.paused {
                            "Paused right now."
                        } else {
                            "Ready to use."
                        },
                    ),
                ];
            }
            NotebookLmState::NeedsSignIn(account) => {
                setup.phase = ConnectorPhase::NeedsSetup;
                setup.summary = format!(
                    "Sign in again as {} to keep using NotebookLM.",
                    account.email
                );
            }
        }
        setup
    }

    pub fn from_messaging_status(
        skill_name: &str,
        whatsapp_linked: bool,
        telegram_linked: bool,
    ) -> Self {
        let mut setup = Self::default_for(ConnectorId::Messaging, skill_name);
        if whatsapp_linked || telegram_linked {
            setup.phase = ConnectorPhase::Connected;
            setup.ready = true;
            setup.percent = Some(100);
            let linked = match (whatsapp_linked, telegram_linked) {
                (true, true) => "WhatsApp and Telegram are connected.",
                (true, false) => "WhatsApp is connected.",
                (false, true) => "Telegram is connected.",
                (false, false) => unreachable!(),
            };
            linked.clone_into(&mut setup.summary);
        }
        setup.steps = vec![
            ConnectorStep::new(
                "Link WhatsApp",
                if whatsapp_linked {
                    ConnectorStepState::Completed
                } else {
                    ConnectorStepState::Pending
                },
                if whatsapp_linked {
                    "Connected."
                } else {
                    "Scan a QR code in Connections."
                },
            ),
            ConnectorStep::new(
                "Link Telegram",
                if telegram_linked {
                    ConnectorStepState::Completed
                } else {
                    ConnectorStepState::Pending
                },
                if telegram_linked {
                    "Connected."
                } else {
                    "Add a bot token in Connections."
                },
            ),
        ];
        setup
    }

    pub fn from_storage(skill_name: &str, linked_count: usize) -> Self {
        let mut setup = Self::default_for(ConnectorId::Storage, skill_name);
        if linked_count > 0 {
            setup.phase = ConnectorPhase::Connected;
            setup.ready = true;
            setup.percent = Some(100);
            setup.summary = format!(
                "{linked_count} online storage {} connected.",
                if linked_count == 1 {
                    "place is"
                } else {
                    "places are"
                }
            );
            setup.steps = vec![ConnectorStep::new(
                "Link online storage",
                ConnectorStepState::Completed,
                format!("{linked_count} connected."),
            )];
        }
        setup
    }

    pub fn from_voice(skill_name: &str, ready: bool) -> Self {
        let mut setup = Self::default_for(ConnectorId::Voice, skill_name);
        if ready {
            setup.phase = ConnectorPhase::Connected;
            setup.ready = true;
            setup.percent = Some(100);
            "Voice is ready to use.".clone_into(&mut setup.summary);
            setup.steps = vec![ConnectorStep::new(
                "Enable Voice plugin",
                ConnectorStepState::Completed,
                "Ready.",
            )];
        }
        setup
    }
}

fn default_steps(id: ConnectorId) -> Vec<ConnectorStep> {
    match id {
        ConnectorId::Chrome => vec![
            ConnectorStep::new("Check Google Chrome", ConnectorStepState::Pending, ""),
            ConnectorStep::new(
                "Install the Sovra Chrome helper",
                ConnectorStepState::Pending,
                "",
            ),
            ConnectorStep::new("Connect Chrome to Sovra", ConnectorStepState::Pending, ""),
        ],
        ConnectorId::Google => vec![
            ConnectorStep::new("Check Google setup", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Sign in with Google", ConnectorStepState::Pending, ""),
            ConnectorStep::new(
                "Enable Gmail, Calendar & Drive",
                ConnectorStepState::Pending,
                "",
            ),
        ],
        ConnectorId::Microsoft => vec![
            ConnectorStep::new("Check Microsoft setup", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Sign in with Microsoft", ConnectorStepState::Pending, ""),
            ConnectorStep::new(
                "Enable Outlook, files & tasks",
                ConnectorStepState::Pending,
                "",
            ),
        ],
        ConnectorId::GitHub => vec![
            ConnectorStep::new("Start GitHub sign-in", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Approve on GitHub", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
        ],
        ConnectorId::NotebookLm => vec![
            ConnectorStep::new("Choose mode and project", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Sign in with Google", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
        ],
        ConnectorId::Supabase | ConnectorId::RaspberryPi => vec![
            ConnectorStep::new("Download official plugin", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Enable plugin skills", ConnectorStepState::Pending, ""),
            ConnectorStep::new("Ready in chat", ConnectorStepState::Pending, ""),
        ],
        ConnectorId::Messaging => vec![
            ConnectorStep::new(
                "Link WhatsApp",
                ConnectorStepState::Pending,
                "Scan a QR code in Connections.",
            ),
            ConnectorStep::new(
                "Link Telegram",
                ConnectorStepState::Pending,
                "Add a bot token in Connections.",
            ),
        ],
        ConnectorId::Storage => vec![ConnectorStep::new(
            "Link online storage",
            ConnectorStepState::Pending,
            "Add your bucket or server in Connections.",
        )],
        ConnectorId::Voice => vec![ConnectorStep::new(
            "Enable Voice plugin",
            ConnectorStepState::Pending,
            "Open Plugins to download or turn on Voice.",
        )],
    }
}

/// Returns the built-in connector a skill requires, if any.
pub fn required_connector(skill: &Skill) -> Option<ConnectorId> {
    match skill.name.as_str() {
        "google-workspace" => Some(ConnectorId::Google),
        "microsoft-workspace" => Some(ConnectorId::Microsoft),
        "github" => Some(ConnectorId::GitHub),
        "notebooklm" => Some(ConnectorId::NotebookLm),
        "storage" => Some(ConnectorId::Storage),
        "communications" => Some(ConnectorId::Messaging),
        "browse-the-web" | "install-chrome-plugin" => Some(ConnectorId::Chrome),
        "local-storage" | "start-supabase" | "database-records" => Some(ConnectorId::Supabase),
        "raspberry-pi" => Some(ConnectorId::RaspberryPi),
        "dictate" | "read-aloud" => Some(ConnectorId::Voice),
        _ => None,
    }
}
