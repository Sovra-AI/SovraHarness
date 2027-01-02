//! Pure workspace state machine: authentication, sidebar navigation, AG-UI chat
//! stream, `SovraSRX` 22-specialist roster, and `CogniRouteSLM` + `SovraSRX`
//! routing tree.

mod chat_group;
mod conversations;
mod for_code;
mod pressed;
mod typed;
mod unfinished;
mod workflow_lines;
pub use chat_group::TaskChat;
use conversations::ConversationRun;
pub use for_code::EarlierWords;
pub use pressed::Pressed;
pub(crate) use unfinished::before_note;
use workflow_lines::WorkflowLines;

use crate::agui::{AgUiWidget, ChatMessage};
use crate::chat_group::{ChatFor, FromGroup};
use crate::chat_history::{ChatHistoryFilter, ChatThread, NEW_CHAT_TITLE};
use crate::memory::Timestamp;
use crate::models::ModelKey;
use crate::protocol::Event;
use crate::providers::ModelTier;
use crate::routing_eval::evaluate_routing;
use crate::routing_tree::{DecisionBackend, RouteEvaluation, RoutingConfig, SelectionMode};
use crate::schedules::{
    ScheduleEvent, ScheduleItem, ScheduleRun, ScheduleStats, ScheduleStatus, create_in_book,
    default_schedules, delete_in_book, pause_in_book, resume_in_book, run_now_in_book,
};
use crate::specialists::{SpecialistAgentSpec, default_sovra_srx_agents};
use crate::status::RuntimeStatus;

/// Top-level screen route (Locked vault, Login, or authenticated Main Workspace).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenRoute {
    Unlock,
    Login,
    MainWorkspace,
}

/// Left sidebar navigation tabs (matching the reference screenshot + `SovraSRX` Schedules).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Chat,
    Knowledge,
    Models,
    Schedules,
    Settings,
    Skills,
    /// The user's AI team (`SovraSRX` Team).
    Team,
    /// Everything kept from chats: documents, code, tables, diagrams.
    Artifacts,
    /// Links this app can use. Appended so existing discriminants stay stable.
    Connections,
    /// Family or team computers joined together (`crate::group`).
    Groups,
    Training,
    Code,
    /// Add-ons from GitHub or a catalog: skills plus suggested connections, so
    /// neither the Skills nor the Connections page alone describes them.
    Plugins,
    /// Chats, files and notes kept together for one piece of work.
    Projects,
    /// Tasks Sovra does the same way every time. Appended, like the pages
    /// before it, so existing discriminants stay stable.
    Workflows,
}

impl NavTab {
    pub const ALL: [Self; 15] = [
        Self::Chat,
        Self::Projects,
        Self::Code,
        Self::Team,
        Self::Artifacts,
        Self::Groups,
        Self::Training,
        Self::Knowledge,
        Self::Skills,
        Self::Plugins,
        Self::Models,
        Self::Schedules,
        Self::Workflows,
        Self::Connections,
        Self::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Chat => "Chat",
            Self::Knowledge => "Knowledge",
            Self::Models => "Models",
            Self::Schedules => "Schedules",
            Self::Settings => "Settings",
            Self::Skills => "Skills",
            Self::Team => "Team",
            Self::Artifacts => "Artifacts",
            Self::Connections => "Connections",
            Self::Groups => "Groups",
            Self::Training => "Training",
            Self::Plugins => "Plugins",
            Self::Projects => "Projects",
            Self::Workflows => "Workflows",
        }
    }

    pub fn chrome_key(self) -> crate::models::ChromeKey {
        match self {
            Self::Code => crate::models::ChromeKey::NavCode,
            Self::Chat => crate::models::ChromeKey::NavChat,
            Self::Knowledge => crate::models::ChromeKey::NavKnowledge,
            Self::Models => crate::models::ChromeKey::NavModels,
            Self::Schedules => crate::models::ChromeKey::NavSchedules,
            Self::Settings => crate::models::ChromeKey::NavSettings,
            Self::Skills => crate::models::ChromeKey::NavSkills,
            Self::Team => crate::models::ChromeKey::NavTeam,
            Self::Artifacts => crate::models::ChromeKey::NavArtifacts,
            Self::Connections => crate::models::ChromeKey::NavConnections,
            Self::Groups => crate::models::ChromeKey::NavGroups,
            Self::Training => crate::models::ChromeKey::NavTraining,
            Self::Plugins => crate::models::ChromeKey::NavPlugins,
            Self::Projects => crate::models::ChromeKey::NavProjects,
            Self::Workflows => crate::models::ChromeKey::NavWorkflows,
        }
    }

    pub fn tooltip_key(self) -> crate::models::ChromeKey {
        match self {
            Self::Code => crate::models::ChromeKey::NavCodeTooltip,
            Self::Chat => crate::models::ChromeKey::NavChatTooltip,
            Self::Knowledge => crate::models::ChromeKey::NavKnowledgeTooltip,
            Self::Models => crate::models::ChromeKey::NavModelsTooltip,
            Self::Schedules => crate::models::ChromeKey::NavSchedulesTooltip,
            Self::Settings => crate::models::ChromeKey::NavSettingsTooltip,
            Self::Skills => crate::models::ChromeKey::NavSkillsTooltip,
            Self::Team => crate::models::ChromeKey::NavTeamTooltip,
            Self::Artifacts => crate::models::ChromeKey::NavArtifactsTooltip,
            Self::Connections => crate::models::ChromeKey::NavConnectionsTooltip,
            Self::Groups => crate::models::ChromeKey::NavGroupsTooltip,
            Self::Training => crate::models::ChromeKey::NavTrainingTooltip,
            Self::Plugins => crate::models::ChromeKey::NavPluginsTooltip,
            Self::Projects => crate::models::ChromeKey::NavProjectsTooltip,
            Self::Workflows => crate::models::ChromeKey::NavWorkflowsTooltip,
        }
    }

    #[must_use]
    pub fn label_in(self, language: &crate::models::UiLanguage) -> &'static str {
        crate::models::chrome(language, self.chrome_key())
    }
}

/// The OS window title: the page first so taskbars, Alt-Tab and tiling window
/// managers stay distinguishable when the product name is truncated.
///
/// `waiting` is how many coding agents wait for the person. It leads the title as
/// `(2)`, the way mail and chat windows count what is unread: it is seen from
/// another window or workspace, reads the same in every language, and is the last
/// thing a narrow tab cuts off.
pub fn window_title(
    route: ScreenRoute,
    tab: NavTab,
    product: &str,
    language: &crate::models::UiLanguage,
    waiting: usize,
) -> String {
    match route {
        ScreenRoute::Unlock | ScreenRoute::Login => product.to_owned(),
        ScreenRoute::MainWorkspace if waiting == 0 => {
            format!("{} — {product}", tab.label_in(language))
        }
        ScreenRoute::MainWorkspace => {
            format!("({waiting}) {} — {product}", tab.label_in(language))
        }
    }
}

/// One stop on the guided tour a newcomer sees after first signing in. Each stop opens
/// one page and explains, in everyday words, what it is for and one thing to try.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TourStep {
    /// Chat: what Sovra is and how the tour works.
    Welcome,
    /// Models: give Sovra an AI to think with (`OpenRouter` online, or Ollama on this computer).
    ConnectAi,
    /// Chat: ask, speak, or drop in photos and documents.
    AskAnything,
    /// Skills: every built-in ability, each with an example to try.
    Skills,
    /// Projects: chats, files, notes, meetings and task boards kept together.
    Projects,
    /// Knowledge: memories, connected folders and relationships across files.
    Knowledge,
    /// Artifacts: saved documents, custom screens and company records.
    SavedWork,
    /// Team: specialist helpers that think a question through together.
    Team,
    /// Connections: Google, Microsoft 365, GitHub, messaging, databases and storage.
    Connections,
    /// Plugins: Made by Sovra (Chrome, Voice) and community plugins.
    Plugins,
    /// Schedules: one-time and repeating jobs that run on their own.
    Schedules,
    /// Code: build and fix software with Sovra or your favorite coding helpers.
    Code,
    /// Groups: share with family or a team and borrow/lend AI.
    Groups,
    /// Training: teach your own small AI or teach a real chat AI on your writing.
    Training,
    /// Workflows: tasks done the same way every time.
    Workflows,
    /// Settings → Account & security: local account, password, lock and local encryption.
    PrivacyAndSecurity,
    /// Settings: personal instructions, appearance, phone pairing and background work.
    MakeItYours,
}

impl TourStep {
    pub const ALL: [Self; 17] = [
        Self::Welcome,
        Self::ConnectAi,
        Self::AskAnything,
        Self::Skills,
        Self::Projects,
        Self::Knowledge,
        Self::SavedWork,
        Self::Team,
        Self::Connections,
        Self::Plugins,
        Self::Schedules,
        Self::Workflows,
        Self::Code,
        Self::Groups,
        Self::Training,
        Self::PrivacyAndSecurity,
        Self::MakeItYours,
    ];

    /// How many stops the tour has.
    pub const COUNT: usize = Self::ALL.len();

    fn index(self) -> usize {
        match self {
            Self::Welcome => 0,
            Self::ConnectAi => 1,
            Self::AskAnything => 2,
            Self::Skills => 3,
            Self::Projects => 4,
            Self::Knowledge => 5,
            Self::SavedWork => 6,
            Self::Team => 7,
            Self::Connections => 8,
            Self::Plugins => 9,
            Self::Schedules => 10,
            Self::Workflows => 11,
            Self::Code => 12,
            Self::Groups => 13,
            Self::Training => 14,
            Self::PrivacyAndSecurity => 15,
            Self::MakeItYours => 16,
        }
    }

    /// 1-based position in the tour, e.g. "Step 3 of 17".
    pub fn step_number(self) -> usize {
        self.index() + 1
    }

    /// Short plain-English chapter label grouping the 17 stops into 4 calm stages.
    pub fn chapter(self) -> &'static str {
        match self {
            Self::Welcome | Self::ConnectAi | Self::AskAnything => "Getting started",
            Self::Skills | Self::Projects | Self::Knowledge | Self::SavedWork | Self::Team => {
                "Everyday work"
            }
            Self::Connections
            | Self::Plugins
            | Self::Schedules
            | Self::Workflows
            | Self::Code
            | Self::Groups
            | Self::Training => "Connect & build",
            Self::PrivacyAndSecurity | Self::MakeItYours => "Privacy & yours",
        }
    }

    pub fn target_tab(self) -> NavTab {
        match self {
            Self::Welcome | Self::AskAnything => NavTab::Chat,
            Self::ConnectAi => NavTab::Models,
            Self::Skills => NavTab::Skills,
            Self::Projects => NavTab::Projects,
            Self::Knowledge => NavTab::Knowledge,
            Self::SavedWork => NavTab::Artifacts,
            Self::Team => NavTab::Team,
            Self::Connections => NavTab::Connections,
            Self::Plugins => NavTab::Plugins,
            Self::Schedules => NavTab::Schedules,
            Self::Workflows => NavTab::Workflows,
            Self::Code => NavTab::Code,
            Self::Groups => NavTab::Groups,
            Self::Training => NavTab::Training,
            Self::PrivacyAndSecurity | Self::MakeItYours => NavTab::Settings,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Welcome => "Welcome to Sovra",
            Self::ConnectAi => "Give Sovra a brain",
            Self::AskAnything => "Ask, speak or drop in a file",
            Self::Skills => "See everything Sovra can do",
            Self::Projects => "Keep one project together",
            Self::Knowledge => "Sovra remembers & reads your folders",
            Self::SavedWork => "Saved work, custom screens & records",
            Self::Team => "Meet your AI team",
            Self::Connections => "Link your apps & storage",
            Self::Plugins => "Add Chrome, Voice & extra tools",
            Self::Schedules => "Put jobs on autopilot",
            Self::Workflows => "Hand over a routine task",
            Self::Code => "Build and fix software",
            Self::Groups => "Share with family or a team",
            Self::Training => "Teach your own AI",
            Self::PrivacyAndSecurity => "Keep your data private & locked",
            Self::MakeItYours => "Make Sovra yours & use it anywhere",
        }
    }

    /// What this page is for, in everyday words.
    pub fn explanation(self) -> &'static str {
        match self {
            Self::Welcome => {
                "Sovra is your own private AI helper on this computer. It can write, research, read your folders, remember what matters to you and link to your apps. Jump to any step along the bar above, or press End tour anytime."
            }
            Self::ConnectAi => {
                "Sovra needs an AI to think with. Choose OpenRouter online for hundreds of AIs (including free ones) with one account, or Ollama for a free private AI right on this computer. Once connected, you can also let Sovra pick a quick AI for easy questions and a stronger one for hard ones."
            }
            Self::AskAnything => {
                "Type in the box below and press Enter, just like asking a friend. Drag in or paste photos and documents to talk about them, use the microphone to speak instead of typing, or press the speaker to hear a reply read aloud. Type / to see shortcuts, or /help for every skill."
            }
            Self::Skills => {
                "Each card is a ready-made skill — from deep web research and household budgets to building your own screen or checking contracts. You never need to memorize commands: just ask in plain words, or press Try an example on any card."
            }
            Self::Projects => {
                "Planning a trip, renovating a room or running a job? Give it a name here to keep its chats, files, notes, meetings and boards in one tidy place. A board holds tasks, and follow-ups from a meeting can become tasks on it. Link a software project, or share the project with your group."
            }
            Self::Knowledge => {
                "When you mention something worth keeping — a birthday, a doctor or how you like things done — Sovra saves it here so you never repeat yourself. You can also connect folders on this computer so Sovra reads, sorts and maps connections across your files, and edit or forget any detail anytime."
            }
            Self::Workflows => {
                "A workflow is a task with several steps that Sovra does the same way every time, like counting the files in your Invoices folder every weekday at nine and telling you how many there are. It can also stop to ask you, for example before it moves a file. Describe the task and Sovra's helper makes it for you, or build one here by hand, step by step. Press Run and it runs. Before it does something new outside Sovra, it asks you once. One that starts at a set time has a switch beside Run. This page is where yours are kept."
            }
            Self::SavedWork => {
                "Letters, checklists, tables, code and pictures you save from chat live here so nothing gets lost. Ask Sovra to build an interactive screen of your own — like a packing tracker — and keep it here too. Switch to Records at the top to keep formal company decisions, supplier pages and recovery plans."
            }
            Self::Team => {
                "Sovra includes specialist helpers for writing, research, numbers, budgets, code and more. Talk to one helper for a focused job, or bring several into the same chat so they talk a big question through together and sum up a clear plan."
            }
            Self::Connections => {
                "Connect Google (Gmail, Calendar and Drive), Microsoft 365 (Outlook and OneDrive), GitHub, WhatsApp or Telegram so Sovra can check your day or draft messages. You can also set up a database on this computer, link online file storage, or plug in extra tool servers. Nothing is sent until you approve it."
            }
            Self::Plugins => {
                "Under Made by Sovra, turn on Chrome to watch Sovra browse and read websites in its own safe window, or Voice to speak and listen locally. Under Your plugins, add community skills, interactive charts or sealed-box tools from GitHub, a folder or a catalog — each arrives switched off until you check and approve it."
            }
            Self::Schedules => {
                "Describe a one-time or repeating task in plain words — like a weekday morning news summary or a timed WhatsApp reminder — and Sovra runs it at that time. You can pause or change any job whenever you like. Keep Sovra open so scheduled jobs can run."
            }
            Self::Code => {
                "Open a project folder (or a Raspberry Pi) and say what you want built or fixed. Pick Sovra's helper or tools like Claude, Codex, Grok, OpenCode or Antigravity, run several coding sessions side by side, use the built-in terminal, set a goal, or carry on interrupted work. Press Undo changes anytime."
            }
            Self::Groups => {
                "Start a private group with people you trust using an invite link that works from anywhere. Share notes, saved work, memories or helpers, choose roles like Viewer or Contributor, send a private note to one person, or let an older laptop borrow another group computer's AI. Nothing leaves until you press Share."
            }
            Self::Training => {
                "Teach a small AI on your own writing (or folders you marked OK to train on), alone or together with your group's computers. Or use Teach a real AI on this page to teach a downloaded chat AI your own words and compare its answers side by side. Everything stays on this computer."
            }
            Self::PrivacyAndSecurity => {
                "Your account stays on this computer. Here you can add a password, sign out, or turn on local data encryption to lock your saved chats, memories and files with a passphrase only you know — backed up by a one-time recovery key. Once turned on, lock Sovra anytime with /lock."
            }
            Self::MakeItYours => {
                "Write personal instructions Sovra follows in every chat, and pick your language, light or dark look and text size. Press This computer at the top to pair your Android phone or iPhone. Closing the window lets active work carry on in the background, and you can send bug reports or check for updates here too."
            }
        }
    }

    /// One concrete thing to try on this page, or `None` when the buttons say it.
    pub fn try_this(self) -> Option<&'static str> {
        match self {
            Self::Welcome => Some("The menu on the left marks the page each step is about."),
            Self::ConnectAi => Some(
                "Not sure? Choose OpenRouter. It takes about two minutes and works on any computer.",
            ),
            Self::AskAnything => {
                Some("Press Try a question below to fill in an example, then press Enter.")
            }
            Self::Skills => {
                Some("Try searching Skills for \"budget\", \"research\" or \"letter\".")
            }
            Self::Projects => {
                Some("Type a name, like \"Kitchen refit\", and press Create project.")
            }
            Self::Knowledge => {
                Some("Try telling Sovra in chat: \"Remember that my sister's birthday is 4 May.\"")
            }
            Self::SavedWork => Some(
                "Press Save under any chat reply to keep it here, or try /build-ui in chat to make a custom screen.",
            ),
            Self::Team => Some("Try: \"Plan a week-long family trip to Italy on a budget.\""),
            Self::Connections => Some(
                "Use the search box to find what you want to link, like \"email\" or \"storage\". Every link can be removed anytime.",
            ),
            Self::Plugins => Some(
                "Look under Made by Sovra to try Chrome or Voice, or switch to Your plugins to add one from GitHub.",
            ),
            Self::Schedules => {
                Some("Press Create schedule, then describe what Sovra should do and when.")
            }
            Self::Code => {
                Some("Press Open project and choose a folder. Nothing changes until you ask.")
            }
            Self::Workflows => Some("Try: \"Every Monday, tell me which tasks are due.\""),
            Self::Groups => Some(
                "Press Start a group or Join a group — everything walks you through step by step.",
            ),
            Self::Training => Some(
                "Press Start training to try the built-in garden sample — nothing starts until you press the button.",
            ),
            Self::PrivacyAndSecurity => Some(
                "Encryption is optional and can be turned on or off anytime right here without restarting Sovra.",
            ),
            Self::MakeItYours => {
                Some("Press Take a tour at the top of Settings anytime to watch this tour again.")
            }
        }
    }

    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub fn previous(self) -> Option<Self> {
        self.index().checked_sub(1).map(|i| Self::ALL[i])
    }
}

/// Authenticated user profile shown in the bottom-left workspace switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProfile {
    pub initials: String,
    pub full_name: String,
    pub email: String,
    pub workspace_label: String,
}

