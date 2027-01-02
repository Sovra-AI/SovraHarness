//! The message protocol between the UI and the runtime.
//!
//! Enums are deliberately exhaustive: adding a variant must fail compilation at every
//! `match` that has to handle it.

use crate::agui::AgUiWidget;
use crate::chat_history::ChatThread;
use crate::models::ModelKey;
use crate::providers::ModelTier;
use crate::routing_tree::{DecisionBackend, RouteEvaluation, SelectionMode};

/// A request from the UI to the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    PrepareProject(crate::project_prep::Request),
    Voice(crate::voice::VoiceCommand),
    Code(crate::code::CodeCommand),
    Decisions(crate::decisions::DecisionCommand),
    /// Outside parties, pieces of work, packs, plans and the language of record.
    Records(crate::records::RecordCommand),
    /// One named place for the chats, files and notes of one piece of work.
    Projects(crate::projects::ProjectCommand),
    Training(crate::training::TrainingCommand),
    RemoteControl(crate::remote_control::RemoteCommand),
    PhoneInstall(crate::phone_install::PhoneInstallCommand),
    Development(crate::development::DevelopmentCommand),
    /// The bell's list: mark read, dismiss, clear.
    Notifications(crate::notifications::NotificationCommand),
    /// Whether a window is open, and the answer to a request to show one.
    Presence(crate::residency::PresenceCommand),
    /// Looking for and installing a new version of Sovra.
    Updates(crate::updates::UpdateCommand),
    /// Set up the visible Chrome helper, or show the one screen still needed.
    Chrome(crate::chrome_helper::ChromeCommand),
    Auth(crate::auth::AuthCommand),
    /// Opt-in local data encryption, unlock, lock and recovery key management.
    Vault(crate::vault::VaultCommand),
    Memory(crate::MemoryCommand),
    Models(crate::models::ModelCommand),
    Files(crate::files::FileCommand),
    KnowledgeMap(crate::knowledge_map::MapRequest),
    /// Fetch OpenStreetMap raster tiles for a places map (cached on disk).
    FetchMapTiles {
        tiles: Vec<crate::map::TileCoord>,
    },
    Explore(crate::knowledge_analysis::ExploreRequest),
    FileIndex(crate::file_index::IndexCommand),
    Skills(crate::skills::SkillCommand),
    Plugins(crate::plugins::PluginCommand),
    Teams(crate::teams::TeamCommand),
    /// Controls for a deep-research run while its plan review card is shown.
    Research(crate::research::ResearchCommand),
    Artifacts(crate::artifacts::ArtifactCommand),
    /// Local desktop inline audio playback (never triggered by remote phones).
    MediaPlayback(crate::media_playback::MediaPlaybackCommand),
    /// Load bounded preview bytes/text for the desktop full-screen media lightbox.
    LoadMediaPreview {
        request_id: String,
        source: crate::chat_media::ChatMediaSource,
    },
    /// Append a validated rich media card to the active conversation thread.
    PresentInChat {
        session_id: String,
        item: crate::chat_media::ChatMediaItem,
    },
    /// Screens an AI made for this person: open, allow, answer, keep.
    Screens(crate::screens::ScreenCommand),
    Connections(crate::connections::ConnectionCommand),
    /// The Google account on the Connections page.
    Google(crate::google::GoogleCommand),
    /// The GitHub account on the Connections page.
    GitHub(crate::github::GitHubCommand),
    Microsoft(crate::microsoft::MicrosoftCommand),
    /// `NotebookLM` (Personal Gemini Notebook v1 or Enterprise Discovery Engine v1alpha).
    NotebookLm(crate::notebooklm::NotebookLmCommand),
    /// Online storage places (S3 buckets, `WebDAV` folders, Azure containers).
    Storage(crate::storage::StorageCommand),
    Mcp(crate::mcp::McpCommand),
    /// Terminal approvals and settings.
    Terminal(crate::terminal::TerminalCommand),
    Schedule(crate::schedules::ScheduleCommand),
    /// Workflows as saved things: make one, change it by checked edits, keep
    /// and restore versions, turn it on and off.
    WorkflowDesk(crate::workflow_desk::DeskCommand),
    /// What the person does with a plan for a new workflow on its card. Only a
    /// screen sends this: the helper has no way to say it.
    WorkflowPlan(crate::workflow_builder::PlanCommand),
    /// Running workflows: start one now, stop, answer a question, look at a
    /// run. Every one of these is a person's.
    Workflow(crate::workflow_runs::WorkflowCommand),
    /// Asks how these runs stand, and to be told when that changes, until each
    /// has ended: a line in a chat says it. No person presses this.
    FollowWorkflowRuns {
        runs: Vec<crate::workflows::RunId>,
    },
    /// Groups of people and their computers.
    Group(crate::group::GroupCommand),
    RunWithFiles {
        /// Explicit earlier text replaces in-process history; `None` keeps that history.
        context: Option<crate::ConversationContext>,
        session_id: String,
        prompt: String,
        attachment_ids: Vec<String>,
    },
    /// Load persisted conversation threads from the memory store.
    LoadChatHistory,
    /// Upsert a conversation thread (metadata + messages) to persistent storage.
    SaveChatThread {
        thread: Box<ChatThread>,
    },
    /// The same between two steps of a reply that goes on: whatever is saved next holds
    /// this too, so it may be written a little later. Never lost when Sovra closes or
    /// locks before that.
    SaveChatStep {
        thread: Box<ChatThread>,
    },
    /// Soft-delete a conversation thread in persistent storage.
    DeleteChatThread {
        session_id: String,
    },
    /// The conversation the window shows now, sent on every switch, so a paired phone
    /// reads the same chat its typing goes into.
    ConversationShown {
        session_id: String,
    },
    /// Update the active model routing mode or System-1 decision backend (`Laya`, `OpenJev`, or `EmbeddedHeuristic`).
    UpdateRouting {
        mode: SelectionMode,
        backend: DecisionBackend,
        global_model: Option<ModelKey>,
    },
    /// Assign a specific model override or preferred tier to one of the `SovraSRX` specialist helpers.
    SetSpecialistModel {
        specialist_id: String,
        model_override: Option<ModelKey>,
        preferred_tier: ModelTier,
    },
    /// Simulate a prompt through the active routing tree (calling Laya/OpenJev or the embedded engine) without running the target LLM.
    SimulateRoute {
        prompt: String,
    },
    /// Liveness probe; the runtime answers with [`Event::Pong`].
    Ping,
    /// Send a user prompt to the active ADK session.
    RunPrompt {
        /// Explicit earlier text replaces in-process history; `None` keeps that history.
        context: Option<crate::ConversationContext>,
        session_id: String,
        prompt: String,
    },
    /// Interrupt an active agent run for the given session.
    InterruptSession {
        session_id: String,
    },
    /// Ask the active model to generate a concise conversation title for `session_id`.
    GenerateChatTitle {
        session_id: String,
        prompt: String,
        reply: String,
    },
    /// Stop the runtime; it answers with [`Event::Stopped`].
    Shutdown,
}