impl Default for UserProfile {
    fn default() -> Self {
        Self {
            initials: String::new(),
            full_name: String::new(),
            email: String::new(),
            workspace_label: "Personal Workspace".to_owned(),
        }
    }
}

/// A task's prompt waiting behind the answer a conversation is still writing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct QueuedScheduleRun {
    session_id: String,
    schedule_id: String,
    prompt: String,
}

/// Pure, deterministic state of the entire Sovra desktop UI.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent workspace flags; one enum would mix unrelated states"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceState {
    pub code: crate::code::CodeState,
    pub training: crate::training::TrainingState,
    pub runtime_status: RuntimeStatus,
    /// What is running that closing the window must not end.
    pub residency: crate::residency::Residency,
    pub memory_status: crate::MemoryStatus,
    pub route: ScreenRoute,
    pub active_tab: NavTab,
    pub user: UserProfile,
    /// Sign-in state, folded from [`Event::Auth`](crate::Event::Auth).
    pub auth: crate::auth::AuthState,
    /// Local data encryption & lock status, folded from [`Event::Vault`](crate::Event::Vault).
    pub vault: crate::vault::VaultStatus,
    pub session_id: String,
    pub messages: Vec<ChatMessage>,
    pub threads: Vec<ChatThread>,
    pub history_filter: ChatHistoryFilter,
    pub history_search: String,
    /// Why saved conversations could not be read or written, while that lasts.
    pub chat_history_notice: Option<String>,
    pub history_collapsed: bool,
    pub renaming_thread_id: Option<String>,
    pub queued_prompts: Vec<String>,
    /// The groups of this computer and what they have about a question.
    pub chat_groups: crate::chat_group::ChatGroups,
    /// Waiting messages that were sent from a phone, by chat and words.
    queued_from_phone: std::collections::BTreeSet<(String, String)>,
    /// A phone is what sends at this moment.
    phone_sends: bool,
    /// As [`Self::queued_from_phone`], for words the person typed.
    queued_typed: std::collections::BTreeSet<(String, String)>,
    /// The person typed what is being sent now.
    person_types: bool,
    /// As [`Self::queued_from_phone`], for words of something with a mark of its own.
    queued_pressed: std::collections::BTreeMap<(String, String), Option<FromGroup>>,
    /// Such words that are in the message box, and can be sent from there: they were stopped
    /// before they were sent, or a screen put them there.
    stopped_pressed: std::collections::BTreeMap<(String, String), FromGroup>,
    /// Where the words come from that are sent now, when nobody types them.
    pressed: Pressed,
    pub file_drafts: std::collections::BTreeMap<String, crate::files::AttachmentDraft>,
    pub file_setup: Option<crate::files::FileSetup>,
    pub is_generating: bool,
    /// Live model retry status for this conversation only. Never saved with its messages.
    pub is_reconnecting: bool,
    /// Chats whose reply the person stopped. What was on its way then is not shown.
    stopped_replies: std::collections::BTreeSet<String>,
    /// How often Sovra has asked the AI again without any answer. Never saved.
    /// See [`Self::is_trying_again`].
    tries_unanswered: u32,
    pub schedules: Vec<ScheduleItem>,
    pub schedule_runs: Vec<ScheduleRun>,
    /// This computer's time zone, as the runtime reports it (with the
    /// schedules list, at startup and whenever it changes). Every page that
    /// shows a day or a clock time uses it; `None` until reported, when pages
    /// fall back to UTC. Only the runtime finds the zone; the UI never guesses.
    pub local_zone: Option<crate::time_zone::LocalZone>,
    pub specialists: Vec<SpecialistAgentSpec>,
    pub routing: RoutingConfig,
    pub last_route_evaluation: Option<RouteEvaluation>,
    /// Whether model connections/preferences have been loaded from the runtime.
    pub models_loaded: bool,
    /// Whether an active chat LLM is selected and has required credentials.
    pub has_active_llm: bool,
    /// This computer has no AI of its own but its group can answer (work handoff:
    /// in a group with "Use a free computer's AI" on). Prompts then go to the runtime
    /// instead of waiting for setup; the runtime says so if nobody is free.
    pub group_can_answer: bool,
    /// Total unread shared items across all groups this computer belongs to.
    pub group_unread: usize,
    /// Current deterministic setup progression stage.
    pub setup_stage: crate::models::SetupStage,
    /// Plain-language hint explaining what is needed to finish LLM setup when `!has_active_llm`.
    pub llm_setup_hint: Option<String>,
    /// Active step of the guided tour, when running.
    pub tour_step: Option<TourStep>,
    /// The tour already started on its own this run, so it never reopens after End tour.
    pub tour_offered: bool,
    /// Whether the user has completed or dismissed the guided onboarding tutorial.
    pub onboarding_completed: bool,
    /// Chrome and agent reply language. Defaults to English until preferences load.
    pub language: crate::models::UiLanguage,
    /// Session IDs for which the user explicitly renamed the title (prevents auto-title overwrite).
    user_renamed_threads: std::collections::BTreeSet<String>,
    /// Session IDs that have already requested or received an LLM-generated title.
    titled_threads: std::collections::BTreeSet<String>,
    model_connections: Vec<crate::models::ModelConnection>,
    /// The user's AI team, folded from [`Event::Teams`].
    pub team: crate::teams::TeamRoster,
    /// Saved artifacts, folded from [`Event::Artifacts`].
    pub artifacts: crate::artifacts::ArtifactLibrary,
    /// Saved workflows and the one that is open, folded from
    /// [`Event::WorkflowDesk`].
    pub workflow_desk: crate::workflow_desk::DeskState,
    /// The workflow that is on the screen beside a chat, and that chat, while the
    /// mark is on that says the person's messages there are about it. The window says
    /// so; it goes along with what they write.
    pub workflow_beside: Option<(String, crate::workflows::WorkflowId)>,
    /// Where the plans of this run of Sovra stand, folded from
    /// [`Event::WorkflowPlan`]. Not saved, so a card from before a restart is
    /// told from one that can be answered.
    pub workflow_plans: crate::workflow_builder::PlansState,
    /// Runs, open questions and whether everything is stopped, folded from
    /// [`Event::Workflow`].
    pub workflow_runs: crate::workflow_runs::RunsState,
    /// The lines in chats about workflows whose names were sent there.
    workflow_lines: WorkflowLines,
    /// Shared, so the Decisions page reads it on every redraw without
    /// copying every record; a decision event copies it only while a reader
    /// still holds the old one.
    pub decisions: std::sync::Arc<crate::decisions::DecisionBook>,
    /// The other company records, shared with their page the same way.
    pub records: std::sync::Arc<crate::records::RecordBook>,
    /// Projects and which one the Projects page shows.
    pub projects: crate::projects::ProjectsState,
    /// Empty, unfiled conversations reserved for project pages. Opening a view
    /// must not write a chat or change a project's saved revision.
    project_previews: std::collections::BTreeMap<String, String>,
    /// Personal channel connections (`WhatsApp` Personal companion state, QR pairing, bridged messages).
    pub connections: crate::connections::ConnectionsState,
    /// The Google account, folded from [`Event::Google`].
    pub google: crate::google::GoogleConnection,
    /// The GitHub account, folded from [`Event::GitHub`].
    pub github: crate::github::GitHubConnection,
    /// Online storage places on the Connections page.
    pub storage: crate::storage::StorageBook,
    pub microsoft: crate::microsoft::MicrosoftConnection,
    /// The `NotebookLM` connection (Personal v1 or Enterprise v1alpha), folded from [`Event::NotebookLm`].
    pub notebooklm: crate::notebooklm::NotebookLmConnection,
    /// Terminal commands, approvals and saved rules, folded from [`Event::Terminal`].
    pub terminal: crate::terminal::TerminalState,
    /// Who answers in the open chat. Each conversation keeps its own.
    pub room: crate::teams::TeamRoom,
    pub development: crate::development::DevelopmentState,
    /// The bell's list, folded from [`Event::Notifications`].
    pub notifications: crate::notifications::Inbox,
    /// New versions of Sovra, folded from [`Event::Updates`].
    pub updates: crate::updates::UpdateState,
    pub remote_control: crate::remote_control::RemoteState,
    /// AG-UI `subagentRunId` → the member it belongs to, for attributing messages.
    team_subagents: std::collections::BTreeMap<String, crate::agui::Speaker>,
    active_model_problem: Option<String>,
    /// A message sent before setup finished, as `(session_id, prompt)`. It is sent
    /// automatically once a model is ready, so nobody has to type it twice.
    prompt_awaiting_setup: Option<(String, String)>,
    background_conversations: std::collections::BTreeMap<String, ConversationRun>,
    /// "Run in chat" presses that found the chat busy: their prompts wait in
    /// that conversation's queue, and the run is recorded when one goes out.
    queued_schedule_runs: Vec<QueuedScheduleRun>,
    /// Queued task runs whose prompt has just gone out, as
    /// `(schedule_id, session_id)`, until the UI tells the scheduler.
    started_schedule_runs: Vec<(String, String)>,
    observed_at: Timestamp,
    next_msg_seq: u64,
    /// A step ran since the reply last said something; its next words start a new paragraph.
    step_since_text: bool,
    session_namespace: u128,
    next_thread_seq: u64,
}

/// What a message waits for that the person sent and Sovra keeps to send later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageWaits {
    /// This chat is still being answered.
    ForTheReply,
    /// There is no AI to answer it.
    ForAnAi,
}

impl MessageWaits {
    /// That it waits, for what, and what the person has to do about it, if anything. It is
    /// never to send it again: it is sent by itself.
    pub const fn words(self) -> &'static str {
        match self {
            Self::ForTheReply => {
                "Your message is waiting, because Sovra is still answering in this chat. It is sent by itself after that. There is nothing you have to do."
            }
            Self::ForAnAi => {
                "Your message is waiting, because Sovra has no AI to answer it yet. Set one up in Sovra on your computer, and your message is sent by itself."
            }
        }
    }
}

impl WorkspaceState {
    /// Starts a workspace with a fresh, externally supplied namespace. The app
    /// supplies OS randomness so even chats absent from loaded history stay distinct.
    /// Without a supplied clock, dates remain the Unix epoch until `observe_time`.
    pub fn new(session_namespace: u128) -> Self {
        Self::new_at(session_namespace, Timestamp(0))
    }

    /// The caller supplies wall time; the pure reducer never invents dates from IDs.
    pub fn new_at(session_namespace: u128, at: Timestamp) -> Self {
        let routing = RoutingConfig::default();
        let specialists = default_sovra_srx_agents();
        let initial_id = format!("chat-{session_namespace:032x}-0");
        let initial_thread = ChatThread::new(initial_id.clone(), at);
        Self {
            runtime_status: RuntimeStatus::default(),
            residency: crate::residency::Residency::default(),
            memory_status: crate::MemoryStatus::Unavailable,
            route: ScreenRoute::MainWorkspace,
            active_tab: NavTab::Chat,
            user: UserProfile::default(),
            auth: crate::auth::AuthState::default(),
            vault: crate::vault::VaultStatus::default(),
            session_id: initial_id,
            messages: Vec::new(),
            threads: vec![initial_thread],
            history_filter: ChatHistoryFilter::Chats,
            history_search: String::new(),
            chat_history_notice: None,
            history_collapsed: false,
            renaming_thread_id: None,
            queued_prompts: Vec::new(),
            chat_groups: crate::chat_group::ChatGroups::default(),
            queued_from_phone: std::collections::BTreeSet::new(),
            phone_sends: false,
            queued_typed: std::collections::BTreeSet::new(),
            person_types: false,
            queued_pressed: std::collections::BTreeMap::new(),
            stopped_pressed: std::collections::BTreeMap::new(),
            pressed: Pressed::InTheChat,
            file_drafts: std::collections::BTreeMap::new(),
            file_setup: None,
            is_generating: false,
            is_reconnecting: false,
            stopped_replies: std::collections::BTreeSet::new(),
            tries_unanswered: 0,
            schedules: default_schedules(),
            code: crate::code::CodeState::default(),
            training: crate::training::TrainingState::default(),
            schedule_runs: Vec::new(),
            local_zone: None,
            specialists,
            routing,
            last_route_evaluation: None,
            models_loaded: false,
            has_active_llm: false,
            group_can_answer: false,
            group_unread: 0,
            setup_stage: crate::models::SetupStage::Loading,
            llm_setup_hint: None,
            tour_step: None,
            tour_offered: false,
            onboarding_completed: false,
            language: crate::models::UiLanguage::default(),
            user_renamed_threads: std::collections::BTreeSet::new(),
            titled_threads: std::collections::BTreeSet::new(),
            model_connections: Vec::new(),
            team: crate::teams::TeamRoster::default(),
            artifacts: crate::artifacts::ArtifactLibrary::default(),
            workflow_desk: crate::workflow_desk::DeskState::default(),
            workflow_beside: None,
            workflow_plans: crate::workflow_builder::PlansState::default(),
            workflow_runs: crate::workflow_runs::RunsState::default(),
            workflow_lines: WorkflowLines::default(),
            decisions: std::sync::Arc::default(),
            records: std::sync::Arc::default(),
            projects: crate::projects::ProjectsState::default(),
            project_previews: std::collections::BTreeMap::new(),
            connections: crate::connections::ConnectionsState::default(),
            google: crate::google::GoogleConnection::default(),
            github: crate::github::GitHubConnection::default(),
            storage: crate::storage::StorageBook::default(),
            microsoft: crate::microsoft::MicrosoftConnection::default(),
            notebooklm: crate::notebooklm::NotebookLmConnection::default(),
            terminal: crate::terminal::TerminalState::default(),
            room: crate::teams::TeamRoom::ordinary(),
            development: crate::development::DevelopmentState::default(),
            notifications: crate::notifications::Inbox::default(),
            updates: crate::updates::UpdateState::default(),
            remote_control: crate::remote_control::RemoteState::default(),
            team_subagents: std::collections::BTreeMap::new(),
            active_model_problem: None,
            prompt_awaiting_setup: None,
            background_conversations: std::collections::BTreeMap::new(),
            queued_schedule_runs: Vec::new(),
            started_schedule_runs: Vec::new(),
            observed_at: at,
            next_msg_seq: 0,
            step_since_text: false,
            session_namespace,
            next_thread_seq: 0,
        }
    }
}

impl WorkspaceState {
    /// Folds a sign-in event and keeps the route and user profile in sync: a live
    /// session shows the workspace; a reported signed-out state gates it behind
    /// the Login screen. Until the runtime reports ([`crate::auth::AuthPhase::Unknown`])
    /// the route is left alone, so tests without an auth runtime keep working.
    pub fn apply_auth(&mut self, event: &crate::auth::AuthEvent) {
        self.auth.apply(event);
        self.google.sign_in_email = self
            .auth
            .session()
            .filter(|session| session.provider == crate::auth::AuthProvider::Google)
            .map(|session| session.email.clone());
        if matches!(
            event,
            crate::auth::AuthEvent::Server(_) | crate::auth::AuthEvent::AdvancedSetup(_)
        ) {
            return;
        }
        if let Some(session) = self.auth.session() {
            self.user = UserProfile {
                initials: session.initials(),
                full_name: session.full_name.clone(),
                email: session.email.clone(),
                workspace_label: if session.is_guest() {
                    "Guest session".to_owned()
                } else {
                    "Personal Workspace".to_owned()
                },
            };
            if !self.vault.locked {
                self.route = ScreenRoute::MainWorkspace;
                self.offer_first_tour();
            }
        } else if !matches!(self.auth.phase, crate::auth::AuthPhase::Unknown) {
            self.route = if self.vault.locked {
                ScreenRoute::Unlock
            } else {
                ScreenRoute::Login
            };
        }
    }

    /// Folds a local-encryption event, gating the UI behind `ScreenRoute::Unlock`
    /// whenever the vault is locked and wiping visible workspace records from RAM.
    pub fn apply_vault(&mut self, event: &crate::vault::VaultEvent) {
        self.vault.apply(event);
        if self.vault.locked {
            self.clear_sensitive_view_state();
            self.route = ScreenRoute::Unlock;
        } else if self.route == ScreenRoute::Unlock {
            self.route = if self.auth.session().is_some() {
                ScreenRoute::MainWorkspace
            } else {
                ScreenRoute::Login
            };
        }
    }

    /// Clears sensitive in-memory UI state when signing out or locking the vault.
    pub fn clear_sensitive_view_state(&mut self) {
        self.messages.clear();
        self.threads.clear();
        self.chat_history_notice = None;
        self.queued_prompts.clear();
        self.chat_groups.withdraw_all();
        self.queued_from_phone.clear();
        self.queued_typed.clear();
        self.queued_pressed.clear();
        self.stopped_pressed.clear();
        self.file_drafts.clear();
        self.artifacts = crate::artifacts::ArtifactLibrary::default();
        self.projects = crate::projects::ProjectsState::default();
        self.notifications = crate::notifications::Inbox::default();
        self.decisions = std::sync::Arc::default();
        self.records = std::sync::Arc::default();
        self.forget_workflows();
        self.background_conversations.clear();
        self.is_generating = false;
        self.is_reconnecting = false;
    }

    /// Forgets what is known of any workflow and its runs. It is told again
    /// once workflows go on.
    pub fn forget_workflows(&mut self) {
        self.workflow_desk = crate::workflow_desk::DeskState::default();
        self.workflow_beside = None;
        self.workflow_runs = crate::workflow_runs::RunsState::default();
        self.workflow_lines = WorkflowLines::default();
    }

    pub fn logout(&mut self) {
        self.clear_sensitive_view_state();
        self.route = if self.vault.locked {
            ScreenRoute::Unlock
        } else {
            ScreenRoute::Login
        };
    }

    pub fn select_tab(&mut self, tab: NavTab) {
        self.active_tab = tab;
    }

    /// Starts the guided tour at its first step and switches to that step's page.
    pub fn start_tour(&mut self) -> TourStep {
        let step = TourStep::Welcome;
        self.tour_step = Some(step);
        self.active_tab = step.target_tab();
        step
    }

    /// Advances to the next step in the interactive system tour, or completes the tour
    /// if currently on the final step.
    pub fn next_tour_step(&mut self) -> Option<TourStep> {
        let current = self.tour_step?;
        if let Some(next) = current.next() {
            self.tour_step = Some(next);
            self.active_tab = next.target_tab();
            Some(next)
        } else {
            self.tour_step = None;
            self.onboarding_completed = true;
            self.active_tab = NavTab::Chat;
            None
        }
    }

    /// Moves back one step in the interactive system tour.
    pub fn prev_tour_step(&mut self) -> Option<TourStep> {
        let prev = self.tour_step?.previous()?;
        self.tour_step = Some(prev);
        self.active_tab = prev.target_tab();
        Some(prev)
    }

    /// Jumps directly to a chosen step in the guided tour.
    pub fn jump_to_tour_step(&mut self, step: TourStep) -> TourStep {
        self.tour_step = Some(step);
        self.active_tab = step.target_tab();
        step
    }

    /// Ends or skips the interactive system tour and marks onboarding completed.
    pub fn end_tour(&mut self) {
        self.tour_step = None;
        self.onboarding_completed = true;
    }

    /// Starts the tour on its own for someone who has never finished or skipped it,
    /// once they are signed in and their saved settings have loaded (either can
    /// arrive first). It waits on the opening chat page so it never pulls anyone
    /// away from a page they chose.
    fn offer_first_tour(&mut self) {
        if self.tour_offered
            || self.onboarding_completed
            || self.tour_step.is_some()
            || !self.models_loaded
            || self.auth.session().is_none()
            || self.route != ScreenRoute::MainWorkspace
            || self.active_tab != NavTab::Chat
            || !self.messages.is_empty()
        {
            return;
        }
        self.tour_offered = true;
        self.start_tour();
    }

    pub fn set_history_filter(&mut self, filter: ChatHistoryFilter) {
        self.history_filter = filter;
    }

    pub fn set_history_search(&mut self, query: &str) {
        query.clone_into(&mut self.history_search);
    }

    pub fn toggle_history_collapsed(&mut self) {
        self.history_collapsed = !self.history_collapsed;
    }

    /// Returns the currently active [`ChatThread`], if found.
    pub fn active_thread(&self) -> Option<&ChatThread> {
        self.threads
            .iter()
            .find(|t| t.id == self.session_id && t.is_active())
    }

    /// Set the observation time before applying user input or runtime events.
    /// A clock rollback must not reverse recorded conversation order.
    pub fn observe_time(&mut self, at: Timestamp) {
        self.observed_at = self.observed_at.max(at);
    }

    /// Last wall time the workspace was told about. Labels and graphs use this.
    pub fn now(&self) -> Timestamp {
        self.observed_at
    }

    fn sync_active_thread(&mut self) {
        if let Some(thread) = self.threads.iter_mut().find(|t| t.id == self.session_id) {
            thread.room.clone_from(&self.room);
            if thread.messages != self.messages {
                thread.messages.clone_from(&self.messages);
                thread.refresh_summary(thread.updated_at.max(self.observed_at));
            }
        } else {
            let mut thread = ChatThread::new(self.session_id.clone(), self.observed_at);
            thread.room.clone_from(&self.room);
            thread.messages.clone_from(&self.messages);
            thread.refresh_summary(self.observed_at);
            self.threads.push(thread);
        }
    }

    /// Sets who answers this chat, and names an empty untitled chat after that room.
    pub fn set_room(&mut self, room: crate::teams::TeamRoom) {
        let previous = std::mem::replace(&mut self.room, room);
        self.retitle_empty_thread(&previous);
        self.sync_active_thread();
    }

    /// Turns ask-everyone on or off for the open group. Other chats are unchanged.
    pub fn set_ask_everyone(&mut self, ask: bool) {
        if self.room.is_group() {
            let room = self.room.clone().with_ask_everyone(ask);
            self.set_room(room);
        }
    }

    fn retitle_empty_thread(&mut self, previous: &crate::teams::TeamRoom) {
        let previous_title = crate::teams::room_title(previous, &self.team.members);
        let next_title = crate::teams::room_title(&self.room, &self.team.members)
            .unwrap_or_else(|| NEW_CHAT_TITLE.to_owned());
        let session = self.session_id.clone();
        let renamed = self.user_renamed_threads.contains(&session);
        if let Some(thread) = self.threads.iter_mut().find(|thread| thread.id == session) {
            if !thread.messages.is_empty() || renamed {
                return;
            }
            let placeholder = thread.title == NEW_CHAT_TITLE
                || thread.title.trim().is_empty()
                || previous_title.as_deref() == Some(thread.title.as_str());
            if placeholder {
                thread.title = next_title;
            }
        }
    }

    /// Opens `room` as its own chat.
    ///
    /// The open empty untitled ordinary draft becomes that chat, so the first
    /// press does not leave two blanks. Every other start appends a new
    /// conversation. An older chat with the same helpers stays where it is.
    pub fn open_distinct_room(&mut self, room: crate::teams::TeamRoom) -> ChatThread {
        let adopt = self.active_thread().is_some_and(|thread| {
            thread.messages.is_empty()
                && thread.room.is_ordinary()
                && thread.chat_for.is_unchosen()
                && (thread.title == NEW_CHAT_TITLE || thread.title.trim().is_empty())
                && self.projects.book.of_chat(&thread.id).is_none()
                && !self.project_previews.contains_key(&thread.id)
        });
        if !adopt {
            self.open_another_chat(ChatFor::Unchosen);
        }
        self.set_room(room);
        self.active_thread()
            .cloned()
            .expect("opening a chat leaves one selected")
    }

    /// A new chat that is never an existing draft. A one-helper chat must stay put, and
    /// what is typed in an empty chat is not for a group that was chosen elsewhere.
    fn open_another_chat(&mut self, chat_for: ChatFor) -> ChatThread {
        self.sync_active_thread();
        self.park_conversation();
        self.history_filter = ChatHistoryFilter::Chats;
        self.active_tab = NavTab::Chat;
        self.renaming_thread_id = None;
        let thread = ChatThread {
            chat_for,
            ..ChatThread::new(self.fresh_thread_id(), self.observed_at)
        };
        self.threads.push(thread.clone());
        self.focus_conversation(&thread);
        thread
    }

    /// [`Self::start_new_chat`] for something from a chat with this choice.
    pub fn start_new_chat_for(&mut self, choice: ChatFor) -> ChatThread {
        if choice.is_unchosen() {
            self.start_new_chat()
        } else {
            self.open_another_chat(choice)
        }
    }

    /// Starts a fresh chat conversation thread (or focuses an existing empty draft).
    pub fn start_new_chat(&mut self) -> ChatThread {
        self.sync_active_thread();
        self.park_conversation();
        self.history_filter = ChatHistoryFilter::Chats;
        self.active_tab = NavTab::Chat;
        self.renaming_thread_id = None;
        if let Some(existing_draft) = self.threads.iter().find(|t| {
            t.is_active()
                && t.is_untouched_draft()
                && self.projects.book.of_chat(&t.id).is_none()
                && !self.project_previews.contains_key(&t.id)
        }) {
            let draft = existing_draft.clone();
            self.focus_conversation(&draft);
            return draft;
        }
        let ts = self.observed_at;
        let new_id = self.fresh_thread_id();
        let thread = ChatThread::new(new_id, ts);
        self.threads.push(thread.clone());
        self.focus_conversation(&thread);
        thread
    }

    /// Resume the most recent conversation or reserve a draft scoped to
    /// this project. Never adopt another project's or a regular chat's input.
    pub fn visit_project_chat(&mut self, id: &str) -> bool {
        let Some(project) = self.projects.book.get(id).filter(|p| p.is_active()) else {
            return false;
        };
        if self.chat_project().is_some_and(|p| p.id == id) {
            return true;
        }
        let recent = self
            .threads
            .iter()
            .filter(|chat| {
                chat.is_active()
                    && (project.chats.contains(&chat.id)
                        || self.project_previews.get(&chat.id).is_some_and(|p| p == id))
            })
            .max_by_key(|chat| {
                (
                    !self.project_previews.contains_key(&chat.id),
                    chat.updated_at,
                )
            })
            .map(|chat| chat.id.clone());
        if let Some(recent) = recent {
            return self.select_thread(&recent);
        }
        let draft = self.open_another_chat(ChatFor::Unchosen);
        self.project_previews.insert(draft.id, id.to_owned());
        true
    }

    /// Opens an empty chat in a project, committing its reserved draft first.
    pub fn start_project_chat(&mut self, project_id: &str) -> Option<ChatThread> {
        self.start_project_chat_for(project_id, ChatFor::Unchosen)
    }

    /// [`Self::start_project_chat`] for something from a chat with this choice.
    pub fn start_project_chat_for(
        &mut self,
        project_id: &str,
        choice: ChatFor,
    ) -> Option<ChatThread> {
        let project = self
            .projects
            .book
            .get(project_id)
            .filter(|p| p.is_active())?;
        let reserved = |thread: &&ChatThread| {
            (self.project_previews.get(&thread.id)).is_some_and(|p| p == project_id)
        };
        // What was chosen for the open one, such as **Just me**, is for the message that is
        // sent in it now.
        let waiting = (self.active_thread())
            .filter(|thread| thread.messages.is_empty())
            .filter(reserved)
            .or_else(|| {
                (self.threads.iter())
                    .filter(|thread| thread.is_active() && thread.is_untouched_draft())
                    .find(reserved)
            })
            .or_else(|| {
                self.threads.iter().find(|thread| {
                    thread.is_active()
                        && thread.is_untouched_draft()
                        && project.chats.contains(&thread.id)
                })
            })
            .filter(|_| choice.is_unchosen())
            .map(|t| t.id.clone());
        if waiting.is_none() && project.chats.len() >= crate::projects::MAX_PROJECT_CHATS {
            self.projects.notice = Some(format!(
                "This project holds up to {} chats. Remove one chat first.",
                crate::projects::MAX_PROJECT_CHATS
            ));
            return None;
        }
        let thread = if let Some(waiting) = waiting {
            self.select_thread(&waiting);
            self.active_thread()?.clone()
        } else {
            self.open_another_chat(choice)
        };
        if let Err(error) = self
            .projects
            .book
            .add_chat(project_id, &thread.id, self.observed_at)
        {
            self.projects.notice = Some(error.to_string());
            self.project_previews
                .insert(thread.id, project_id.to_owned());
            return None;
        }
        self.project_previews.remove(&thread.id);
        Some(thread)
    }

    /// An ID no other project has, for a project the window is about to create.
    pub fn fresh_project_id(&self) -> String {
        let mut number = self.projects.book.all().len();
        loop {
            let id = format!("project-{:032x}-{number}", self.session_namespace);
            if self.projects.book.get(&id).is_none() {
                return id;
            }
            number += 1;
        }
    }

    /// The project the open chat is in.
    pub fn chat_project(&self) -> Option<&crate::projects::Project> {
        self.projects.book.of_chat(&self.session_id).or_else(|| {
            let id = self.project_previews.get(&self.session_id)?;
            self.projects
                .book
                .get(id)
                .filter(|project| project.is_active())
        })
    }

    /// The shared chat input and its panels also live inside a project.
    pub fn showing_chat(&self) -> bool {
        self.active_tab == NavTab::Chat
            || (self.active_tab == NavTab::Projects
                && self.projects.opened().is_some_and(|project| {
                    self.chat_project()
                        .is_some_and(|chat| chat.id == project.id)
                }))
    }

    /// Switches the active conversation to `session_id`.
    pub fn select_thread(&mut self, session_id: &str) -> bool {
        if self.session_id == session_id {
            self.active_tab = NavTab::Chat;
            return true;
        }
        self.sync_active_thread();
        let Some(target) = self
            .threads
            .iter()
            .find(|t| t.id == session_id && t.is_active())
            .cloned()
        else {
            return false;
        };
        self.park_conversation();
        self.focus_conversation(&target);
        self.renaming_thread_id = None;
        self.active_tab = NavTab::Chat;
        true
    }

    /// Toggles the pinned status of a conversation thread and returns the updated thread.
    pub fn toggle_thread_pin(&mut self, session_id: &str) -> Option<ChatThread> {
        let thread = self
            .threads
            .iter_mut()
            .find(|t| t.id == session_id && t.is_active())?;
        thread.pinned = !thread.pinned;
        Some(thread.clone())
    }

    /// Begins inline renaming for `session_id`, returning its current title.
    pub fn begin_rename_thread(&mut self, session_id: &str) -> Option<String> {
        let thread = self
            .threads
            .iter()
            .find(|t| t.id == session_id && t.is_active())?;
        self.renaming_thread_id = Some(session_id.to_owned());
        Some(thread.title.clone())
    }

    /// Cancels inline renaming without modifying any thread title.
    pub fn cancel_rename_thread(&mut self) {
        self.renaming_thread_id = None;
    }

    /// Renames `session_id` to `new_title` (ignoring blank titles) and returns the updated thread.
    pub fn rename_thread(&mut self, session_id: &str, new_title: &str) -> Option<ChatThread> {
        self.renaming_thread_id = None;
        let trimmed = new_title.trim();
        let thread = self
            .threads
            .iter_mut()
            .find(|t| t.id == session_id && t.is_active())?;
        if trimmed.is_empty() {
            NEW_CHAT_TITLE.clone_into(&mut thread.title);
        } else {
            trimmed.clone_into(&mut thread.title);
            self.user_renamed_threads.insert(session_id.to_owned());
        }
        Some(thread.clone())
    }

    /// Applies an AI-generated title to `session_id` unless the user manually renamed it.
    pub fn apply_generated_title(
        &mut self,
        session_id: &str,
        raw_title: &str,
    ) -> Option<ChatThread> {
        if self.user_renamed_threads.contains(session_id) {
            return None;
        }
        let cleaned = crate::chat_history::sanitize_generated_title(raw_title);
        if cleaned.is_empty() {
            return None;
        }
        self.titled_threads.insert(session_id.to_owned());
        let thread = self
            .threads
            .iter_mut()
            .find(|t| t.id == session_id && t.is_active())?;
        thread.title = cleaned;
        Some(thread.clone())
    }

    /// If `session_id` has completed its first exchange and has not yet been auto-titled
    /// by the model (or manually renamed), returns `(session_id, first_user_prompt, first_assistant_reply)`
    /// and marks it as requested so it only triggers once per conversation.
    pub fn take_pending_title_request(
        &mut self,
        session_id: &str,
    ) -> Option<(String, String, String)> {
        if self.user_renamed_threads.contains(session_id)
            || self.titled_threads.contains(session_id)
        {
            return None;
        }
        let thread = self
            .threads
            .iter()
            .find(|t| t.id == session_id && t.is_active())?;
        if thread.kind != crate::chat_history::ConversationKind::Chat {
            return None;
        }
        let first_user = thread
            .messages
            .iter()
            .find(|m| m.role == crate::agui::MessageRole::User && !m.text.trim().is_empty())?;
        // A second, ungrounded model call can invent a result in the sidebar
        // even when the document reader correctly withheld an answer.
        let question =
            crate::teams::strip_team_command(&first_user.text).unwrap_or(&first_user.text);
        if self
            .projects
            .book
            .of_chat(session_id)
            .is_some_and(|project| {
                Self::document_prompt(question) || project.request(question).is_some()
            })
        {
            return None;
        }
        let first_assistant = thread
            .messages
            .iter()
            .find(|m| workflow_lines::is_a_reply(m) && !m.text.trim().is_empty())?;
        self.titled_threads.insert(session_id.to_owned());
        Some((
            session_id.to_owned(),
            first_user.text.clone(),
            first_assistant.text.clone(),
        ))
    }

    /// Soft-deletes `session_id`. If it was the active session, switches to the most recent remaining thread or creates a fresh draft.
    pub fn delete_thread(&mut self, session_id: &str) -> bool {
        let deleted_at = self.observed_at;
        let Some(thread) = self
            .threads
            .iter_mut()
            .find(|t| t.id == session_id && t.is_active())
        else {
            return false;
        };
        thread.deleted_at = Some(deleted_at.max(thread.updated_at));
        self.project_previews.remove(session_id);
        self.background_conversations.remove(session_id);
        self.queued_schedule_runs
            .retain(|queued| queued.session_id != session_id);
        if self.renaming_thread_id.as_deref() == Some(session_id) {
            self.renaming_thread_id = None;
        }
        if self.session_id == session_id {
            let next_active = self
                .threads
                .iter()
                .filter(|t| {
                    t.is_active()
                        && !self.project_previews.contains_key(&t.id)
                        && !self.projects.hides_chat(&t.id)
                })
                .max_by_key(|t| t.updated_at)
                .cloned();
            if let Some(next) = next_active {
                self.focus_conversation(&next);
            } else {
                let new_id = self.fresh_thread_id();
                let fresh = ChatThread::new(new_id, deleted_at);
                self.threads.push(fresh.clone());
                self.focus_conversation(&fresh);
            }
        }
        true
    }

    fn fresh_thread_id(&mut self) -> String {
        loop {
            self.next_thread_seq = self
                .next_thread_seq
                .checked_add(1)
                .expect("a workspace cannot create 2^64 conversations");
            let id = format!(
                "chat-{:032x}-{}",
                self.session_namespace, self.next_thread_seq
            );
            if !self.threads.iter().any(|thread| thread.id == id) {
                return id;
            }
        }
    }

    /// Creates a new automation schedule and appends it to `self.schedules`.
    pub fn create_schedule(
        &mut self,
        name: &str,
        cadence: &str,
        prompt: &str,
    ) -> Option<ScheduleItem> {
        let mut book = self.schedule_book();
        let item = create_in_book(
            &mut book,
            name,
            cadence,
            prompt,
            None,
            self.observed_at,
            &self.local_zone_or_utc(),
        )
        .ok()?;
        self.apply_schedule_book(book);
        Some(item)
    }

    /// Deletes a schedule by `schedule_id`.
    pub fn delete_schedule(&mut self, schedule_id: &str) -> bool {
        let mut book = self.schedule_book();
        let removed = delete_in_book(&mut book, schedule_id);
        self.apply_schedule_book(book);
        removed
    }

    fn schedule_book(&self) -> crate::schedules::ScheduleBook {
        crate::schedules::ScheduleBook {
            next_seq: self
                .schedules
                .iter()
                .filter_map(|item| item.id.rsplit('-').next()?.parse().ok())
                .max()
                .unwrap_or(0),
            schedules: self.schedules.clone(),
            runs: self.schedule_runs.clone(),
        }
    }

    fn apply_schedule_book(&mut self, book: crate::schedules::ScheduleBook) {
        self.schedules = book.schedules;
        self.schedule_runs = book.runs;
    }

    fn apply_schedule_event(&mut self, event: &ScheduleEvent) {
        match event {
            ScheduleEvent::Snapshot {
                schedules,
                runs,
                zone,
            } => {
                self.schedules.clone_from(schedules);
                self.schedule_runs.clone_from(runs);
                self.local_zone = Some(zone.clone());
            }
            ScheduleEvent::Fired {
                schedule_id,
                session_id,
                name,
            } => {
                if !self.threads.iter().any(|thread| thread.id == *session_id) {
                    let mut thread = ChatThread::new_scheduled(
                        session_id.clone(),
                        schedule_id.clone(),
                        name,
                        self.observed_at,
                    );
                    // The chat shows what was asked, as it does when the person
                    // asks. A message or search task sends text and asks nothing.
                    let asked = self
                        .schedules
                        .iter()
                        .find(|item| item.id == *schedule_id)
                        .filter(|item| item.send.is_none() && item.research.is_none())
                        .map(|item| {
                            let asked = crate::schedules::fire_prompt(&item.name, &item.prompt);
                            (asked, item.from_group)
                        });
                    if let Some((asked, from)) = asked {
                        let id = self.fresh_message_id("user");
                        let mut message = ChatMessage::user(id, asked, "Just now");
                        message.occurred_at = Some(self.observed_at);
                        if let Some(from) = from {
                            message.words_are_from(from);
                            thread.chat_for = self.chat_of_task_from(from);
                        }
                        thread.messages.push(message);
                        thread.refresh_summary(self.observed_at);
                    }
                    self.threads.push(thread);
                }
            }
            ScheduleEvent::RunRecorded { run } => {
                if let Some(existing) = self.schedule_runs.iter_mut().find(|item| item.id == run.id)
                {
                    *existing = run.clone();
                } else {
                    self.schedule_runs.push(run.clone());
                }
            }
            ScheduleEvent::Created { .. } | ScheduleEvent::Error(_) => {}
        }
    }