/// A notification from the runtime to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    ProjectPrepared(crate::project_prep::Response),
    Voice(crate::voice::VoiceEvent),
    Code(crate::code::CodeEvent),
    Decisions(crate::decisions::DecisionEvent),
    Records(crate::records::RecordEvent),
    Projects(crate::projects::ProjectEvent),
    Training(crate::training::TrainingEvent),
    RemoteControl(Box<crate::remote_control::RemoteEvent>),
    PhoneInstall(Box<crate::phone_install::PhoneInstallEvent>),
    Development(crate::development::DevelopmentEvent),
    Notifications(crate::notifications::NotificationEvent),
    Updates(crate::updates::UpdateEvent),
    /// What keeps Sovra running without a window, and requests from outside it.
    Presence(crate::residency::PresenceEvent),
    /// The visible Chrome helper: the one sentence and screen for this computer.
    Chrome(crate::chrome_helper::ChromeStatus),
    Auth(crate::auth::AuthEvent),
    Vault(crate::vault::VaultEvent),
    Memory(crate::MemoryEvent),
    Models(crate::models::ModelEvent),
    FilePrepared(crate::files::FilePrepared),
    KnowledgeMapped {
        request_id: u64,
        result: Result<std::sync::Arc<crate::knowledge_map::MapPage>, String>,
    },
    /// One OpenStreetMap tile PNG from disk cache or network (`None` when unavailable).
    MapTileLoaded {
        coord: crate::map::TileCoord,
        png: Option<Vec<u8>>,
    },
    Explored {
        request_id: u64,
        result: Result<crate::knowledge_analysis::Exploration, String>,
    },
    FileIndex(crate::file_index::IndexEvent),
    Skills(crate::skills::SkillEvent),
    Plugins(crate::plugins::PluginEvent),
    Teams(crate::teams::TeamEvent),
    Artifacts(crate::artifacts::ArtifactEvent),
    MediaPlayback(crate::media_playback::MediaPlaybackEvent),
    MediaPreviewLoaded {
        request_id: String,
        result: Result<crate::media_playback::LoadedMediaPreview, String>,
    },
    Screens(crate::screens::ScreenEvent),
    Connections(crate::connections::ConnectionEvent),
    Google(crate::google::GoogleEvent),
    GitHub(crate::github::GitHubEvent),
    Microsoft(crate::microsoft::MicrosoftEvent),
    NotebookLm(crate::notebooklm::NotebookLmEvent),
    Storage(crate::storage::StorageEvent),
    Mcp(crate::mcp::McpEvent),
    /// Terminal cards and settings. Not session-scoped: the state is shared and each
    /// call names its own conversation, so cards for background chats are kept too.
    Terminal(crate::terminal::TerminalEvent),
    Schedule(crate::schedules::ScheduleEvent),
    /// What happened to a saved workflow. Each change is saved before its
    /// event is sent.
    WorkflowDesk(crate::workflow_desk::DeskEvent),
    /// Where a plan for a new workflow stands now, in the chat it was shown in.
    WorkflowPlan(crate::workflow_builder::PlanEvent),
    /// What happened to a run, a question or a stop.
    Workflow(crate::workflow_runs::WorkflowEvent),
    /// A workflow wrote a line into a chat. Boxed: a line is large next to the
    /// other events, and every event is queued by value.
    WorkflowLine(Box<crate::workflow_chat::WorkflowLine>),
    /// Groups of people and their computers. Boxed: a roster is large next to the
    /// other events, and every event is queued by value.
    Group(Box<crate::group::GroupEvent>),
    /// Which group a turn of a chat may use, or which could have helped with it.
    ChatGroup(crate::chat_group::ChatGroupEvent),
    /// An AG-UI protocol event for `session_id` (team runs stream through these).
    AgUi {
        session_id: String,
        event: crate::agui::AgUiEvent,
    },
    /// Persisted conversation threads loaded from the memory store.
    ChatHistoryLoaded {
        threads: Vec<ChatThread>,
    },
    /// Saved conversations could not be read or written (`Some`, in plain words
    /// for the person), or that trouble is over (`None`).
    ChatHistoryNotice {
        message: Option<String>,
    },
    /// The runtime is up and accepting commands.
    Ready {
        version: String,
    },
    /// Reply to [`Command::Ping`].
    Pong,
    /// Emitted when the routing tree or mode evaluates a prompt (either via simulation or before a live turn).
    RouteEvaluated {
        evaluation: Box<RouteEvaluation>,
    },
    /// Execution identity, sent once immediately before the first assistant output.
    AgentResponseStarted {
        session_id: String,
        model: crate::ResponseModel,
    },
    /// A transient model failure is being retried. This is not part of the reply.
    AgentReconnecting {
        session_id: String,
    },
    /// A streamed text chunk emitted by the ADK agent for a session.
    AgentChunk {
        session_id: String,
        text: String,
    },
    /// A streamed reasoning chunk. `elapsed_ms` is measured from the start of the turn,
    /// so the UI can say how long the model thought without reading a clock itself.
    AgentThinkingChunk {
        session_id: String,
        text: String,
        elapsed_ms: u64,
    },
    /// A structured AG-UI surface emitted by `adk-ui` or the agent runner.
    AgUiSurface {
        session_id: String,
        widget: AgUiWidget,
    },
    /// The ADK agent finished responding for a session.
    AgentCompleted {
        session_id: String,
    },
    /// An agent invocation or configuration error occurred for a session.
    AgentError {
        session_id: String,
        message: String,
    },
    /// A concise conversation title generated by the model for `session_id`.
    ChatTitleGenerated {
        session_id: String,
        title: String,
    },
    /// The runtime has stopped; no further events follow.
    Stopped,
}