    pub fn set_routing_mode(&mut self, mode: SelectionMode) {
        self.routing.mode = mode;
    }

    pub fn set_decision_backend(&mut self, backend: DecisionBackend) {
        self.routing.backend = backend;
    }

    pub fn set_specialist_model(
        &mut self,
        specialist_id: &str,
        model_override: Option<ModelKey>,
        preferred_tier: ModelTier,
    ) {
        if let Some(agent) = self.specialists.iter_mut().find(|a| a.id == specialist_id) {
            agent.model_override = model_override;
            agent.preferred_tier = preferred_tier;
        }
    }

    pub fn simulate_route_offline(&mut self, prompt: &str) -> RouteEvaluation {
        let eval = evaluate_routing(
            &self.routing,
            &self.specialists,
            prompt,
            None,
            self.routing.backend,
        );
        self.last_route_evaluation = Some(eval.clone());
        eval
    }

    fn refresh_llm_readiness(&mut self) {
        if !self.models_loaded {
            return;
        }
        let temp = crate::models::ModelsState {
            connections: self.model_connections.clone(),
            preferences: crate::models::ModelPreferences {
                active: self.routing.global_model.clone(),
                onboarding_completed: self.onboarding_completed,
                ..crate::models::ModelPreferences::default()
            },
            loaded: true,
            active_problem: self.active_model_problem.clone(),
            ..crate::models::ModelsState::default()
        };
        self.has_active_llm = temp.has_active_llm();
        self.setup_stage = temp.setup_stage();
        self.llm_setup_hint = temp.setup_status_hint();
    }

    pub fn submit_prompt(&mut self, raw_prompt: &str) -> Option<String> {
        let prompt = raw_prompt.trim();
        if prompt.is_empty() || (!self.is_generating && self.answers_a_yes(prompt)) {
            return None;
        }
        if self.models_loaded
            && !self.has_active_llm
            && !self.group_can_answer
            && !self.is_local_project_request(prompt)
        {
            // One message already waits for setup: a second one queues behind
            // it instead of replacing it, so both are sent, in order.
            if self.prompt_awaiting_setup.is_some() {
                self.queue_prompt(prompt);
                self.queue_typed(prompt);
                self.queue_pressed(prompt);
                return None;
            }
            self.append_user_turn(prompt);
            self.is_generating = false;
            self.prompt_awaiting_setup = Some((self.session_id.clone(), prompt.to_owned()));
            let widget = crate::agui::llm_setup_widget_for_stage(
                &self.setup_stage,
                self.llm_setup_hint.as_deref(),
            );
            self.attach_agui_widget(widget);
            self.sync_active_thread();
            return None;
        }
        if self.is_generating {
            self.queue_prompt(prompt);
            self.queue_typed(prompt);
            self.queue_pressed(prompt);
            return None;
        }
        if self.has_active_llm {
            self.clear_setup_card();
        }
        self.append_user_turn(prompt);
        Some(prompt.to_owned())
    }

    /// Answers a plain yes to a plan that waits. Only its button starts it, so
    /// the AI has nothing to add, and one on this computer would take minutes
    /// to say so. This starts nothing.
    fn answers_a_yes(&mut self, prompt: &str) -> bool {
        let plans_own = self.workflow_plans.waits_in(&self.session_id)
            && self.team_prompt(prompt).is_none()
            && crate::workflow_builder::answers_the_plan(prompt, &self.messages);
        if plans_own {
            self.append_user_turn(prompt);
            self.is_generating = false;
            let id = self.fresh_message_id("assistant");
            self.messages.push(ChatMessage::assistant(
                id,
                crate::workflow_builder::PRESS_BUILD_IT,
                "Just now",
                Vec::new(),
            ));
            self.sync_active_thread();
        }
        plans_own
    }

    /// Whether the last line of this chat is Sovra's own answer to a plain yes,
    /// so that the plan it is about has to be in view.
    pub fn points_at_the_plan(&self) -> bool {
        self.messages.last().is_some_and(|last| {
            last.role == crate::MessageRole::Assistant
                && last.text == crate::workflow_builder::PRESS_BUILD_IT
        })
    }

    /// What the message waits for that [`Self::submit_prompt`] was just given and did not
    /// send. `None` when nothing waits.
    pub fn last_message_waits(&self) -> Option<MessageWaits> {
        if self.prompt_awaiting_setup.is_some() && !self.has_active_llm {
            Some(MessageWaits::ForAnAi)
        } else if self.queued_prompts.is_empty() {
            None
        } else {
            Some(MessageWaits::ForTheReply)
        }
    }

    /// File turns remain in the composer until ready and are never queued without their files.
    pub fn submit_file_prompt(
        &mut self,
        prompt: &str,
        attachments: Vec<crate::files::Attachment>,
    ) -> bool {
        if self.is_generating
            || attachments.is_empty()
            || attachments.len() > crate::files::MAX_ATTACHMENTS
        {
            return false;
        }
        self.append_user_turn(prompt);
        if let Some(message) = self.messages.last_mut() {
            message.attachments = attachments;
        }
        self.sync_active_thread();
        true
    }

    /// Stops the visible turn and discards queued work so Stop cannot trigger another request.
    pub fn interrupt_generation(&mut self) {
        self.is_reconnecting = false;
        self.tries_unanswered = 0;
        self.note_a_stop();
        self.is_generating = false;
        self.queued_prompts.clear();
        self.queued_typed
            .retain(|(session_id, _)| session_id != &self.session_id);
        self.stop_pressed();
        self.queued_schedule_runs
            .retain(|queued| queued.session_id != self.session_id);
        self.stopped_replies.insert(self.session_id.clone());
        stop_unfinished_boards(&mut self.messages);
        self.team_subagents.clear();
        self.sync_active_thread();
    }

    fn append_user_turn(&mut self, prompt: &str) {
        // A line a workflow wrote is nobody's first message.
        if self
            .messages
            .iter()
            .all(crate::workflow_chat::is_workflow_line)
            && !self.user_renamed_threads.contains(&self.session_id)
            && let Some(placeholder) = crate::teams::room_title(&self.room, &self.team.members)
            && let Some(thread) = self
                .threads
                .iter_mut()
                .find(|thread| thread.id == self.session_id)
            && thread.title == placeholder
        {
            thread.title = crate::chat_history::derive_chat_title(prompt);
        }
        let user_id = self.fresh_message_id("user");
        let mut message = ChatMessage::user(user_id, prompt, "Just now");
        message.occurred_at = Some(self.observed_at);
        message.from_phone = self.turn_is_from_phone(prompt);
        let typed = self.turn_is_typed(prompt);
        let words_from = match self.turn_is_pressed(prompt) {
            Pressed::Of(from) => from,
            Pressed::InTheChat => {
                message.typed = typed;
                (!typed).then(|| self.words_pressed_here(prompt)).flatten()
            }
        };
        if let Some(from) = words_from {
            message.words_are_from(from);
        }
        self.messages.push(message);
        // What a group had about the last question is over with the next one.
        self.chat_groups.withdraw(&self.session_id);
        self.is_reconnecting = false;
        self.tries_unanswered = 0;
        self.is_generating = true;
        self.stopped_replies.remove(&self.session_id);
        self.sync_active_thread();
    }

    /// Local preparation has no model stream and must not queue the request
    /// for model setup or accidentally send it again on the next turn.
    pub fn record_project_request(&mut self, prompt: &str) {
        self.append_user_turn(prompt);
        self.is_generating = false;
        self.sync_active_thread();
    }

    pub fn record_project_result(&mut self, text: &str) {
        let id = self.fresh_message_id("assistant");
        self.messages
            .push(ChatMessage::assistant(id, text, "Just now", Vec::new()));
        self.sync_active_thread();
    }

    pub fn toggle_schedule(&mut self, schedule_id: &str) {
        let mut book = self.schedule_book();
        let paused = book
            .schedules
            .iter()
            .find(|item| item.id == schedule_id)
            .is_some_and(|item| item.status == ScheduleStatus::Active);
        if paused {
            let _ = pause_in_book(&mut book, schedule_id);
        } else {
            let _ = resume_in_book(
                &mut book,
                schedule_id,
                self.observed_at,
                &self.local_zone_or_utc(),
            );
        }
        self.apply_schedule_book(book);
    }

    /// Whether task `schedule_id` has a run that has not ended, or is already
    /// waiting its turn in a busy chat.
    pub fn schedule_is_running(&self, schedule_id: &str) -> bool {
        self.schedule_runs
            .iter()
            .any(|run| run.schedule_id == schedule_id && run.finished_at.is_none())
            || self
                .queued_schedule_runs
                .iter()
                .any(|queued| queued.schedule_id == schedule_id)
    }