impl Event {
    /// The chat session this event belongs to, when it belongs to one. The runtime uses
    /// it to keep events for sessions that answer other channels (`WhatsApp`) off the
    /// chat window.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::AgUi { session_id, .. }
            | Self::AgentResponseStarted { session_id, .. }
            | Self::AgentReconnecting { session_id }
            | Self::AgentChunk { session_id, .. }
            | Self::AgentThinkingChunk { session_id, .. }
            | Self::AgUiSurface { session_id, .. }
            | Self::AgentCompleted { session_id }
            | Self::AgentError { session_id, .. }
            | Self::ChatTitleGenerated { session_id, .. }
            | Self::Memory(crate::MemoryEvent::SourceSaved { session_id, .. }) => Some(session_id),
            Self::FilePrepared(prepared) => Some(&prepared.session_id),
            Self::WorkflowPlan(event) => Some(&event.session_id),
            Self::ChatGroup(event) => Some(event.session_id()),
            Self::Code(_)
            | Self::RemoteControl(_)
            | Self::PhoneInstall(_)
            | Self::Decisions(_)
            | Self::Records(_)
            | Self::Projects(_)
            | Self::Development(_)
            | Self::Notifications(_)
            | Self::Updates(_)
            | Self::Presence(_)
            | Self::Chrome(_)
            | Self::Auth(_)
            | Self::Vault(_)
            | Self::Memory(_)
            | Self::Models(_)
            | Self::KnowledgeMapped { .. }
            | Self::MapTileLoaded { .. }
            | Self::ProjectPrepared(_)
            | Self::Explored { .. }
            | Self::FileIndex(_)
            | Self::Skills(_)
            | Self::Plugins(_)
            | Self::Voice(_)
            | Self::Teams(_)
            | Self::Artifacts(_)
            | Self::MediaPlayback(_)
            | Self::MediaPreviewLoaded { .. }
            | Self::Screens(_)
            | Self::Connections(_)
            | Self::Google(_)
            | Self::GitHub(_)
            | Self::Microsoft(_)
            | Self::NotebookLm(_)
            | Self::Storage(_)
            | Self::Mcp(_)
            | Self::Terminal(_)
            | Self::Schedule(_)
            | Self::WorkflowDesk(_)
            | Self::Workflow(_)
            // It names the chat it stands in and is no part of a reply there.
            | Self::WorkflowLine(_)
            | Self::Training(_)
            | Self::Group(_)
            | Self::ChatHistoryLoaded { .. }
            | Self::ChatHistoryNotice { .. }
            | Self::Ready { .. }
            | Self::Pong
            | Self::RouteEvaluated { .. }
            | Self::Stopped => None,
        }
    }
}