    /// Task runs that waited in a busy chat and whose prompt has now gone out,
    /// as `(schedule_id, session_id)`. The caller tells the scheduler about
    /// each, so the run has a record there as well; taking them empties the list.
    pub fn take_started_schedule_runs(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.started_schedule_runs)
    }

    /// Runs a task in the open chat, or in a new one when the open chat is not the
    /// place for its words ([`Self::task_runs_in`]). Returns the prompt to send, or
    /// `None` when nothing should be sent now: the task is already running
    /// ([`Self::schedule_is_running`]), or the chat is busy and the prompt waits
    /// its turn. A waiting run is recorded when its prompt goes out
    /// ([`Self::take_started_schedule_runs`]).
    pub fn trigger_schedule(&mut self, schedule_id: &str) -> Option<String> {
        let item = self.schedules.iter().find(|item| item.id == schedule_id)?;
        // A second run beside one still going would have no record of its own.
        if self.schedule_is_running(schedule_id) {
            return None;
        }
        let schedule_name = item.name.clone();
        let prompt = crate::schedules::fire_prompt(&item.name, &item.prompt);
        let from = item.from_group;
        self.open_chat_of_task(schedule_id);
        if let Some(thread) = self.threads.iter_mut().find(|t| t.id == self.session_id)
            && thread.messages.is_empty()
        {
            thread.be_of_task(schedule_id, schedule_name);
        }
        self.history_filter = ChatHistoryFilter::Scheduled;
        self.active_tab = NavTab::Chat;
        let waiting = self.queued_prompts.len();
        // Nobody typed a task's words, and it says itself whose they can be.
        let before = self.pressing(Pressed::Of(from));
        let sent = self.submit_prompt(&prompt);
        self.pressing(before);
        let Some(sent) = sent else {
            // The chat is busy and the prompt joined its queue: remember which
            // task it belongs to, so the run is recorded when it is sent.
            if self.queued_prompts.len() > waiting {
                self.queued_schedule_runs.push(QueuedScheduleRun {
                    session_id: self.session_id.clone(),
                    schedule_id: schedule_id.to_owned(),
                    prompt: prompt.trim().to_owned(),
                });
            }
            return None;
        };
        // The run is recorded only once its prompt really goes out, matching
        // the runtime, which is told about this run in the same case.
        self.record_chat_run(schedule_id);
        Some(sent)
    }

    fn record_chat_run(&mut self, schedule_id: &str) {
        let mut book = self.schedule_book();
        let _ = run_now_in_book(
            &mut book,
            schedule_id,
            Some(self.session_id.clone()),
            self.observed_at,
        );
        self.apply_schedule_book(book);
    }

    pub fn schedule_stats(&self) -> ScheduleStats {
        crate::schedules::compute_stats_for(
            &self.schedules,
            &self.schedule_runs,
            self.observed_at,
            &self.local_zone_or_utc(),
        )
    }

    /// This computer's zone, or UTC before the runtime has reported it.
    pub fn local_zone_or_utc(&self) -> crate::time_zone::LocalZone {
        self.local_zone
            .clone()
            .unwrap_or_else(crate::time_zone::LocalZone::utc)
    }

    fn fold_event(&mut self, event: &Event) -> Option<String> {
        self.runtime_status.apply(event);
        self.count_tries(event);
        self.next_reply_begins(event);
        if self.is_reconnecting
            && matches!(
                event,
                Event::AgentResponseStarted { .. }
                    | Event::AgentChunk { .. }
                    | Event::AgentThinkingChunk { .. }
                    | Event::AgUiSurface { .. }
                    | Event::AgUi { .. }
                    | Event::AgentCompleted { .. }
                    | Event::AgentError { .. }
                    | Event::Stopped
            )
        {
            self.is_reconnecting = false;
        }
        match event {
            Event::Code(event) => {
                self.code.apply(event);
                None
            }
            Event::Schedule(event) => {
                self.apply_schedule_event(event);
                None
            }
            Event::Training(event) => {
                self.training.apply(event);
                None
            }
            Event::RemoteControl(event) => {
                self.remote_control.apply(event);
                None
            }
            Event::Development(event) => {
                self.development.apply(event);
                None
            }
            Event::Notifications(crate::notifications::NotificationEvent::Inbox(inbox)) => {
                self.notifications = inbox.clone();
                None
            }
            Event::Presence(crate::residency::PresenceEvent::Residency(residency)) => {
                self.residency = *residency;
                None
            }
            Event::Updates(event) => {
                self.updates.apply(event);
                None
            }
            Event::Vault(event) => {
                self.apply_vault(event);
                None
            }
            // The running version, so "Sovra version" reads right before the
            // updater says anything.
            Event::Ready { version } => {
                if self.updates.current.is_empty() {
                    self.updates.current.clone_from(version);
                }
                None
            }
            Event::Auth(auth_event) => {
                self.apply_auth(auth_event);
                None
            }
            Event::Memory(crate::MemoryEvent::Status(status)) => {
                self.memory_status = status.clone();
                None
            }
            Event::ChatHistoryNotice { message } => {
                self.chat_history_notice.clone_from(message);
                None
            }
            Event::ChatHistoryLoaded { threads } => {
                for incoming in threads {
                    let known = self.threads.iter().position(|t| t.id == incoming.id);
                    if known.is_some_and(|at| {
                        !self.threads[at].messages.is_empty() || incoming.messages.is_empty()
                    }) {
                        continue;
                    }
                    // A reply that still goes belongs to a chat that is known here, with its
                    // messages. So nothing is on its way for one that comes from the disk.
                    let mut incoming = incoming.clone();
                    unfinished::close_what_was_left(&mut incoming);
                    match known {
                        Some(at) => self.threads[at] = incoming,
                        None => self.threads.push(incoming),
                    }
                }
                if let Some(active) = self.threads.iter().find(|t| t.id == self.session_id)
                    && self.messages.is_empty()
                    && !active.messages.is_empty()
                {
                    self.messages.clone_from(&active.messages);
                    self.room.clone_from(&active.room);
                }
                self.find_workflow_lines(threads.iter().map(|thread| thread.id.as_str()));
                None
            }
            Event::Models(model_event) => {
                match model_event {
                    crate::models::ModelEvent::Loaded {
                        connections,
                        preferences,
                    } => {
                        self.models_loaded = true;
                        self.onboarding_completed = preferences.onboarding_completed;
                        self.offer_first_tour();
                        self.language.clone_from(&preferences.language);
                        self.model_connections.clone_from(connections);
                        self.routing.global_model.clone_from(&preferences.active);
                        self.refresh_llm_readiness();
                    }
                    crate::models::ModelEvent::PreferencesChanged(preferences) => {
                        self.onboarding_completed = preferences.onboarding_completed;
                        self.language.clone_from(&preferences.language);
                        self.routing.global_model.clone_from(&preferences.active);
                        self.refresh_llm_readiness();
                    }
                    crate::models::ModelEvent::ConnectionDeleted { id } => {
                        self.model_connections.retain(|c| c.id != *id);
                        if self
                            .routing
                            .global_model
                            .as_ref()
                            .is_some_and(|k| k.connection_id == *id)
                        {
                            self.routing.global_model = None;
                            self.active_model_problem = None;
                        }
                        self.refresh_llm_readiness();
                    }
                    crate::models::ModelEvent::ActiveModelStatus { problem } => {
                        self.active_model_problem.clone_from(problem);
                        self.refresh_llm_readiness();
                    }
                    _ => {}
                }
                self.take_prompt_awaiting_setup()
            }
            Event::RouteEvaluated { evaluation } => {
                self.last_route_evaluation = Some((**evaluation).clone());
                None
            }
            Event::ChatTitleGenerated { session_id, title } => {
                let _ = self.apply_generated_title(session_id, title);
                None
            }
            Event::Memory(crate::MemoryEvent::SourceSaved {
                message, receipt, ..
            }) => {
                if let Some(message) = message {
                    self.link_memory_source(message, &receipt.source_id);
                }
                None
            }
            Event::Memory(
                crate::MemoryEvent::Queued { .. }
                | crate::MemoryEvent::Processed(_)
                | crate::MemoryEvent::Review(_)
                | crate::MemoryEvent::Semantic(_),
            )
            | Event::Skills(_)
            | Event::Plugins(_)
            | Event::Screens(_)
            | Event::Voice(_)
            | Event::KnowledgeMapped { .. }
            | Event::MapTileLoaded { .. }
            | Event::ProjectPrepared(_)
            | Event::Explored { .. }
            | Event::FileIndex(_)
            | Event::Pong
            | Event::Chrome(_)
            | Event::Stopped
            // The window acts on these; nothing to keep.
            | Event::Presence(
                crate::residency::PresenceEvent::Show { .. }
                | crate::residency::PresenceEvent::Stopping(_),
            )
            // The window decides whether to show an alert; nothing to keep.
            | Event::Notifications(crate::notifications::NotificationEvent::Alert(_))
            | Event::PhoneInstall(_)
            | Event::FilePrepared(_)
            | Event::MediaPlayback(_)
            | Event::MediaPreviewLoaded { .. }
            // The Groups page folds these, and holds every shared note once.
            | Event::Group(_) => None,
            Event::ChatGroup(event) => {
                self.fold_chat_group(event);
                None
            }
            Event::Teams(team_event) => {
                self.team.apply(team_event);
                None
            }
            Event::Artifacts(artifact_event) => {
                self.artifacts.apply(artifact_event);
                None
            }
            Event::WorkflowDesk(event) => {
                self.workflow_desk.apply(event);
                None
            }
            Event::WorkflowPlan(event) => self.settle_plan(event),
            Event::Workflow(event) => {
                self.workflow_runs.apply(event);
                self.tell_chats_of_workflows(event);
                None
            }
            Event::WorkflowLine(written) => {
                self.write_workflow_line(written);
                None
            }
            Event::Decisions(event) => {
                std::sync::Arc::make_mut(&mut self.decisions).apply(event);
                None
            }
            Event::Records(event) => {
                std::sync::Arc::make_mut(&mut self.records).apply(event);
                None
            }
            Event::Projects(event) => {
                self.projects.apply(event);
                if matches!(
                    event,
                    crate::projects::ProjectEvent::Loaded(_)
                        | crate::projects::ProjectEvent::Changed(_)
                ) {
                    let book = &self.projects.book;
                    self.project_previews.retain(|thread_id, project_id| {
                        book.get(project_id).is_some_and(crate::projects::Project::is_active)
                            && book.of_chat(thread_id).is_none()
                    });
                }
                None
            }
            Event::Connections(connection_event) => {
                self.connections.apply(connection_event);
                None
            }
            Event::Google(google_event) => {
                self.google.apply(google_event);
                None
            }
            Event::Microsoft(event) => {
                self.microsoft.apply(event);
                None
            }
            Event::NotebookLm(event) => {
                self.notebooklm.apply(event);
                None
            }
            Event::GitHub(github_event) => {
                self.github.apply(github_event);
                None
            }
            Event::Storage(event) => {
                self.storage.apply(event);
                None
            }
            Event::Terminal(terminal_event) => {
                self.terminal.apply(terminal_event);
                // A command belongs to the turn the person started with their latest
                // message, so the chat shows it there and not below newer replies.
                if let crate::terminal::TerminalEvent::Call(call) = terminal_event
                    && call.session_id == self.session_id
                    && let Some(asked) = self
                        .messages
                        .iter()
                        .rev()
                        .find(|message| message.role == crate::agui::MessageRole::User)
                {
                    self.terminal.anchor(&call.call_id, &asked.id);
                }
                None
            }
            Event::Mcp(mcp_event) => {
                crate::mcp::record_tool_result(self, mcp_event);
                None
            }
            Event::AgUi { session_id, event } => self.apply_agui(session_id, event),
            Event::AgentResponseStarted { session_id, .. }
            | Event::AgentReconnecting { session_id }
            | Event::AgentChunk { session_id, .. }
            | Event::AgentThinkingChunk { session_id, .. }
            | Event::AgUiSurface { session_id, .. }
            | Event::AgentCompleted { session_id }
            | Event::AgentError { session_id, .. }
                if session_id != &self.session_id =>
            {
                None
            }
            Event::AgentReconnecting { .. } => {
                // An empty response placeholder says nothing about whether the
                // first connection worked. Only count progress since this prompt.
                self.is_reconnecting = self.is_generating && self.messages.iter().rev()
                    .take_while(|message| message.role != crate::MessageRole::User)
                    .any(|message| {
                        !message.text.is_empty() || !message.thinking.is_empty()
                            || !message.widgets.is_empty()
                    });
                None
            }
            Event::AgentResponseStarted { model, .. } => {
                // A reply nobody typed for (a scheduled task) is running too.
                // Without this its chat, when not on screen, dropped the text of
                // every chunk and kept only an empty reply.
                self.is_generating = true;
                self.append_or_extend_assistant("");
                if let Some(message) = self.messages.last_mut() {
                    message.model.get_or_insert_with(|| model.clone());
                }
                self.sync_active_thread();
                None
            }
            // Chunks only touch the live transcript. Copying it into the history
            // thread on every token made a long answer quadratic; the thread is
            // synced when the response starts, finishes, fails or is stopped.
            Event::AgentChunk { text, .. } => {
                if self.stopped_replies.contains(&self.session_id) {
                    return None;
                }
                // Words written before and after a step arrive as one stream, and would
                // otherwise run together as "board.Let me check".
                let joined = std::mem::take(&mut self.step_since_text)
                    && !text.starts_with(char::is_whitespace)
                    && self
                        .last_reply()
                        .is_some_and(|last| last.text.ends_with(|c: char| !c.is_whitespace()));
                if joined {
                    self.append_or_extend_assistant(&format!("\n\n{text}"));
                } else {
                    self.append_or_extend_assistant(text);
                }
                None
            }
            Event::AgentThinkingChunk {
                text, elapsed_ms, ..
            } => {
                self.append_or_extend_assistant("");
                if let Some(message) = self.messages.last_mut() {
                    message.thinking.push_str(text);
                    message.thinking_ms = Some(*elapsed_ms);
                }
                None
            }
            Event::AgUiSurface { widget, .. } => {
                self.attach_agui_widget(widget.clone());
                self.sync_active_thread();
                None
            }
            Event::AgentCompleted { .. } => {
                self.is_generating = false;
                self.sync_active_thread();
                self.dequeue_next_prompt()
            }
            Event::AgentError { message, .. } => {
                self.is_generating = false;
                stop_unfinished_boards(&mut self.messages);
                self.append_note(message);
                self.sync_active_thread();
                self.dequeue_next_prompt()
            }
        }
    }

    /// Folds one AG-UI run event into the conversation it belongs to. Events for
    /// another conversation still finish its run, so its composer is not stuck.
    fn apply_agui(&mut self, session_id: &str, event: &crate::agui::AgUiEvent) -> Option<String> {
        use crate::agui::AgUiEvent;
        if session_id != self.session_id {
            // A run that failed while another conversation was open must not
            // leave its board reading "in progress" when that one is reopened.
            if matches!(event, AgUiEvent::RunError { .. })
                && let Some(thread) = self.threads.iter_mut().find(|t| t.id == session_id)
            {
                stop_unfinished_boards(&mut thread.messages);
            }
            return None;
        }
        match event {
            AgUiEvent::RunStarted { .. } => {
                self.is_generating = true;
                None
            }
            AgUiEvent::ActivitySnapshot {
                message_id,
                activity,
            } => {
                let (widget, author) = match activity {
                    crate::agui::LiveActivity::CodeWriting {
                        language,
                        content,
                        artifact_id,
                    } => (
                        AgUiWidget::CodeWriting {
                            language: language.clone(),
                            content: content.clone(),
                            artifact_id: artifact_id.clone(),
                        },
                        "Code",
                    ),
                    crate::agui::LiveActivity::Team(team) => {
                        (AgUiWidget::TeamActivity(team.clone()), "Team")
                    }
                    crate::agui::LiveActivity::Research(board) => {
                        (AgUiWidget::ResearchBoard(board.clone()), "Research")
                    }
                    crate::agui::LiveActivity::Work(work) => {
                        if !self.stopped_replies.contains(&self.session_id) {
                            self.set_work_log(work.clone());
                            // Kept step by step: when Sovra is closed in the middle of a
                            // reply, the person can see what was done.
                            self.sync_active_thread();
                        }
                        return None;
                    }
                };
                if let Some(message) = self.messages.iter_mut().find(|m| m.id == *message_id) {
                    message.widgets = vec![widget];
                } else {
                    let mut message =
                        ChatMessage::assistant(message_id.clone(), "", "Just now", vec![widget]);
                    author.clone_into(&mut message.author);
                    if matches!(activity, crate::LiveActivity::CodeWriting { .. })
                        && self
                            .last_reply()
                            .is_some_and(|last| last.timestamp == "Just now")
                    {
                        self.messages.insert(self.messages.len() - 1, message);
                    } else {
                        self.messages.push(message);
                    }
                }
                None
            }
            AgUiEvent::SubagentStarted {
                subagent_run_id,
                speaker,
                ..
            } => {
                self.team_subagents
                    .insert(subagent_run_id.clone(), speaker.clone());
                None
            }
            AgUiEvent::TextMessageStart {
                message_id,
                subagent_run_id,
            } => {
                if self.messages.iter().any(|m| m.id == *message_id) {
                    return None;
                }
                let speaker = subagent_run_id
                    .as_ref()
                    .and_then(|id| self.team_subagents.get(id))
                    .cloned();
                let mut message =
                    ChatMessage::assistant(message_id.clone(), "", "Just now", Vec::new());
                if let Some(speaker) = speaker {
                    message.author.clone_from(&speaker.name);
                    message.speaker = Some(speaker);
                }
                self.messages.push(message);
                None
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                if let Some(message) = self.messages.iter_mut().rev().find(|m| m.id == *message_id)
                {
                    message.text.push_str(delta);
                }
                None
            }
            AgUiEvent::TextMessageEnd { message_id } => {
                // A member that streamed nothing (a pass) leaves no empty bubble.
                self.messages.retain(|m| {
                    m.id != *message_id || !m.text.trim().is_empty() || !m.widgets.is_empty()
                });
                self.sync_active_thread();
                None
            }
            AgUiEvent::SubagentFinished { .. } => None,
            AgUiEvent::RunFinished { .. } => {
                self.is_generating = false;
                self.team_subagents.clear();
                self.sync_active_thread();
                self.dequeue_next_prompt()
            }
            AgUiEvent::RunError { message } => {
                self.is_generating = false;
                self.team_subagents.clear();
                stop_unfinished_boards(&mut self.messages);
                let id = self.fresh_message_id("assistant");
                self.messages.push(ChatMessage::assistant(
                    id,
                    unfinished::note(message),
                    "Just now",
                    Vec::new(),
                ));
                self.sync_active_thread();
                self.dequeue_next_prompt()
            }
        }
    }

    /// Whether `prompt` goes to the helpers in this chat.
    ///
    /// A group or one-helper chat always does. An ordinary chat does only for
    /// `/team` or an `@handle`. A plain name stays with Sovra.
    pub fn team_prompt<'a>(&self, prompt: &'a str) -> Option<&'a str> {
        if let Some(rest) = crate::teams::strip_team_command(prompt) {
            return Some(rest);
        }
        (self.room.is_team_chat() || crate::teams::mentions_member(prompt, &self.team.members))
            .then_some(prompt)
    }

    /// Earlier visible conversation; the current request travels separately.
    pub fn team_history(&self) -> Vec<crate::teams::TranscriptLine> {
        let context = crate::ConversationContext::before_current_turn(&self.messages);
        context.team_history()
    }

    /// A reply that came from a connected service. The speaker line names that service.
    pub(crate) fn push_service_reply(
        &mut self,
        service_name: &str,
        text: &str,
        widget: Option<AgUiWidget>,
    ) {
        let id = self.fresh_message_id("assistant");
        let mut message =
            ChatMessage::assistant(id, text, "Just now", widget.into_iter().collect());
        service_name.clone_into(&mut message.author);
        message.speaker = Some(crate::agui::Speaker {
            member_id: format!("service:{service_name}"),
            name: service_name.to_owned(),
            icon: "🔗".into(),
            role: "Connected service".into(),
        });
        self.messages.push(message);
        self.sync_active_thread();
    }

    /// Message ids key per-message UI state, so they must be unique within the
    /// conversation. The counter restarts every launch while restored messages keep
    /// their old ids, so skip any id that is already taken.
    fn fresh_message_id(&mut self, role: &str) -> String {
        let kind = format!("msg-{role}-");
        let ids = self.messages.iter().map(|message| message.id.as_str());
        self.next_msg_seq = next_free(&kind, self.next_msg_seq, ids);
        format!("{kind}{}", self.next_msg_seq)
    }

    /// The reply that new words belong to, once it has begun.
    fn open_reply(&mut self) -> Option<&mut ChatMessage> {
        self.last_reply_mut().filter(|last| {
            last.timestamp == "Just now"
                && !last
                    .widgets
                    .iter()
                    .any(|widget| matches!(widget, AgUiWidget::CodeWriting { .. }))
        })
    }

    fn append_or_extend_assistant(&mut self, chunk: &str) {
        if let Some(reply) = self.open_reply() {
            reply.text.push_str(chunk);
            return;
        }
        let id = self.fresh_message_id("assistant");
        self.messages
            .push(ChatMessage::assistant(id, chunk, "Just now", Vec::new()));
    }

    /// The agent loop's live log belongs to the reply it is producing: it sits on
    /// the current assistant message (above its answer) and is replaced in place by
    /// each snapshot, so the answer streams into the same bubble underneath it.
    fn set_work_log(&mut self, work: crate::work::WorkActivity) {
        let steps =
            |work: &crate::work::WorkActivity| work.steps.len() + work.hidden_steps as usize;
        let before = self
            .last_reply()
            .and_then(|last| {
                last.widgets.iter().find_map(|widget| match widget {
                    AgUiWidget::WorkLog(work) => Some(steps(work)),
                    _ => None,
                })
            })
            .unwrap_or(0);
        // Only a new step ends a paragraph; a snapshot can arrive mid-sentence.
        if steps(&work) > before {
            self.step_since_text = true;
        }
        let widget = AgUiWidget::WorkLog(work);
        if let Some(last) = self.last_reply_mut()
            && last.timestamp == "Just now"
            && last.speaker.is_none()
            && !last
                .widgets
                .iter()
                .any(|widget| matches!(widget, AgUiWidget::CodeWriting { .. }))
        {
            if let Some(existing) = last
                .widgets
                .iter_mut()
                .find(|existing| matches!(existing, AgUiWidget::WorkLog(_)))
            {
                *existing = widget;
            } else {
                last.widgets.insert(0, widget);
            }
            return;
        }
        let id = self.fresh_message_id("assistant");
        self.messages.push(ChatMessage::assistant(
            id,
            String::new(),
            "Just now",
            vec![widget],
        ));
    }

    /// Takes in where a plan for a new workflow stands: its card in this chat
    /// is kept true, so the saved chat says it too. When the person has just
    /// approved the plan, gives back the message that sends the helper on, in
    /// the person's name, like any message of theirs: it waits its turn behind
    /// an answer that is still being written, and for an AI when none is ready.
    fn settle_plan(&mut self, event: &crate::workflow_builder::PlanEvent) -> Option<String> {
        let approved = self.workflow_plans.apply(event);
        let has_a_plan = |message: &ChatMessage| {
            let mut widgets = message.widgets.iter();
            widgets.any(|widget| matches!(widget, AgUiWidget::WorkflowPlan(_)))
        };
        // Only those are written to. The rest stays shared with the copies of this chat.
        for message in self.messages.iter_mut().filter(|one| has_a_plan(one)) {
            for widget in &mut message.widgets {
                if let AgUiWidget::WorkflowPlan(card) = widget {
                    card.settle(event);
                }
            }
        }
        self.sync_active_thread();
        if !approved {
            return None;
        }
        // The plan is Sovra's own helper's to build, whoever answers in this
        // chat by now.
        self.set_room(crate::teams::TeamRoom::ordinary());
        self.submit_prompt(crate::workflow_builder::BUILD_IT)
    }

    /// Whether what is written in the open chat is about a workflow: it is a
    /// workflow's own chat, one is marked as what it is about, or a plan for one is
    /// open in it or still to come.
    pub fn talks_about_a_workflow(&self) -> bool {
        crate::workflow_chat::is_workflow_chat(&self.session_id)
            || self.marked_workflow().is_some()
            || self.workflow_plans.open_in(&self.session_id)
            || crate::workflow_builder::still_planning(&self.messages).is_some()
    }

    fn attach_agui_widget(&mut self, mut widget: AgUiWidget) {
        // What happened to a plan can be told before its card arrives.
        if let AgUiWidget::WorkflowPlan(card) = &mut widget
            && let Some(standing) = self.workflow_plans.standing(&card.plan)
        {
            card.standing.clone_from(standing);
        }
        if let Some(last) = self.last_reply_mut()
            && !last
                .widgets
                .iter()
                .any(|widget| matches!(widget, AgUiWidget::CodeWriting { .. }))
        {
            // A newer reading of the same pool card replaces the one on this reply.
            let replaced = if let AgUiWidget::Pool(incoming) = &widget {
                last.widgets.iter().position(|existing| {
                    matches!(existing, AgUiWidget::Pool(current) if current.same_kind(incoming))
                })
            } else {
                None
            };
            if let Some(position) = replaced {
                last.widgets[position] = widget;
                return;
            }
            if let AgUiWidget::Components { surface_id, version, .. } = &widget
                && let Some(existing) = last.widgets.iter_mut().find(|existing| {
                    matches!(existing, AgUiWidget::Components { surface_id: id, .. } if id == surface_id)
                })
            {
                if let AgUiWidget::Components { version: previous, .. } = existing
                    && version >= previous
                {
                    *existing = widget;
                }
                return;
            }
            last.widgets.push(widget);
        } else {
            let id = self.fresh_message_id("assistant");
            self.messages.push(ChatMessage::assistant(
                id,
                String::new(),
                "Just now",
                vec![widget],
            ));
        }
    }

    /// Once setup completes, resends the message that was waiting for it in the
    /// same conversation and clears the setup card that asked for it.
    fn take_prompt_awaiting_setup(&mut self) -> Option<String> {
        if !self.has_active_llm || self.is_generating {
            return None;
        }
        // Left in place when it belongs to another conversation, so it is
        // still sent when that conversation is next asked.
        let (_, prompt) = self
            .prompt_awaiting_setup
            .take_if(|(session_id, _)| *session_id == self.session_id)?;
        self.clear_setup_card();
        self.is_generating = true;
        self.sync_active_thread();
        Some(prompt)
    }

    /// Takes the card that asked for an AI off the end of the chat, now that
    /// there is one.
    fn clear_setup_card(&mut self) {
        if let Some(last) = self.last_reply_mut() {
            let before = last.widgets.len();
            last.widgets.retain(|widget| {
                !matches!(widget, AgUiWidget::Components { surface_id, .. } | AgUiWidget::SurfaceCard { surface_id, .. }
                    if surface_id == crate::agui::LLM_SETUP_SURFACE_ID)
            });
            if last.widgets.len() < before && last.widgets.is_empty() && last.text.is_empty() {
                self.messages.pop();
            }
        }
    }

    fn dequeue_next_prompt(&mut self) -> Option<String> {
        let next = loop {
            if self.queued_prompts.is_empty() {
                return None;
            }
            let next = self.queued_prompts.remove(0);
            if !self.answers_a_yes(&next) {
                break next;
            }
        };
        self.append_user_turn(&next);
        // A task's prompt that waited for this chat is a run from now on.
        if let Some(index) = self
            .queued_schedule_runs
            .iter()
            .position(|queued| queued.session_id == self.session_id && queued.prompt == next)
        {
            let queued = self.queued_schedule_runs.remove(index);
            let still_there = self
                .schedules
                .iter()
                .any(|item| item.id == queued.schedule_id);
            if still_there && !self.schedule_is_running(&queued.schedule_id) {
                self.record_chat_run(&queued.schedule_id);
                self.started_schedule_runs
                    .push((queued.schedule_id, queued.session_id));
            }
        }
        Some(next)
    }
}

/// The first number after `last` that none of `ids` has behind `kind`. The ids are gone
/// through once: a long chat that was read back has a thousand of the first numbers taken.
fn next_free<'a>(kind: &str, last: u64, ids: impl Iterator<Item = &'a str>) -> u64 {
    let taken: std::collections::BTreeSet<u64> = ids
        .filter_map(|id| id.strip_prefix(kind)?.parse().ok())
        .filter(|number| *number > last)
        .collect();
    let mut free = last + 1;
    for number in taken {
        if number != free {
            break;
        }
        free += 1;
    }
    free
}

/// Whether this is a record of steps, team or research board that is not finished.
fn still_goes_on(widget: &AgUiWidget) -> bool {
    match widget {
        AgUiWidget::WorkLog(work) => !work.finished,
        AgUiWidget::TeamActivity(team) => !team.finished,
        AgUiWidget::ResearchBoard(board) => !board.finished,
        _ => false,
    }
}

/// Closes every record of steps, team or research board still marked as
/// running. A run that failed or was stopped sends no final one, and one left
/// open would read "in progress" for good and dock over later answers.
fn stop_unfinished_boards(messages: &mut Vec<ChatMessage>) {
    const STOPPED: &str = "Stopped";
    // The text stream can end before its TEXT_MESSAGE_END arrives.
    messages.retain(|message| {
        message.speaker.is_none() || !message.text.trim().is_empty() || !message.widgets.is_empty()
    });
    // Only those are written to. The rest stays shared with the copies of this chat.
    for message in messages
        .iter_mut()
        .filter(|message| message.widgets.iter().any(still_goes_on))
    {
        for widget in &mut message.widgets {
            match widget {
                AgUiWidget::TeamActivity(activity) if !activity.finished => {
                    activity.stop(STOPPED);
                }
                AgUiWidget::ResearchBoard(board) if !board.finished => board.finish(STOPPED),
                AgUiWidget::WorkLog(work) if !work.finished => work.cut_off(),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: a pool check's command card showed below the reply that reported
    /// on it, and an earlier turn's card below a later reply.
    #[test]
    fn a_command_card_stays_in_the_turn_that_ran_it() {
        use crate::terminal::{
            ApprovalPrompt, CallStatus, Permission, TerminalCall, TerminalEvent,
        };
        let mut state = WorkspaceState::new(0);
        let session = state.session_id.clone();
        let call = |id: &str, session: &str, status| {
            Event::Terminal(TerminalEvent::Call(TerminalCall {
                call_id: id.into(),
                session_id: session.into(),
                command: "dist-alloc nodes".into(),
                description: "Check the pool".into(),
                working_dir: "/home".into(),
                status,
                permission: Permission::Pending,
                prompt: ApprovalPrompt::default(),
            }))
        };
        let anchor = |state: &WorkspaceState, id: &str| {
            state
                .terminal
                .call(id)
                .and_then(|view| view.after_message.clone())
        };
        state
            .messages
            .push(ChatMessage::user("ask-1", "How is my pool?", "now"));
        state
            .messages
            .push(ChatMessage::assistant("reply-1", "", "now", Vec::new()));
        state.apply_event(&call("first", &session, CallStatus::AwaitingApproval));
        assert_eq!(anchor(&state, "first").as_deref(), Some("ask-1"));

        state
            .messages
            .push(ChatMessage::user("ask-2", "And now?", "now"));
        state.apply_event(&call("first", &session, CallStatus::Running));
        assert_eq!(
            anchor(&state, "first").as_deref(),
            Some("ask-1"),
            "a later update never moves the card to a newer turn"
        );
        state.apply_event(&call("second", &session, CallStatus::Running));
        assert_eq!(anchor(&state, "second").as_deref(), Some("ask-2"));

        state.apply_event(&call("elsewhere", "another-chat", CallStatus::Running));
        assert_eq!(
            anchor(&state, "elsewhere"),
            None,
            "a card from a chat that is not open is not tied to this chat's messages"
        );
    }

    #[test]
    fn a_failed_or_stopped_run_closes_its_board() {
        let members = crate::teams::default_team();
        let speaker = members[1].id.clone();
        let live = |message: &str| crate::AgUiEvent::ActivitySnapshot {
            message_id: message.into(),
            activity: crate::LiveActivity::Team(crate::teams::TeamActivity::new(
                1,
                &members,
                std::slice::from_ref(&speaker),
            )),
        };
        let unfinished = |messages: &[ChatMessage]| {
            messages
                .iter()
                .flat_map(|message| &message.widgets)
                .filter(|widget| match widget {
                    AgUiWidget::TeamActivity(activity) => !activity.finished,
                    AgUiWidget::ResearchBoard(board) => !board.finished,
                    _ => false,
                })
                .count()
        };

        // A run that reports an error.
        let mut state = WorkspaceState::new(0);
        let session = state.session_id.clone();
        assert!(state.submit_prompt("/team plan the launch").is_some());
        state.apply_event(&Event::AgUi {
            session_id: session.clone(),
            event: live("board"),
        });
        assert_eq!(unfinished(&state.messages), 1);
        let helper = &members[1];
        for event in [
            crate::AgUiEvent::SubagentStarted {
                subagent_run_id: "helper-run".into(),
                name: helper.id.clone(),
                description: helper.role.clone(),
                speaker: crate::Speaker {
                    member_id: helper.id.clone(),
                    name: helper.name.clone(),
                    icon: helper.icon.clone(),
                    role: helper.role.clone(),
                },
            },
            crate::AgUiEvent::TextMessageStart {
                message_id: "helper-reply".into(),
                subagent_run_id: Some("helper-run".into()),
            },
        ] {
            state.apply_event(&Event::AgUi {
                session_id: session.clone(),
                event,
            });
        }
        state.apply_event(&Event::AgUi {
            session_id: session.clone(),
            event: crate::AgUiEvent::RunError {
                message: "Your team couldn't answer.".into(),
            },
        });
        assert!(!state.is_generating);
        assert_eq!(unfinished(&state.messages), 0);
        assert!(
            !state
                .messages
                .iter()
                .any(|message| message.id == "helper-reply")
        );
        assert!(
            state
                .messages
                .last()
                .is_some_and(|message| message.speaker.is_none())
        );
        assert!(
            state
                .messages
                .iter()
                .any(|message| message.widgets.iter().any(|widget| {
                    matches!(widget, AgUiWidget::TeamActivity(team)
                if team.speakers[0].state == crate::teams::SpeakerState::Failed)
                }))
        );
        let stored = &state
            .threads
            .iter()
            .find(|thread| thread.id == session)
            .unwrap()
            .messages;
        assert_eq!(unfinished(stored), 0, "the saved conversation agrees");

        // A run the person stopped, with a research board as well.
        let mut state = WorkspaceState::new(0);
        let session = state.session_id.clone();
        assert!(state.submit_prompt("/team plan the launch").is_some());
        state.apply_event(&Event::AgUi {
            session_id: session.clone(),
            event: live("board"),
        });
        state.apply_event(&Event::AgUi {
            session_id: session,
            event: crate::AgUiEvent::ActivitySnapshot {
                message_id: "research".into(),
                activity: crate::LiveActivity::Research(crate::ResearchBoard::planning("Topic")),
            },
        });
        assert_eq!(unfinished(&state.messages), 2);
        state.interrupt_generation();
        assert_eq!(unfinished(&state.messages), 0);
        assert!(state.messages.iter().any(|message| message.widgets.iter().any(
            |widget| matches!(widget, AgUiWidget::TeamActivity(activity) if activity.status == "Stopped")
        )));
    }

    #[test]
    fn source_activity_does_not_split_or_absorb_the_streamed_reply() {
        for prefix in ["", "Here is your page:\n```html\n"] {
            let mut state = WorkspaceState::new(0);
            let session = state.session_id.clone();
            if !prefix.is_empty() {
                state.apply_event(&Event::AgentChunk {
                    session_id: session.clone(),
                    text: prefix.into(),
                });
            }
            state.apply_event(&Event::AgUi {
                session_id: session.clone(),
                event: crate::AgUiEvent::ActivitySnapshot {
                    message_id: "source".into(),
                    activity: crate::LiveActivity::CodeWriting {
                        language: "html".into(),
                        content: "<h1>Hello</h1>".into(),
                        artifact_id: None,
                    },
                },
            });
            state.apply_event(&Event::AgentChunk {
                session_id: session,
                text: "<h1>Hello</h1>\n```".into(),
            });
            assert_eq!(
                state
                    .messages
                    .iter()
                    .find(|message| message.id == "source")
                    .unwrap()
                    .text,
                ""
            );
            assert_eq!(
                state.messages.last().unwrap().text,
                format!("{prefix}<h1>Hello</h1>\n```")
            );
        }
    }

    #[test]
    fn a_new_workspace_starts_with_no_schedules() {
        let mut state = WorkspaceState::new(0);
        assert_eq!(state.schedules, Vec::new());
        assert_eq!(state.schedule_stats().success_rate_pct, 0);
        assert!(
            state
                .create_schedule(
                    "Weekday briefing",
                    "every weekday at 9",
                    "Give me a short briefing of what's on today"
                )
                .is_some()
        );
        assert_eq!(state.schedules.len(), 1);
        assert_eq!(state.schedules[0].name, "Weekday briefing");
        assert_eq!(state.schedule_stats().active_schedules, 1);
    }

    #[test]
    fn background_replies_and_queued_prompts_stay_with_their_original_conversation() {
        let mut state = WorkspaceState::new_at(9, Timestamp(100));
        let first = state.session_id.clone();
        state.submit_prompt("First conversation");
        state.apply_event(&Event::AgentChunk {
            session_id: first.clone(),
            text: "First half, ".into(),
        });
        state.submit_prompt("Follow up in the first conversation");
        let second = state.start_new_chat().id;
        state.submit_prompt("Second conversation");
        let visible = state.messages.clone();
        state.observe_time(Timestamp(200));
        state.apply_event(&Event::AgentChunk {
            session_id: first.clone(),
            text: "second half.".into(),
        });
        let next = state.apply_event(&Event::AgentCompleted {
            session_id: first.clone(),
        });
        assert_eq!(state.session_id, second);
        assert_eq!(state.messages, visible);
        assert!(
            state.is_generating,
            "another chat's completion cannot stop this one"
        );
        let stored = state
            .threads
            .iter()
            .find(|thread| thread.id == first)
            .unwrap();
        assert!(
            stored
                .messages
                .iter()
                .any(|message| message.text == "First half, second half.")
        );
        let Some(crate::Command::RunPrompt {
            session_id,
            prompt,
            context: Some(context),
        }) = next
        else {
            panic!("the original chat's queued prompt must not be lost");
        };
        assert_eq!(session_id, first);
        assert_eq!(prompt, "Follow up in the first conversation");
        assert!(
            context
                .messages()
                .iter()
                .any(|message| message.text() == "First half, second half.")
        );
        assert!(
            context
                .messages()
                .iter()
                .all(|message| !message.text().contains("Second conversation"))
        );
        assert_eq!(stored.updated_at, Timestamp(200));
        assert!(state.select_thread(&first));
        assert!(
            state.is_generating,
            "the queued follow-up is running in this conversation"
        );
        assert_eq!(
            state.messages.last().unwrap().text,
            "Follow up in the first conversation"
        );
        assert!(state.select_thread(&second));
        assert!(
            state.is_generating,
            "returning to an unfinished conversation restores Stop"
        );
    }

    #[test]
    fn conversation_dates_follow_observed_events_without_rewriting_creation_or_navigation() {
        let mut state = WorkspaceState::new_at(7, Timestamp(100));
        let session = state.session_id.clone();
        assert_eq!(state.active_thread().unwrap().created_at, Timestamp(100));
        state.observe_time(Timestamp(200));
        state.submit_prompt("A fictional conversation.");
        assert_eq!(state.active_thread().unwrap().updated_at, Timestamp(200));
        state.observe_time(Timestamp(300));
        state.apply_event(&Event::AgentChunk {
            session_id: session.clone(),
            text: "A fictional answer.".into(),
        });
        state.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        let completed = state.active_thread().unwrap().clone();
        assert_eq!(completed.created_at, Timestamp(100));
        assert_eq!(completed.updated_at, Timestamp(300));
        state.observe_time(Timestamp(400));
        let draft = state.start_new_chat();
        assert_eq!(draft.created_at, Timestamp(400));
        assert!(state.select_thread(&session));
        assert_eq!(state.active_thread(), Some(&completed));

        // Restored timestamps are evidence too, even if the clock has moved back.
        let mut restored = WorkspaceState::new_at(8, Timestamp(250));
        restored.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![completed],
        });
        assert!(restored.select_thread(&session));
        restored.submit_prompt("A follow-up while the clock is behind.");
        assert_eq!(restored.active_thread().unwrap().updated_at, Timestamp(300));
        restored.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        restored.observe_time(Timestamp(500));
        restored.observe_time(Timestamp(350));
        restored.submit_prompt("A later follow-up.");
        assert_eq!(restored.active_thread().unwrap().created_at, Timestamp(100));
        assert_eq!(restored.active_thread().unwrap().updated_at, Timestamp(500));
        restored.observe_time(Timestamp(600));
        assert!(restored.delete_thread(&session));
        assert_eq!(
            restored
                .threads
                .iter()
                .find(|thread| thread.id == session)
                .unwrap()
                .deleted_at,
            Some(Timestamp(600))
        );
    }

    #[test]
    fn response_model_is_pinned_to_each_reply_and_saved_with_history() {
        let mut state = WorkspaceState::new(0);
        let session_id = state.session_id.clone();
        let first = crate::ResponseModel {
            route: None,
            model_id: "provider/first".into(),
            name: "First model".into(),
            provider: "OpenRouter".into(),
        };
        let second = crate::ResponseModel {
            route: None,
            model_id: "local/second".into(),
            name: "Second model".into(),
            provider: "Local server".into(),
        };
        for model in [&first, &second] {
            state.submit_prompt("Hello");
            state.apply_event(&Event::AgentResponseStarted {
                session_id: "another-chat".into(),
                model: model.clone(),
            });
            assert_eq!(
                state.messages.last().unwrap().role,
                crate::MessageRole::User
            );
            state.apply_event(&Event::AgentResponseStarted {
                session_id: session_id.clone(),
                model: model.clone(),
            });
            state.apply_event(&Event::AgentChunk {
                session_id: session_id.clone(),
                text: "Hello back".into(),
            });
            state.apply_event(&Event::AgentCompleted {
                session_id: session_id.clone(),
            });
        }
        assert_eq!(state.messages[1].model.as_ref(), Some(&first));
        assert_eq!(state.messages[3].model.as_ref(), Some(&second));
        assert_eq!(state.active_thread().unwrap().messages, state.messages);
        state.start_new_chat();
        assert!(state.select_thread(&session_id));
        assert_eq!(state.messages[1].model.as_ref(), Some(&first));
        assert_eq!(state.messages[3].model.as_ref(), Some(&second));
    }

    #[test]
    fn reasoning_folds_into_the_reply_and_history_syncs_once_per_turn() {
        let mut state = WorkspaceState::new(0);
        let session_id = state.session_id.clone();
        state.submit_prompt("Why?");
        for (text, elapsed_ms) in [("Let me ", 400), ("check.", 1_900)] {
            state.apply_event(&Event::AgentThinkingChunk {
                session_id: session_id.clone(),
                text: text.into(),
                elapsed_ms,
            });
        }
        state.apply_event(&Event::AgentThinkingChunk {
            session_id: "another-chat".into(),
            text: "ignored".into(),
            elapsed_ms: 9_000,
        });
        for chunk in ["Because ", "it is."] {
            state.apply_event(&Event::AgentChunk {
                session_id: session_id.clone(),
                text: chunk.into(),
            });
        }
        let reply = state.messages.last().unwrap();
        assert_eq!(reply.thinking, "Let me check.");
        assert_eq!(reply.thinking_ms, Some(1_900));
        assert_eq!(reply.text, "Because it is.");
        // Streaming must not copy the transcript into history on every token.
        assert_eq!(state.active_thread().unwrap().messages.len(), 1);
        state.apply_event(&Event::AgentCompleted { session_id });
        assert_eq!(state.active_thread().unwrap().messages, state.messages);
    }

    /// How many messages of `now` are held a second time, and not together with `before`.
    fn copied(before: &[ChatMessage], now: &[ChatMessage]) -> usize {
        let pairs = before.iter().zip(now);
        now.len() - pairs.filter(|(old, new)| old.is_shared_with(new)).count()
    }

    /// A chat that was read back with `count` messages, on screen.
    fn read_back(count: usize) -> WorkspaceState {
        let mut state = WorkspaceState::new(1);
        let mut thread = ChatThread::new(state.session_id.clone(), Timestamp(1));
        thread.messages = (1..=count)
            .map(|at| {
                let widgets = vec![AgUiWidget::WorkLog(crate::work::WorkActivity {
                    finished: true,
                    ..Default::default()
                })];
                if at % 2 == 1 {
                    ChatMessage::user(format!("msg-user-{at}"), "And then?", "Earlier")
                } else {
                    ChatMessage::assistant(
                        format!("msg-assistant-{at}"),
                        "Then.",
                        "Earlier",
                        widgets,
                    )
                }
            })
            .collect();
        state.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![thread],
        });
        assert_eq!(state.messages.len(), count);
        state
    }

    #[test]
    fn a_reply_copies_no_message_but_itself() {
        let mut state = read_back(100);
        let session_id = state.session_id.clone();
        state.submit_prompt("And the door?");
        let work = |finished| Event::AgUi {
            session_id: session_id.clone(),
            event: crate::AgUiEvent::ActivitySnapshot {
                message_id: "work".into(),
                activity: crate::LiveActivity::Work(crate::work::WorkActivity {
                    finished,
                    ..Default::default()
                }),
            },
        };
        let piece = |text: &str| Event::AgentChunk {
            session_id: session_id.clone(),
            text: text.into(),
        };
        let mut saved = state.active_thread().unwrap().clone();
        for event in [piece("Look"), work(false), piece("ing"), work(false)] {
            state.apply_event(&event);
            let thread = state.active_thread().unwrap();
            assert!(copied(&saved.messages, &state.messages) <= 1, "{event:?}");
            assert!(copied(&thread.messages, &state.messages) <= 1, "{event:?}");
            saved = thread.clone();
        }
        // What was sent away to be saved is as it was then.
        state.apply_event(&piece(" at it."));
        assert_eq!(saved.messages.last().unwrap().text, "Looking");
        // Stop closes the record of this reply, and leaves the ones before it alone.
        state.interrupt_generation();
        assert!(copied(&saved.messages, &state.messages) <= 1);
        assert_eq!(state.messages.last().unwrap().text, "Looking at it.");
        assert_eq!(state.active_thread().unwrap().messages, state.messages);
    }

    #[test]
    fn news_of_a_plan_copies_no_message_without_one() {
        let mut state = read_back(100);
        let saved = state.active_thread().unwrap().messages.clone();
        state.apply_event(&Event::WorkflowPlan(crate::workflow_builder::PlanEvent {
            session_id: state.session_id.clone(),
            plan: crate::workflow_builder::PlanId::new("a"),
            standing: crate::workflow_builder::PlanStanding::Waiting,
            assumptions: None,
        }));
        assert_eq!(copied(&saved, &state.messages), 0);
    }

    #[test]
    fn opening_a_chat_holds_its_messages_once() {
        let mut state = read_back(100);
        let long = state.session_id.clone();
        let listed = state.active_thread().unwrap().messages.clone();
        state.start_new_chat();
        assert!(state.select_thread(&long));
        assert_eq!(copied(&listed, &state.messages), 0);
    }

    #[test]
    fn a_free_number_is_found_in_one_look_at_the_ids() {
        let ids: Vec<String> = (1..=1_000)
            .map(|at| format!("msg-{}-{at}", ["user", "assistant"][at % 2]))
            .chain(["msg-user-1005", "msg-user-", "msg-user-x", "saved"].map(String::from))
            .collect();
        let looked = std::cell::Cell::new(0);
        let seen = || {
            let ids = ids.iter().map(String::as_str);
            ids.inspect(|_| looked.set(looked.get() + 1))
        };
        assert_eq!(next_free("msg-user-", 0, seen()), 1);
        assert_eq!(next_free("msg-user-", 1, seen()), 3);
        assert_eq!(next_free("msg-user-", 999, seen()), 1_001);
        assert_eq!(next_free("msg-user-", 1_004, seen()), 1_006);
        assert_eq!(looked.get(), 4 * ids.len());
        let taken: Vec<String> = (1..=1_000).map(|at| format!("msg-user-{at}")).collect();
        let taken = taken.iter().map(String::as_str);
        assert_eq!(next_free("msg-user-", 0, taken), 1_001);
    }

    #[test]
    fn replies_in_a_restored_conversation_never_reuse_message_ids() {
        // A fresh app session restarts the id counter; restored messages already
        // used low ids, and a reused id made the UI overwrite an old reply's text.
        // Exercise a restored active conversation before receiving more chunks.
        let mut state = WorkspaceState::new(0);
        let session = state.session_id.clone();
        let mut thread = ChatThread::new(session.clone(), Timestamp(1));
        thread
            .messages
            .push(ChatMessage::user("msg-user-1", "Hi", "Earlier"));
        thread.messages.push(ChatMessage::assistant(
            "msg-assistant-2",
            "Old answer",
            "Earlier",
            Vec::new(),
        ));
        state.threads.clear();
        state.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![thread],
        });
        assert_eq!(
            state.messages.len(),
            2,
            "history restores into the startup chat"
        );
        for _ in 0..3 {
            state.submit_prompt("Again");
            state.apply_event(&Event::AgentChunk {
                session_id: session.clone(),
                text: "New answer".into(),
            });
            state.apply_event(&Event::AgentCompleted {
                session_id: session.clone(),
            });
        }
        let mut ids: Vec<_> = state.messages.iter().map(|m| m.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(
            ids.len(),
            state.messages.len(),
            "message ids must be unique"
        );
        assert_eq!(state.messages[1].text, "Old answer");
    }

    #[test]
    fn stopping_mid_answer_keeps_the_partial_reply_in_history() {
        let mut state = WorkspaceState::new(0);
        let session_id = state.session_id.clone();
        state.submit_prompt("Long answer please");
        state.apply_event(&Event::AgentChunk {
            session_id,
            text: "Partial".into(),
        });
        state.interrupt_generation();
        assert_eq!(state.active_thread().unwrap().messages, state.messages);
    }

    #[test]
    fn surface_revisions_update_in_place_and_ignore_other_sessions() {
        let mut state = WorkspaceState::new(0);
        state.submit_prompt("Report");
        let event = |session_id: String, version| Event::AgUiSurface {
            session_id,
            widget: AgUiWidget::Components {
                surface_id: "report".into(),
                version,
                components: vec![crate::UiComponent::Progress {
                    label: "Report".into(),
                    value: 50,
                }],
            },
        };
        state.apply_event(&event("other-session".into(), 1));
        assert_eq!(state.messages.len(), 1);
        state.apply_event(&event(state.session_id.clone(), 1));
        state.apply_event(&event(state.session_id.clone(), 2));
        state.apply_event(&event(state.session_id.clone(), 1));
        assert_eq!(state.messages.len(), 2);
        let widgets = &state.messages[1].widgets;
        assert_eq!(widgets.len(), 1);
        assert!(matches!(
            widgets[0],
            AgUiWidget::Components { version: 2, .. }
        ));
    }

    #[test]
    fn new_workspace_has_no_demo_conversation_or_activity() {
        let state = WorkspaceState::new(0);
        assert_eq!(state.messages, Vec::<ChatMessage>::new());
        assert_eq!(state.queued_prompts, Vec::<String>::new());
        assert!(!state.is_generating);
        assert!(state.last_route_evaluation.is_none());
    }

    #[test]
    fn login_and_logout_switch_routes() {
        let mut state = WorkspaceState::new(0);
        state.logout();
        assert_eq!(state.route, ScreenRoute::Login);
        let session = crate::auth::AuthSession {
            account_id: "acct-1".into(),
            email: "barney@sovra.ai".into(),
            full_name: "Barney the Jedi".into(),
            provider: crate::auth::AuthProvider::Password,
            signed_in_at: Timestamp(1),
        };
        state.apply_auth(&crate::auth::AuthEvent::SignedIn {
            session,
            new_account: false,
        });
        assert_eq!(state.route, ScreenRoute::MainWorkspace);
        assert_eq!(state.user.email, "barney@sovra.ai");
        assert_eq!(state.user.initials, "BJ");
        state.apply_auth(&crate::auth::AuthEvent::SignedOut);
        assert_eq!(state.route, ScreenRoute::Login);
        assert!(!state.auth.is_signed_in());
    }

    #[test]
    fn startup_without_an_auth_report_keeps_the_workspace_route() {
        let mut state = WorkspaceState::new(0);
        assert_eq!(state.route, ScreenRoute::MainWorkspace);
        state.apply_auth(&crate::auth::AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: false,
        });
        assert_eq!(
            state.route,
            ScreenRoute::Login,
            "no saved session gates the app"
        );
    }

    #[test]
    fn queues_prompts_while_generating_and_flushes_on_complete() {
        let mut state = WorkspaceState::new(0);
        let first = state.submit_prompt("First prompt");
        assert_eq!(first.as_deref(), Some("First prompt"));
        assert!(state.is_generating);

        let second = state.submit_prompt("Queued second prompt");
        assert!(second.is_none());
        assert_eq!(state.queued_prompts, vec!["Queued second prompt"]);

        let next = state.apply_event(&Event::AgentCompleted {
            session_id: state.session_id.clone(),
        });
        assert!(
            matches!(next, Some(crate::Command::RunPrompt { prompt, session_id, .. }) if prompt == "Queued second prompt" && session_id == state.session_id)
        );
        assert!(state.is_generating);
        assert_eq!(state.queued_prompts.len(), 0);
    }

    #[test]
    fn stream_chunks_preserve_exact_markdown_and_unicode() {
        let mut state = WorkspaceState::new(0);
        state.submit_prompt("Explain this");
        for text in [
            "## He",
            "ading\n\n**",
            "世界",
            "**\n\n```rust\n",
            "let x = 1;\n",
            "```",
        ] {
            state.apply_event(&Event::AgentChunk {
                session_id: state.session_id.clone(),
                text: text.into(),
            });
        }
        assert_eq!(
            state.messages.last().unwrap().text,
            "## Heading\n\n**世界**\n\n```rust\nlet x = 1;\n```"
        );
    }
    #[test]
    fn stopping_clears_queued_turns_and_keeps_partial_reply() {
        let mut state = WorkspaceState::new(0);
        state.submit_prompt("First");
        state.submit_prompt("Queued");
        state.apply_event(&Event::AgentChunk {
            session_id: state.session_id.clone(),
            text: "Partial reply".into(),
        });
        state.interrupt_generation();
        assert!(!state.is_generating);
        assert_eq!(state.queued_prompts, Vec::<String>::new());
        assert_eq!(state.messages.last().unwrap().text, "Partial reply");
        assert_eq!(
            state.apply_event(&Event::AgentCompleted {
                session_id: state.session_id.clone()
            }),
            None
        );
    }

    #[test]
    fn new_chats_preserve_restored_conversations_after_restart() {
        let mut state = WorkspaceState::new(0);
        state.submit_prompt("A different conversation");
        let mut saved = ChatThread::new("chat-session-2", Timestamp(1));
        saved.messages.push(ChatMessage::user(
            "msg-user-1",
            "My name is Shaun",
            "Earlier",
        ));
        state.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![saved.clone()],
        });
        let fresh = state.start_new_chat();
        assert_ne!(fresh.id, saved.id, "a fresh chat must not reuse a saved id");
        state.submit_prompt("Please remember my preferred answer format");
        assert_eq!(
            state.threads.iter().find(|thread| thread.id == saved.id),
            Some(&saved),
            "sending in the fresh chat must preserve the original transcript"
        );
    }

    #[test]
    fn launch_namespaces_keep_unloaded_and_deleted_conversations_distinct() {
        let mut first = WorkspaceState::new(123);
        let mut original_ids = std::collections::BTreeSet::new();
        for _ in 0..60 {
            original_ids.insert(first.session_id.clone());
            first.submit_prompt("Remember this conversation");
            first.start_new_chat();
        }
        original_ids.insert(first.session_id.clone());
        let mut restarted = WorkspaceState::new(456);
        assert!(!original_ids.contains(&restarted.session_id));
        // A history page is incomplete: hidden/deleted and older chats still own
        // their identities even when the UI never receives them.
        restarted.apply_event(&Event::ChatHistoryLoaded {
            threads: first.threads.iter().take(50).cloned().collect(),
        });
        let original = restarted.session_id.clone();
        assert_eq!(
            restarted.start_new_chat().id,
            original,
            "reuse the empty draft"
        );
        for _ in 0..65 {
            restarted.submit_prompt("A new conversation after restarting");
            let fresh = restarted.start_new_chat();
            assert!(!original_ids.contains(&fresh.id));
        }
        // Removing every active thread creates another draft in this launch's
        // namespace, without reviving a retained deleted thread.
        let ids: Vec<_> = restarted
            .threads
            .iter()
            .map(|thread| thread.id.clone())
            .collect();
        for id in &ids {
            assert!(restarted.delete_thread(id));
        }
        assert!(!ids.contains(&restarted.session_id));
        assert!(!original_ids.contains(&restarted.session_id));
        assert!(restarted.active_thread().unwrap().is_untouched_draft());
    }

    #[test]
    fn deleting_the_last_chat_does_not_reuse_a_retained_deleted_id() {
        let mut state = WorkspaceState::new(0);
        let original = state.session_id.clone();
        let mut deleted = ChatThread::new("chat-session-2", Timestamp(1));
        deleted.deleted_at = Some(Timestamp(2));
        state.threads.push(deleted.clone());
        assert!(state.delete_thread(&original));
        assert_ne!(state.session_id, original);
        assert_ne!(state.session_id, deleted.id);
        assert!(state.active_thread().unwrap().is_untouched_draft());
    }

    /// Regression: "Run in chat" on a task that was already running started a
    /// second run with no record, and a busy chat left a run that never ended.
    #[test]
    fn run_in_chat_records_a_run_only_when_its_prompt_goes_out() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let item = state
            .create_schedule("Brief", "every day at 9", "Give me a briefing")
            .expect("a plain daily task is accepted");
        let session = state.session_id.clone();
        state.submit_prompt("Something else first");
        assert_eq!(state.trigger_schedule(&item.id), None, "the chat is busy");
        assert_eq!(state.schedule_runs, []);
        assert_eq!(state.queued_prompts.len(), 1);
        assert!(
            state.schedule_is_running(&item.id),
            "it is waiting its turn"
        );
        assert_eq!(
            state.trigger_schedule(&item.id),
            None,
            "a second press does not queue the task twice"
        );
        assert_eq!(state.queued_prompts.len(), 1);
        // Stop throws the waiting prompt away, and the run with it.
        state.interrupt_generation();
        assert!(!state.schedule_is_running(&item.id));
        assert_eq!(state.take_started_schedule_runs(), []);

        // Busy again: this time the answer finishes and the waiting task runs.
        state.submit_prompt("Something else again");
        assert_eq!(state.trigger_schedule(&item.id), None, "the chat is busy");
        let next = state.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        assert!(
            matches!(&next, Some(crate::Command::RunPrompt { prompt, .. })
                if prompt == "[Schedule: Brief] Give me a briefing"),
            "{next:?}"
        );
        assert_eq!(state.schedule_runs.len(), 1, "the queued run has a record");
        assert_eq!(state.schedule_runs[0].session_id, session);
        assert_eq!(
            state.take_started_schedule_runs(),
            [(item.id.clone(), session.clone())]
        );
        assert_eq!(state.take_started_schedule_runs(), []);
        assert_eq!(state.trigger_schedule(&item.id), None, "already running");
        state.schedule_runs.clear();
        state.interrupt_generation();

        let sent = state.trigger_schedule(&item.id).expect("the chat is free");
        assert_eq!(sent, "[Schedule: Brief] Give me a briefing");
        assert_eq!(state.schedule_runs.len(), 1);
        assert_eq!(state.schedule_runs[0].session_id, session);
        let turns = state.messages.len();
        assert_eq!(state.trigger_schedule(&item.id), None, "already running");
        assert_eq!(state.schedule_runs.len(), 1);
        assert_eq!(state.messages.len(), turns);
        assert_eq!(state.queued_prompts, [] as [String; 0]);
        assert_eq!(state.schedule_stats().total_schedules, 1);
    }

    #[test]
    fn manages_multiple_chat_threads_and_scheduled_runs() {
        let mut state = WorkspaceState::new(0);
        let first_id = state.session_id.clone();
        state.submit_prompt("Analyze Nvidia Q3 earnings");
        state.apply_event(&Event::AgentChunk {
            session_id: first_id.clone(),
            text: "Nvidia revenue grew strongly.".into(),
        });
        state.apply_event(&Event::AgentCompleted {
            session_id: first_id.clone(),
        });
        assert_eq!(
            state.active_thread().unwrap().title,
            "Analyze Nvidia Q3 earnings"
        );
        assert_eq!(
            state.active_thread().unwrap().last_message_preview,
            "Nvidia revenue grew strongly."
        );

        let second = state.start_new_chat();
        assert_ne!(second.id, first_id);
        assert_eq!(state.messages, Vec::<ChatMessage>::new());
        state.submit_prompt("Refactor the SurrealDB adapter");
        assert_eq!(
            state.active_thread().unwrap().title,
            "Refactor the SurrealDB adapter"
        );

        assert!(state.select_thread(&first_id));
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[0].text, "Analyze Nvidia Q3 earnings");

        let pinned = state.toggle_thread_pin(&first_id).unwrap();
        assert!(pinned.pinned);

        let renamed = state
            .rename_thread(&first_id, "NVDA Earnings Deep Dive")
            .unwrap();
        assert_eq!(renamed.title, "NVDA Earnings Deep Dive");

        assert!(state.delete_thread(&first_id));
        assert_eq!(state.session_id, second.id);
    }

    #[test]
    fn tour_visits_every_step_in_order_and_completes() {
        let mut state = WorkspaceState::new(0);
        assert_eq!(state.tour_step, None);
        assert!(!state.onboarding_completed);

        assert_eq!(state.start_tour(), TourStep::Welcome);
        assert_eq!(state.active_tab, NavTab::Chat);
        assert_eq!(state.next_tour_step(), Some(TourStep::ConnectAi));
        assert_eq!(state.active_tab, NavTab::Models);
        assert_eq!(state.prev_tour_step(), Some(TourStep::Welcome));
        assert_eq!(state.active_tab, NavTab::Chat);

        let mut seen = vec![TourStep::Welcome];
        while let Some(step) = state.next_tour_step() {
            assert_eq!(state.active_tab, step.target_tab());
            assert_eq!(step.step_number(), seen.len() + 1);
            assert_eq!(step.previous(), seen.last().copied());
            seen.push(step);
        }
        assert_eq!(seen, TourStep::ALL);
        assert_eq!(state.tour_step, None);
        assert!(state.onboarding_completed);
        assert_eq!(state.active_tab, NavTab::Chat);
    }

    #[test]
    fn tour_explains_every_main_page_in_plain_words() {
        // Each page a newcomer can open from the menu gets its own stop.
        for tab in NavTab::ALL {
            assert!(
                TourStep::ALL.iter().any(|step| step.target_tab() == tab),
                "the tour never shows {tab:?}"
            );
        }
        for step in TourStep::ALL {
            let words = format!("{} {}", step.title(), step.explanation());
            let used: Vec<&str> = words
                .split(|c: char| !c.is_alphanumeric() && c != '-')
                .collect();
            for jargon in [
                "LLM",
                "API",
                "model",
                "agent",
                "persona",
                "token",
                "bi-temporal",
            ] {
                assert!(
                    !used.iter().any(|word| word.eq_ignore_ascii_case(jargon)),
                    "{step:?} uses the word {jargon:?}: {words}"
                );
            }
        }
        let connect = TourStep::ConnectAi.explanation();
        assert!(connect.contains("OpenRouter") && connect.contains("Ollama"));
    }

    #[test]
    fn workflows_is_a_page_after_schedules_with_its_own_tour_stop() {
        // Appended: the pages that were there keep their numbers, which the
        // sidebar uses in its element ids.
        assert_eq!(NavTab::Projects as usize, 13);
        assert_eq!(NavTab::Workflows as usize, 14);
        let place = |tab| NavTab::ALL.iter().position(|each| *each == tab);
        assert_eq!(
            place(NavTab::Workflows),
            place(NavTab::Schedules).map(|at| at + 1)
        );
        assert_eq!(NavTab::Workflows.label(), "Workflows");
        let english = crate::models::UiLanguage::english();
        assert_eq!(NavTab::Workflows.label_in(&english), "Workflows");
        assert_eq!(
            crate::models::chrome(&english, NavTab::Workflows.tooltip_key()),
            "Tasks Sovra does the same way every time"
        );
        assert_eq!(
            window_title(
                ScreenRoute::MainWorkspace,
                NavTab::Workflows,
                "Sovra",
                &english,
                0
            ),
            "Workflows — Sovra"
        );

        let step = TourStep::Workflows;
        assert_eq!(step.target_tab(), NavTab::Workflows);
        assert_eq!(step.previous(), Some(TourStep::Schedules));
        assert_eq!(step.next(), Some(TourStep::Code));
        assert_eq!(TourStep::COUNT, 17);
        // The stop says how one is tried and run, and no more that it cannot be.
        assert!(step.explanation().contains("Press Run and it runs"));
        assert!(!step.explanation().contains("cannot"));
        assert!(
            step.try_this()
                .is_some_and(|words| words.contains("Every Monday"))
        );
    }

    fn loaded(onboarding_completed: bool) -> Event {
        Event::Models(crate::models::ModelEvent::Loaded {
            connections: Vec::new(),
            preferences: crate::models::ModelPreferences {
                onboarding_completed,
                ..Default::default()
            },
        })
    }

    fn sign_in(state: &mut WorkspaceState) {
        state.apply_auth(&crate::auth::AuthEvent::SignedIn {
            session: crate::auth::AuthSession {
                account_id: "acct-1".into(),
                email: "new@example.com".into(),
                full_name: "New Person".into(),
                provider: crate::auth::AuthProvider::Password,
                signed_in_at: Timestamp(1),
            },
            new_account: true,
        });
    }

    #[test]
    fn the_tour_starts_by_itself_once_for_a_newcomer() {
        let mut state = WorkspaceState::new(0);
        sign_in(&mut state);
        state.apply_event(&loaded(false));
        assert_eq!(state.tour_step, Some(TourStep::Welcome));

        // Ending it early is remembered; reloading settings does not reopen it.
        state.end_tour();
        state.apply_event(&loaded(false));
        assert_eq!(state.tour_step, None);

        // Someone who already finished it is never interrupted.
        let mut returning = WorkspaceState::new(0);
        sign_in(&mut returning);
        returning.apply_event(&loaded(true));
        assert_eq!(returning.tour_step, None);
    }

    #[test]
    fn the_tour_waits_for_sign_in_and_the_opening_page() {
        // Settings can load before the account does: the tour waits for the account.
        let mut state = WorkspaceState::new(0);
        state.route = ScreenRoute::Login;
        state.apply_event(&loaded(false));
        assert_eq!(state.tour_step, None, "not over the sign-in screen");
        sign_in(&mut state);
        assert_eq!(state.route, ScreenRoute::MainWorkspace);
        assert_eq!(state.tour_step, Some(TourStep::Welcome));

        let mut busy = WorkspaceState::new(0);
        sign_in(&mut busy);
        busy.select_tab(NavTab::Skills);
        busy.apply_event(&loaded(false));
        assert_eq!(
            busy.tour_step, None,
            "never pulls someone off a page they chose"
        );
        assert_eq!(busy.active_tab, NavTab::Skills);
    }

    #[test]
    fn a_message_sent_before_setup_is_sent_once_a_model_is_chosen() {
        let mut state = WorkspaceState::new(0);
        let mut router =
            crate::models::ModelConnection::new("router", crate::models::ProviderKind::OpenRouter);
        router.has_credential = true;
        state.apply_event(&Event::Models(crate::models::ModelEvent::Loaded {
            connections: vec![router],
            preferences: crate::models::ModelPreferences::default(),
        }));
        assert!(state.submit_prompt("What's the weather?").is_none());
        assert_eq!(state.messages.len(), 2, "the message and a setup card");

        let key = ModelKey {
            connection_id: "router".into(),
            model_id: "chat".into(),
        };
        let preferences = crate::models::ModelPreferences {
            active: Some(key),
            ..crate::models::ModelPreferences::default()
        };
        let resent = state.apply_event(&Event::Models(
            crate::models::ModelEvent::PreferencesChanged(preferences.clone()),
        ));
        assert!(
            matches!(resent, Some(crate::Command::RunPrompt { prompt, session_id, .. }) if prompt == "What's the weather?" && session_id == state.session_id)
        );
        assert!(state.is_generating);
        assert_eq!(state.messages.len(), 1, "the setup card is gone");
        assert!(
            state
                .apply_event(&Event::Models(
                    crate::models::ModelEvent::PreferencesChanged(preferences)
                ))
                .is_none(),
            "it is sent only once"
        );
    }

    /// Regression: a second message typed before setup replaced the first,
    /// which was then never sent.
    #[test]
    fn every_message_typed_before_setup_is_sent_in_order() {
        let mut state = WorkspaceState::new(0);
        let mut router =
            crate::models::ModelConnection::new("router", crate::models::ProviderKind::OpenRouter);
        router.has_credential = true;
        state.apply_event(&Event::Models(crate::models::ModelEvent::Loaded {
            connections: vec![router],
            preferences: crate::models::ModelPreferences::default(),
        }));
        assert!(state.submit_prompt("First question").is_none());
        assert!(state.submit_prompt("Second question").is_none());
        assert_eq!(
            state.messages.len(),
            2,
            "the first message and a setup card"
        );
        assert_eq!(state.queued_prompts, ["Second question"]);

        let preferences = crate::models::ModelPreferences {
            active: Some(ModelKey {
                connection_id: "router".into(),
                model_id: "chat".into(),
            }),
            ..crate::models::ModelPreferences::default()
        };
        let first = state.apply_event(&Event::Models(
            crate::models::ModelEvent::PreferencesChanged(preferences),
        ));
        assert!(
            matches!(first, Some(crate::Command::RunPrompt { prompt, .. }) if prompt == "First question")
        );
        let session_id = state.session_id.clone();
        let second = state.apply_event(&Event::AgentCompleted { session_id });
        assert!(
            matches!(second, Some(crate::Command::RunPrompt { prompt, .. }) if prompt == "Second question")
        );
        assert_eq!(state.queued_prompts, [] as [String; 0]);
    }

    #[test]
    fn a_chosen_model_the_runtime_cannot_run_is_not_ready() {
        let mut state = WorkspaceState::new(0);
        let mut router =
            crate::models::ModelConnection::new("router", crate::models::ProviderKind::OpenRouter);
        router.has_credential = true;
        state.apply_event(&Event::Models(crate::models::ModelEvent::Loaded {
            connections: vec![router],
            preferences: crate::models::ModelPreferences {
                active: Some(ModelKey {
                    connection_id: "router".into(),
                    model_id: "gone".into(),
                }),
                ..crate::models::ModelPreferences::default()
            },
        }));
        assert!(state.has_active_llm);
        state.apply_event(&Event::Models(
            crate::models::ModelEvent::ActiveModelStatus {
                problem: Some("it is no longer offered by this service.".into()),
            },
        ));
        assert!(!state.has_active_llm);
        assert!(matches!(
            state.setup_stage,
            crate::models::SetupStage::NeedsModelSelection { .. }
        ));
        assert!(
            state
                .llm_setup_hint
                .as_deref()
                .is_some_and(|hint| hint.contains("no longer offered"))
        );
        state.apply_event(&Event::Models(
            crate::models::ModelEvent::ActiveModelStatus { problem: None },
        ));
        assert!(state.has_active_llm);
    }

    #[test]
    fn prompt_with_connected_key_only_shows_model_selection_setup_card() {
        let mut state = WorkspaceState::new(0);
        let mut router =
            crate::models::ModelConnection::new("router", crate::models::ProviderKind::OpenRouter);
        router.has_credential = true;
        router.key_preview = "sk-or-••••1234".into();
        state.apply_event(&Event::Models(crate::models::ModelEvent::Loaded {
            connections: vec![router],
            preferences: crate::models::ModelPreferences::default(),
        }));
        assert!(state.models_loaded);
        assert!(!state.has_active_llm);
        assert_eq!(
            state.setup_stage,
            crate::models::SetupStage::NeedsModelSelection {
                connected_service: "OpenRouter".into(),
                key_preview: Some("sk-or-••••1234".into()),
            }
        );

        let dispatched = state.submit_prompt("Hello Sovra!");
        assert!(dispatched.is_none());
        let assistant = state.messages.last().unwrap();
        let debug_repr = format!("{:?}", assistant.widgets);
        assert!(
            debug_repr.contains("Step 2 of 2"),
            "must show Step 2 model selection: {debug_repr}"
        );
        assert!(
            debug_repr.contains("setup:recommended-models"),
            "must offer recommended models action: {debug_repr}"
        );
        assert!(
            !debug_repr.contains("setup:openrouter-key"),
            "must NOT ask for OpenRouter key when key is already set: {debug_repr}"
        );
        assert!(
            !debug_repr.contains("setup:ollama"),
            "must NOT show Ollama setup when key is already set: {debug_repr}"
        );
    }

    #[test]
    fn window_title_names_the_page_before_the_product() {
        assert_eq!(
            window_title(
                ScreenRoute::MainWorkspace,
                NavTab::Knowledge,
                "Sovra",
                &crate::models::UiLanguage::english(),
                0,
            ),
            "Knowledge — Sovra"
        );
        assert_eq!(
            window_title(
                ScreenRoute::MainWorkspace,
                NavTab::Knowledge,
                "Sovra",
                &crate::models::UiLanguage::arabic(),
                0,
            ),
            "المعرفة — Sovra"
        );
        assert_eq!(
            window_title(
                ScreenRoute::Login,
                NavTab::Knowledge,
                "Sovra",
                &crate::models::UiLanguage::default(),
                0,
            ),
            "Sovra"
        );
    }

    #[test]
    fn window_title_leads_with_how_many_agents_wait_for_the_person() {
        let title = |route, waiting| {
            window_title(
                route,
                NavTab::Chat,
                "Sovra",
                &crate::models::UiLanguage::english(),
                waiting,
            )
        };
        assert_eq!(title(ScreenRoute::MainWorkspace, 1), "(1) Chat — Sovra");
        assert_eq!(title(ScreenRoute::MainWorkspace, 12), "(12) Chat — Sovra");
        assert_eq!(title(ScreenRoute::MainWorkspace, 0), "Chat — Sovra");
        // Nothing about a person's work shows before they are signed in.
        assert_eq!(title(ScreenRoute::Login, 3), "Sovra");
    }

    #[test]
    fn a_team_chat_uses_the_first_message_as_its_title() {
        let mut state = WorkspaceState::new(0);
        let team = state.open_distinct_room(crate::teams::TeamRoom::all_helpers());
        assert_eq!(team.title, "My team");
        assert!(
            state
                .submit_prompt("Plan a neighbourhood book swap")
                .is_some()
        );
        assert_eq!(
            state.active_thread().unwrap().title,
            "Plan a neighbourhood book swap"
        );

        let renamed = state.open_distinct_room(crate::teams::TeamRoom::all_helpers());
        state.rename_thread(&renamed.id, "My team").unwrap();
        assert!(state.submit_prompt("Plan a weekend picnic").is_some());
        assert_eq!(state.active_thread().unwrap().title, "My team");
    }

    #[test]
    fn each_chat_keeps_its_helpers_across_switches_and_reopen() {
        use crate::teams::{TeamEvent, TeamRoom, default_team, route_speakers};

        let mut state = WorkspaceState::new_at(7, Timestamp(1_000));
        state.team.apply(&TeamEvent::Loaded {
            members: default_team(),
        });
        let ordinary = state.session_id.clone();
        state.submit_prompt("Just chatting with Sovra");
        state.observe_time(Timestamp(2_000));
        let sam = state.open_distinct_room(TeamRoom::direct("sam"));
        assert_eq!(sam.title, "Chat with Sam");
        assert_eq!(sam.room, TeamRoom::direct("sam"));
        assert_ne!(sam.id, ordinary);
        state.observe_time(Timestamp(3_000));
        let group = state.open_distinct_room(TeamRoom::group(["priya", "morgan"]));
        assert_eq!(group.title, "Morgan and Priya");
        assert!(!group.room.ask_everyone());
        state.set_ask_everyone(true);
        assert!(state.room.ask_everyone());
        let asked = route_speakers("hello", &state.team.members, &state.room, &[]);
        assert_eq!(asked, ["morgan", "priya", "alex"]);
        state.set_ask_everyone(false);
        assert_eq!(
            route_speakers("hello", &state.team.members, &state.room, &[]),
            ["morgan"]
        );
        assert!(state.select_thread(&sam.id));
        assert_eq!(state.room, TeamRoom::direct("sam"));
        assert!(state.select_thread(&ordinary));
        assert!(state.room.is_ordinary());
        assert!(state.team_prompt("Priya, hello").is_none());
        assert_eq!(state.team_prompt("@priya hello"), Some("@priya hello"));
        assert!(state.select_thread(&group.id));
        assert!(!state.room.ask_everyone());
        state.set_ask_everyone(true);

        let saved = state.threads.clone();
        let mut reopened = WorkspaceState::new_at(8, Timestamp(4_000));
        reopened.apply_event(&Event::ChatHistoryLoaded { threads: saved });
        assert!(reopened.select_thread(&sam.id));
        assert_eq!(reopened.room, TeamRoom::direct("sam"));
        assert!(reopened.select_thread(&group.id));
        assert!(reopened.room.ask_everyone());
        assert_eq!(
            reopened.active_thread().expect("group").title,
            "Morgan and Priya"
        );
        assert!(reopened.select_thread(&ordinary));
        assert!(reopened.room.is_ordinary());
        assert_eq!(
            reopened
                .messages
                .first()
                .map(|message| message.text.as_str()),
            Some("Just chatting with Sovra")
        );
    }

    #[test]
    fn each_helpers_start_opens_another_chat() {
        use crate::teams::{TeamEvent, TeamRoom, default_team};

        let mut state = WorkspaceState::new_at(9, Timestamp(5_000));
        state.team.apply(&TeamEvent::Loaded {
            members: default_team(),
        });
        let ordinary = state.session_id.clone();
        state.submit_prompt("Just chatting with Sovra");
        let original_text: Vec<String> = state
            .messages
            .iter()
            .map(|message| message.text.clone())
            .collect();

        let first = state.open_distinct_room(TeamRoom::all_helpers());
        assert_ne!(first.id, ordinary);
        assert_eq!(first.room, TeamRoom::all_helpers());
        assert!(!first.room.ask_everyone());
        assert!(state.select_thread(&ordinary));
        assert!(state.room.is_ordinary());
        let second = state.open_distinct_room(TeamRoom::all_helpers());
        assert_ne!(second.id, first.id);
        assert_ne!(second.id, ordinary);
        assert_eq!(second.room, TeamRoom::all_helpers());
        assert!(!second.room.ask_everyone());
        assert_thread_text(&state, &ordinary, &original_text);
        assert!(
            state
                .threads
                .iter()
                .find(|thread| thread.id == ordinary)
                .expect("the chat that already had a message")
                .room
                .is_ordinary()
        );

        assert!(state.select_thread(&ordinary));
        let sam_first = state.open_distinct_room(TeamRoom::direct("sam"));
        assert_eq!(sam_first.messages.len(), 0);
        assert_eq!(sam_first.room, TeamRoom::direct("sam"));
        assert!(state.select_thread(&ordinary));
        let sam_second = state.open_distinct_room(TeamRoom::direct("sam"));
        assert_ne!(sam_second.id, sam_first.id);
        assert_eq!(sam_second.room, TeamRoom::direct("sam"));
        let kept_sam = state
            .threads
            .iter()
            .find(|thread| thread.id == sam_first.id)
            .expect("the first chat with Sam");
        assert_eq!(kept_sam.messages.len(), 0);
        assert_eq!(kept_sam.room, TeamRoom::direct("sam"));
        assert_thread_text(&state, &ordinary, &original_text);

        assert!(state.select_thread(&ordinary));
        let group_first = state.open_distinct_room(TeamRoom::group(["priya", "morgan"]));
        state.submit_prompt("Plan the garden");
        assert!(state.select_thread(&ordinary));
        let group_second = state.open_distinct_room(TeamRoom::group(["priya", "morgan"]));
        assert_ne!(group_second.id, group_first.id);
        assert_eq!(group_first.room, TeamRoom::group(["priya", "morgan"]));
        assert_eq!(group_second.room, TeamRoom::group(["priya", "morgan"]));
        assert!(!group_first.room.ask_everyone());
        assert!(!group_second.room.ask_everyone());
        let kept_group = state
            .threads
            .iter()
            .find(|thread| thread.id == group_first.id)
            .expect("the first chosen group");
        assert_eq!(kept_group.room, TeamRoom::group(["priya", "morgan"]));
        assert!(
            kept_group
                .messages
                .iter()
                .any(|message| message.text == "Plan the garden")
        );
        assert_thread_text(&state, &ordinary, &original_text);

        let mut blank = WorkspaceState::new_at(11, Timestamp(9_000));
        blank.team.apply(&TeamEvent::Loaded {
            members: default_team(),
        });
        let draft = blank.session_id.clone();
        assert_eq!(blank.messages.len(), 0);
        assert!(blank.room.is_ordinary());
        assert_eq!(
            blank.active_thread().expect("the open draft").title,
            NEW_CHAT_TITLE
        );
        let adopted = blank.open_distinct_room(TeamRoom::all_helpers());
        assert_eq!(adopted.id, draft);
        assert_eq!(adopted.room, TeamRoom::all_helpers());
        assert!(!adopted.room.ask_everyone());
        assert_eq!(adopted.messages.len(), 0);
        blank.start_new_chat();
        let later_ordinary = blank.session_id.clone();
        assert_ne!(later_ordinary, draft);
        blank.submit_prompt("A different chat");
        let later = blank.open_distinct_room(TeamRoom::all_helpers());
        assert_ne!(later.id, draft);
        assert_ne!(later.id, later_ordinary);
        assert_eq!(later.room, TeamRoom::all_helpers());
        assert!(!later.room.ask_everyone());
        assert_ne!(blank.session_id, draft);
        let still = blank
            .threads
            .iter()
            .find(|thread| thread.id == draft)
            .expect("the adopted draft");
        assert_eq!(still.room, TeamRoom::all_helpers());
        assert_eq!(still.messages.len(), 0);
    }

    fn assert_thread_text(state: &WorkspaceState, id: &str, text: &[String]) {
        let thread = state
            .threads
            .iter()
            .find(|thread| thread.id == id)
            .expect("conversation");
        assert_eq!(
            thread
                .messages
                .iter()
                .map(|message| message.text.as_str())
                .collect::<Vec<_>>(),
            text.iter().map(String::as_str).collect::<Vec<_>>()
        );
    }

    #[test]
    fn project_preview_drafts_stay_isolated_from_rooms_and_deletes() {
        use crate::teams::{TeamEvent, TeamRoom, default_team};

        let mut state = WorkspaceState::new_at(21, Timestamp(1_000));
        state.team.apply(&TeamEvent::Loaded {
            members: default_team(),
        });
        state
            .projects
            .book
            .create("alpha", "Alpha", Timestamp(1_000))
            .unwrap();
        let ordinary = state.session_id.clone();
        state.submit_prompt("Regular message");
        assert!(state.visit_project_chat("alpha"));
        let preview = state.session_id.clone();
        assert_ne!(preview, ordinary);
        assert_eq!(state.chat_project().map(|p| p.id.as_str()), Some("alpha"));

        // Starting a distinct helper room must not adopt the project preview.
        let room_chat = state.open_distinct_room(TeamRoom::direct("sam"));
        assert_ne!(room_chat.id, preview);
        assert!(state.chat_project().is_none());

        // Deleting the active regular chat must not land inside a project preview.
        state.observed_at = Timestamp(2_000);
        assert!(state.delete_thread(&room_chat.id));
        assert_ne!(state.session_id, preview);
        assert!(state.chat_project().is_none());

        // Deleting the project prunes its preview reservation.
        state.fold_event(&Event::Projects(crate::projects::ProjectEvent::Changed(
            Box::new({
                let mut deleted = state.projects.book.get("alpha").unwrap().clone();
                deleted.deleted_at = Some(Timestamp(2_500));
                deleted
            }),
        )));
        assert!(!state.project_previews.contains_key(&preview));

        // start_project_chat refuses full projects without mutating active_tab or threads.
        let mut full = state.projects.book.get("alpha").unwrap().clone();
        full.deleted_at = None;
        full.chats = (0..crate::projects::MAX_PROJECT_CHATS)
            .map(|i| format!("c-{i}"))
            .collect();
        state.projects.book.put(full);
        state.active_tab = NavTab::Projects;
        let before_threads = state.threads.len();
        assert!(state.start_project_chat("alpha").is_none());
        assert_eq!(state.threads.len(), before_threads);
        assert_eq!(state.active_tab, NavTab::Projects);
    }
}
