//! Async engine. Owns the tokio runtime on a dedicated background thread and talks to
//! the UI only through [`Client`] — two runtime-agnostic channels carrying
//! [`sovra_core::Command`] in and [`sovra_core::Event`] out.
//!
//! The UI never sees tokio, and this crate never sees the UI.

mod advanced_signin;
mod ai_tiers;
mod artifacts;
mod auth;
mod chat_group;
mod chat_history;
mod chrome;
#[cfg(unix)]
pub use chrome::run_chrome_relay;
pub use chrome::{CHROME_RELAY_FLAG, install_chrome_plugin};
mod code;
mod server;
#[cfg(target_os = "linux")]
pub use code::run_terminal_hook;
pub use code::{CodeConfig, run_code_headless};
mod connections;
mod decisions;
mod development;
mod dns;
mod download;
mod voice;
pub use voice::VoiceConfig;
mod phone_install;
mod presence;
pub use presence::{
    CONTROL_USAGE, Claim, ControlRequest, ExitProcess, Ownership, PresenceConfig, PresenceError,
    Running, RunningCopy, claim, run_control, stop_and_claim,
};
mod private_storage;
mod project_prep;
mod projects;
mod projects_sync;
mod records;
mod remote_control;
mod remote_reference;
pub use development::{DevelopmentConfig, run_development_mcp};
pub use remote_control::{RemoteConfig, RemoteEndpointFactory, RemoteEndpointFuture};
pub use remote_reference::{RemoteReferenceClient, run_remote_reference};
mod bug_reports;
mod chat_media;
mod file_index;
mod files;
mod media_playback;
pub use bug_reports::BugReportStorage;
mod github;
mod google;
mod google_browser;
mod groups;
mod held_words;
mod knowledge_analysis;
mod local_endpoint;
mod local_host;
mod local_models;
mod map_tiles;
mod mcp;
mod memory_capture;
mod memory_review;
mod memory_semantic;
mod microsoft;
mod model_priority;
mod models;
mod notebooklm;
mod notifications;
mod updates;
pub use updates::UpdatesConfig;
mod quiet_deadline;
pub use local_models::LocalModelServers;
mod recalling;
mod remembering;
mod schedules;
mod screens;
mod secret_vault;
pub use secret_vault::background_vault;
mod plugins;
mod skills;
mod storage;
mod terminal;
pub use mcp::{
    PiPrograms, SAMPLE_SERVER_FLAG, run_local_database_mcp_server, run_raspberry_pi_mcp_server,
    run_sample_mcp_server,
};
pub use terminal::TerminalConfig;
mod teams;
mod training;
pub mod workflow_actions;
mod workflow_builder;
mod workflow_desk;
mod workflow_door;
mod workflow_runs;
mod workflow_store;
mod workflow_talk;
pub use workflow_runs::{WorkflowActions, WorkflowServices};
pub use workflow_store::{WorkflowStoreGiver, WorkflowStoreTaker, workflow_store_handoff};
mod vault;
pub mod workflows;
pub use ai_tiers::LayaSetup;
pub use groups::{GroupServices, QrEncoder, TransportFactory, TransportFuture};
pub use models::ModelsConfig;
pub use schedules::{JsonScheduleStore, MemoryScheduleStore};
pub use storage::StorageConfig;
pub use training::TrainingConfig;
pub use vault::{
    SwitchableMemoryStore, VaultConfig, VaultFlushOp, VaultMemoryOp, VaultMigrateAdaptersOp,
};

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, Sender};
use sovra_adk::{AdkHarness, SearchClient};
use sovra_core::{
    AgentConfig, Command, Event, MemoryError, MemoryStore, RoutingConfig, SpecialistAgentSpec,
    Timestamp, default_sovra_srx_agents, evaluate_routing,
};

/// A deferred memory-store constructor. The composition root picks the backend; the
/// runtime awaits it on its own executor (stores need an async context to open).
pub type MemoryStoreFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<Arc<dyn MemoryStore>, MemoryError>> + Send>>;
/// Boxed so `sovra-app` can hand over any adapter without the runtime naming it.
pub type MemoryFactory = Box<dyn FnOnce() -> MemoryStoreFuture + Send>;

/// Errors surfaced to the composition root.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Pi SSH connection failed")]
    PiConnection(#[from] russh::Error),
    #[error("Pi identity changed")]
    PiIdentityChanged,
    #[error("Pi identity unconfirmed")]
    PiIdentityUnconfirmed,
    #[error("Pi sign-in cancelled")]
    PiPairingCancelled,
    #[error("failed to start the async runtime")]
    Start(#[source] std::io::Error),
    #[error("the runtime has stopped")]
    Stopped,
    #[error("the runtime did not finish saving in time")]
    StopTimedOut,
    #[error("development MCP failed: {0}")]
    Development(String),
    #[error("bundled MCP server failed: {0}")]
    BuiltinMcp(String),
    #[error("remote reference client failed: {0}")]
    RemoteReference(String),
}

/// The UI's handle to the runtime. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Client {
    commands: Sender<Command>,
    events: Receiver<Event>,
    completion: Option<Completion>,
}

/// How a client learns the runtime thread has finished. Nothing is ever sent:
/// the thread drops its sender, so every clone of every client sees the
/// channel close, however many of them wait.
#[derive(Debug, Clone)]
struct Completion {
    closed: Receiver<()>,
    /// Set just before the sender drops; unset means the thread died early.
    clean: Arc<std::sync::atomic::AtomicBool>,
    /// Started by whoever asks the runtime to stop first.
    clock: presence::StopClock,
}

impl Completion {
    /// Waits until the runtime's thread has finished, for at most `limit`. `true`
    /// when it finished in order. Blocking.
    fn wait(&self, limit: std::time::Duration) -> bool {
        let closed = self.closed.clone();
        let (done, finished) = std::sync::mpsc::channel();
        // The channel has no bounded blocking wait of its own. Past the limit the
        // process is about to end, and this thread with it.
        let waiting = std::thread::Builder::new()
            .name("sovra-stopped".into())
            .spawn(move || {
                let _ = closed.recv_blocking();
                let _ = done.send(());
            });
        waiting.is_ok()
            && finished.recv_timeout(limit).is_ok()
            && self.clean.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Client {
    /// Queues a command. Never blocks; fails only once the runtime has stopped.
    pub fn send(&self, command: Command) -> Result<(), Error> {
        if matches!(command, Command::Shutdown)
            && let Some(completion) = &self.completion
        {
            completion.clock.begin();
        }
        self.commands.try_send(command).map_err(|_| Error::Stopped)
    }

    /// The runtime's event stream. Await it on any executor (GPUI, tokio, tests).
    pub fn events(&self) -> Receiver<Event> {
        self.events.clone()
    }

    /// The composition root calls this once, after the UI event loop has exited.
    /// Waits for worker draining and executor teardown without competing with the
    /// UI for `Event::Stopped`. Gives up at [`sovra_core::residency::STOP_LIMIT`]
    /// after stopping began, whoever began it. Never call it on an active UI or
    /// async thread.
    pub fn shutdown_blocking(&self) -> Result<(), Error> {
        let completion = self.completion.as_ref().ok_or(Error::Stopped)?;
        // The UI quit hook may already have closed the command receiver.
        let _ = self.send(Command::Shutdown);
        // The UI quit hook may also have waited already; closing is seen by all.
        if completion.wait(completion.clock.left()) {
            Ok(())
        } else if completion.closed.is_closed() {
            Err(Error::Stopped)
        } else {
            self.end_programs();
            Err(Error::StopTimedOut)
        }
    }

    /// How long a wait for [`Self::stopped`] may still take: what is left of
    /// [`sovra_core::residency::STOP_LIMIT`] since stopping began.
    pub fn stop_time_left(&self) -> std::time::Duration {
        self.completion
            .as_ref()
            .map_or(std::time::Duration::ZERO, |completion| {
                completion.clock.left()
            })
    }

    /// Ends the agents' programs and commands at once. Only when the time for stopping
    /// in order is over and this process is about to end: what would have ended them
    /// then never runs, and they would go on with nobody to see them.
    pub fn end_programs(&self) {
        tracing::warn!("stopping took too long; ending what Sovra started");
        terminal::end_owned_groups();
    }

    /// Resolves once the runtime has drained its workers and its thread has
    /// finished, for a quit hook on a platform whose event loop never returns
    /// (so [`Self::shutdown_blocking`] is never reached). It does not ask the
    /// runtime to stop; send [`Command::Shutdown`] first. Any number of clients
    /// may wait. A loopback client has no runtime and resolves at once.
    pub fn stopped(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        let closed = self
            .completion
            .as_ref()
            .map(|completion| completion.closed.clone());
        async move {
            if let Some(closed) = closed {
                let _ = closed.recv().await;
            }
        }
    }

    /// A client wired to in-memory channels instead of a runtime, so UI tests can
    /// script events and observe commands deterministically.
    pub fn loopback() -> (Self, Receiver<Command>, Sender<Event>) {
        let (commands, command_rx) = async_channel::unbounded();
        let (event_tx, events) = async_channel::unbounded();
        (
            Self {
                commands,
                events,
                completion: None,
            },
            command_rx,
            event_tx,
        )
    }

    /// [`Self::loopback`] with a runtime that is still running: [`Self::stopped`]
    /// resolves only once the returned guard is dropped, so a test can look at what
    /// happens between asking for the stop and its end.
    pub fn loopback_running() -> (Self, Receiver<Command>, Sender<Event>, LoopbackRun) {
        let (mut client, commands, events) = Self::loopback();
        let (running, closed) = async_channel::bounded(1);
        client.completion = Some(Completion {
            closed,
            clean: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            clock: presence::StopClock::default(),
        });
        (client, commands, events, LoopbackRun(running))
    }
}

/// The scripted runtime behind [`Client::loopback_running`]. Drop it to stop.
#[derive(Debug)]
pub struct LoopbackRun(
    #[expect(dead_code, reason = "held so that dropping it closes the channel")] Sender<()>,
);

/// A harness whose AI is a free computer in the group, when this computer's owner
/// turned on "Use a free computer's AI when this one has none".
/// A chat that is for a group never goes to another group's computers.
async fn group_harness(
    groups: &groups::GroupRuntime,
    config: &AgentConfig,
    lender: sovra_core::chat_group::Lender,
) -> Result<AdkHarness, groups::NoLender> {
    let peer = groups.work_peer(lender).await?;
    AdkHarness::through_group(config, peer).map_err(|error| {
        tracing::warn!(%error, "group helper unavailable");
        groups::NoLender::SwitchedOff
    })
}

/// Starts the runtime on its own thread with default [`AgentConfig`] and no persistent
/// memory, and returns the UI's handle.
pub fn start(version: &str) -> Result<Client, Error> {
    start_with_config(version, AgentConfig::default(), None)
}

/// Starts the runtime on its own thread with explicit [`AgentConfig`] and returns the UI's handle.
///
/// The runtime stops when it receives [`Command::Shutdown`] or every [`Client`] is dropped.
pub fn start_with_config(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
) -> Result<Client, Error> {
    start_with_models(version, agent_config, memory, None)
}

pub fn start_with_models(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
    models: Option<ModelsConfig>,
) -> Result<Client, Error> {
    start_with_files(version, agent_config, memory, models, None)
}

/// Starts the engine with a local attachment adapter supplied by the composition root.
pub fn start_with_files(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
    models: Option<ModelsConfig>,
    files: Option<Arc<dyn sovra_core::files::FileStore>>,
) -> Result<Client, Error> {
    start_with_skills(version, agent_config, memory, models, files, None)
}

/// Starts with user-authored skill packages supplied by the composition root.
pub fn start_with_skills(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
    models: Option<ModelsConfig>,
    files: Option<Arc<dyn sovra_core::files::FileStore>>,
    skills: Option<Arc<dyn sovra_core::skills::SkillStore>>,
) -> Result<Client, Error> {
    start_with_file_index(version, agent_config, memory, models, files, skills, None)
}

/// Starts with a persistent index of explicitly selected local folders.
pub fn start_with_file_index(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
    models: Option<ModelsConfig>,
    files: Option<Arc<dyn sovra_core::files::FileStore>>,
    skills: Option<Arc<dyn sovra_core::skills::SkillStore>>,
    index: Option<Arc<dyn sovra_core::file_index::FileIndex>>,
) -> Result<Client, Error> {
    start_with_channels(
        version,
        agent_config,
        memory,
        models,
        files,
        skills,
        index,
        None,
    )
}

/// Starts with a personal messaging link (`WhatsApp`) supplied by the composition root.
#[expect(
    clippy::too_many_arguments,
    reason = "the composition root hands over every adapter in one call"
)]
pub fn start_with_channels(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
    models: Option<ModelsConfig>,
    files: Option<Arc<dyn sovra_core::files::FileStore>>,
    skills: Option<Arc<dyn sovra_core::skills::SkillStore>>,
    index: Option<Arc<dyn sovra_core::file_index::FileIndex>>,
    channel: Option<Arc<dyn sovra_core::connections::MessagingChannel>>,
) -> Result<Client, Error> {
    start_with_messaging(
        version,
        agent_config,
        memory,
        models,
        files,
        skills,
        index,
        MessagingChannels {
            whatsapp: channel,
            telegram: None,
        },
    )
}

/// The personal messaging adapters the composition root supplies.
#[derive(Default)]
pub struct MessagingChannels {
    pub whatsapp: Option<Arc<dyn sovra_core::connections::MessagingChannel>>,
    pub telegram: Option<Arc<dyn sovra_core::connections::MessagingChannel>>,
}

impl std::fmt::Debug for MessagingChannels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessagingChannels")
            .field("whatsapp", &self.whatsapp.is_some())
            .field("telegram", &self.telegram.is_some())
            .finish()
    }
}

/// Starts with every personal messaging link (`WhatsApp`, Telegram) the composition root
/// supplies.
#[expect(
    clippy::too_many_arguments,
    reason = "the composition root hands over every adapter in one call"
)]
pub fn start_with_messaging(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
    models: Option<ModelsConfig>,
    files: Option<Arc<dyn sovra_core::files::FileStore>>,
    skills: Option<Arc<dyn sovra_core::skills::SkillStore>>,
    index: Option<Arc<dyn sovra_core::file_index::FileIndex>>,
    messaging: MessagingChannels,
) -> Result<Client, Error> {
    start_with_auth(
        version,
        agent_config,
        memory,
        models,
        files,
        skills,
        index,
        messaging,
        None,
    )
}

/// Starts with Google Sign-In configured by the composition root, without development
/// control. The native app adds its explicit configuration through `start_with_services`.
#[expect(
    clippy::too_many_arguments,
    reason = "the composition root hands over every adapter in one call"
)]
pub fn start_with_auth(
    version: &str,
    agent_config: AgentConfig,
    memory: Option<MemoryFactory>,
    models: Option<ModelsConfig>,
    files: Option<Arc<dyn sovra_core::files::FileStore>>,
    skills: Option<Arc<dyn sovra_core::skills::SkillStore>>,
    index: Option<Arc<dyn sovra_core::file_index::FileIndex>>,
    messaging: MessagingChannels,
    google: Option<sovra_providers::GoogleOAuthConfig>,
) -> Result<Client, Error> {
    start_with_services(
        version,
        agent_config,
        RuntimeServices {
            voice: None,
            playback: None,
            code: None,
            training: None,
            memory_extraction_slots: 0,
            search_helper: None,
            memory,
            models,
            files,
            skills,
            plugins: None,
            plugin_hosts: sovra_core::plugins::GitHubHosts::default(),
            plugin_code: None,
            index,
            messaging,
            auth_plugin: None,
            signin: google,
            google: None,
            notebooklm: None,
            github: None,
            bug_reports: None,
            storage: None,
            microsoft: None,
            development: None,
            remote_control: None,
            probes: Vec::new(),
            terminal: None,
            mcp_catalogue: None,
            mcp_sample_program: None,
            schedules: None,
            groups: None,
            schedule_search: None,
            chrome_window: None,
            notifications: None,
            screen_packages: None,
            map_tiles_dir: None,
            recording_selector: None,
            projects: None,
            updates: None,
            presence: None,
            workflows: None,
            vault: None,
        },
    )
}

/// Every adapter the composition root can hand the runtime; each is optional.
#[derive(Default)]
pub struct RuntimeServices {
    /// Fixed bundled executable selected by the composition root, never a workspace.
    pub auth_plugin: Option<std::path::PathBuf>,
    pub voice: Option<VoiceConfig>,
    /// Local streaming WAV playback device for inline chat audio cards.
    pub playback: Option<Arc<dyn sovra_core::media_playback::AudioPlaybackDevice>>,
    pub code: Option<CodeConfig>,
    pub training: Option<TrainingConfig>,
    /// Background extraction slots, 1–16; zero selects the default of four.
    pub memory_extraction_slots: usize,
    pub memory: Option<MemoryFactory>,
    /// The search helper this copy of Sovra carries, for finding saved details by
    /// meaning without sending them anywhere. `None` leaves only chosen services.
    pub search_helper: Option<sovra_core::BuiltInSearchHelper>,
    pub models: Option<ModelsConfig>,
    pub files: Option<Arc<dyn sovra_core::files::FileStore>>,
    pub skills: Option<Arc<dyn sovra_core::skills::SkillStore>>,
    pub plugins: Option<Arc<dyn sovra_core::plugins::PluginStore>>,
    /// Where plugins added from a GitHub repository are read from.
    pub plugin_hosts: sovra_core::plugins::GitHubHosts,
    /// The sealed box plugin code runs in. `None` leaves code plugins' tools out.
    pub plugin_code: Option<Arc<dyn sovra_core::plugins::PluginCodeEngine>>,
    pub index: Option<Arc<dyn sovra_core::file_index::FileIndex>>,
    pub messaging: MessagingChannels,
    /// Google Sign-In for the login screen.
    pub signin: Option<sovra_providers::GoogleOAuthConfig>,
    /// The person's Google account (Connections page and agent tools).
    pub google: Option<Arc<dyn sovra_core::google::GoogleConnector>>,
    /// The person's Google `NotebookLM` account (Personal or Enterprise).
    pub notebooklm: Option<Arc<dyn sovra_core::notebooklm::NotebookLmConnector>>,
    /// The person's GitHub account (Connections page and agent tools).
    pub github: Option<Arc<dyn sovra_core::github::GitHubConnector>>,
    pub bug_reports: Option<BugReportStorage>,
    pub microsoft: Option<Arc<dyn sovra_core::microsoft::MicrosoftConnector>>,
    /// Online storage places (Connections page and agent tools). `None` hides them.
    pub storage: Option<StorageConfig>,
    /// Local control follows the build startup policy and remains revocable in Settings.
    pub development: Option<DevelopmentConfig>,
    /// Independently paired phones; always starts disabled.
    pub remote_control: Option<RemoteConfig>,
    /// Extra catalogue probes. Saved messaging links are probed as well.
    pub probes: Vec<Arc<dyn sovra_core::connection_catalogue::LinkProbe>>,
    /// Terminal access for the assistant; `None` leaves the terminal tool out.
    pub terminal: Option<TerminalConfig>,
    /// The saved list of connected services (MCP servers). `None` keeps it in
    /// the credential store, as older builds did.
    pub mcp_catalogue: Option<std::path::PathBuf>,
    /// Sovra's own executable, for the built-in sample MCP server (started with
    /// [`SAMPLE_SERVER_FLAG`]). `None` hides the sample.
    pub mcp_sample_program: Option<std::path::PathBuf>,
    /// Recurring prompts. `None` keeps an in-memory book for the session.
    pub schedules: Option<Arc<dyn sovra_core::ScheduleStore>>,
    /// Groups of computers sharing helpers and knowledge. `None` turns groups off.
    pub groups: Option<GroupServices>,
    /// Search for scheduled research and pre-project research. `None` uses the same
    /// built-in client as chat, so a test can stub this without replacing chat search.
    pub schedule_search: Option<SearchClient>,
    /// The window that `ChromeHelper` uses. `None` is the person's own Google Chrome; a test
    /// gives a pretend one, so that none is opened.
    pub chrome_window: Option<Arc<dyn sovra_core::chrome_helper::ChromeControl>>,
    /// Private folder for the notification list. `None` keeps it for this run only.
    pub notifications: Option<std::path::PathBuf>,
    /// Keeps the libraries and fonts that screens use.
    pub screen_packages: Option<std::path::PathBuf>,
    /// Disk cache for OpenStreetMap tiles shown in chat place maps.
    pub map_tiles_dir: Option<std::path::PathBuf>,
    /// Local X11 display or explicitly selected macOS output monitor.
    pub recording_selector: Option<String>,
    /// Private folder for the files and notes people put in their projects.
    /// `None` lets a project use folders only.
    pub projects: Option<std::path::PathBuf>,
    /// Looking for and installing new versions. `None` says this copy can't update itself.
    pub updates: Option<UpdatesConfig>,
    /// Answers other copies of Sovra, counts what keeps this one running, and stops
    /// in order on a signal. `None` for runs without a window.
    pub presence: Option<PresenceConfig>,
    /// Where workflow runs are kept and what carries their actions out. `None`
    /// leaves workflows to be built and kept, and never run.
    pub workflows: Option<WorkflowServices>,
    /// Opt-in local data encryption (`vault.json`, cipher, memory/adapter migration hooks).
    /// `None` keeps local encryption off for tests and minimal runtimes.
    pub vault: Option<VaultConfig>,
}

impl std::fmt::Debug for RuntimeServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeServices")
            .field("messaging", &self.messaging)
            .field("google", &self.google)
            .field("notebooklm", &self.notebooklm)
            .field("github", &self.github)
            .finish_non_exhaustive()
    }
}

/// Starts the runtime on its own thread with the adapters in `services`.
pub fn start_with_services(
    version: &str,
    agent_config: AgentConfig,
    services: RuntimeServices,
) -> Result<Client, Error> {
    let (mut client, commands, events) = Client::loopback();
    let commands_tx = client.commands.clone();
    let (stopped, closed) = async_channel::bounded::<()>(1);
    let clean = Arc::new(std::sync::atomic::AtomicBool::new(false));
    client.completion = Some(Completion {
        closed,
        clean: clean.clone(),
        clock: presence::StopClock::default(),
    });
    let completion = client.completion.clone();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("sovra-runtime-worker")
        .build()
        .map_err(Error::Start)?;
    let version = version.to_owned();
    std::thread::Builder::new()
        .name("sovra-runtime".into())
        .spawn(move || {
            runtime.block_on(serve(
                version,
                agent_config,
                services,
                commands_tx,
                commands,
                events.clone(),
                completion,
            ));
            // Adapters may schedule asynchronous cleanup when their final handle
            // drops. Keep the executor alive for that work before cancelling it.
            let closing = std::time::Instant::now();
            runtime.block_on(drain_adapter_tasks(runtime.metrics()));
            let adapters = closing.elapsed();
            drop(runtime);
            tracing::debug!(
                adapters_ms = adapters.as_millis(),
                executor_ms = closing.elapsed().saturating_sub(adapters).as_millis(),
                "what was left to close is closed"
            );
            let _ = events.send_blocking(Event::Stopped);
            clean.store(true, std::sync::atomic::Ordering::SeqCst);
            drop(stopped);
        })
        .map_err(Error::Start)?;
    Ok(client)
}

async fn drain_adapter_tasks(metrics: tokio::runtime::RuntimeMetrics) {
    let drained = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while metrics.num_alive_tasks() != 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await;
    if drained.is_err() {
        tracing::warn!(
            remaining_tasks = metrics.num_alive_tasks(),
            "adapter cleanup exceeded shutdown deadline"
        );
    }
}

async fn serve(
    version: String,
    agent_config: AgentConfig,
    services: RuntimeServices,
    // Lets the messaging links run prompts through the same path as the UI.
    commands_tx: Sender<Command>,
    commands: Receiver<Command>,
    ui_events: Sender<Event>,
    completion: Option<Completion>,
) {
    let handle = tokio::runtime::Handle::current();
    let RuntimeServices {
        auth_plugin,
        voice,
        playback,
        code,
        training,
        memory: memory_factory,
        memory_extraction_slots,
        search_helper,
        models,
        files,
        skills: skill_store,
        plugins: plugin_store,
        plugin_hosts,
        plugin_code,
        index,
        messaging,
        signin,
        google,
        notebooklm,
        github,
        bug_reports,
        microsoft,
        storage,
        development,
        remote_control,
        probes,
        terminal,
        mcp_catalogue,
        mcp_sample_program,
        schedules: schedule_store,
        groups: group_services,
        schedule_search: schedule_search_override,
        chrome_window,
        notifications: notifications_directory,
        screen_packages,
        map_tiles_dir,
        recording_selector,
        projects: projects_directory,
        updates: updates_config,
        presence,
        workflows: workflow_services,
        vault: vault_config,
    } = services;
    let vault_cipher = vault_config
        .as_ref()
        .map_or_else(sovra_core::SharedVaultCipher::plaintext, |cfg| {
            cfg.cipher.clone()
        });
    // Workflows run only while Sovra is unlocked and somebody may use it.
    let workflow_door = workflow_door::WorkflowDoor::new(
        workflow_services
            .as_ref()
            .map(|services| services.store.place()),
    );
    let access_gate = vault::WorkspaceAccessGate::new(workflow_door.clone());
    let runtime_file_targets = vault_config
        .as_ref()
        .map(|cfg| {
            vault::RuntimeFileTargets::collect(
                &cfg.data_dir,
                code.as_ref().map(|c| c.directory.as_path()),
                notifications_directory.as_deref(),
                mcp_catalogue.as_deref(),
                storage.as_ref().map(|s| s.directory.as_path()),
                terminal.as_ref().map(|t| t.settings_path.as_path()),
                remote_control.as_ref().map(|r| r.directory.as_path()),
            )
        })
        .unwrap_or_default();
    let mut vault_startup = vault::VaultRuntime::initialize(
        vault_config,
        memory_factory,
        runtime_file_targets,
        &access_gate,
    )
    .await;
    let memory = vault_startup.memory.clone();
    let started_locked = vault_startup.started_locked;
    let initial_vault_status = vault_startup.initial_status.take();
    // First, so another copy is answered while the saved work is still opening, and
    // last in front of the window, so it counts what every service reports.
    let (presence, ui_events) = match (presence, completion) {
        (Some(config), Some(completion)) => {
            let (presence, events) = presence::PresenceRuntime::start(
                config,
                ui_events,
                commands_tx.clone(),
                completion,
                &handle,
            )
            .await;
            (Some(presence), events)
        }
        _ => (None, ui_events),
    };
    let writing = |run: &ActiveRun| {
        if let Some(presence) = &presence {
            presence.writing(&run.task);
        }
    };
    let channels = connections::Channels {
        whatsapp: messaging.whatsapp,
        telegram: messaging.telegram,
    };
    let known_groups = Arc::new(tokio::sync::RwLock::new(Vec::<
        sovra_core::connections::SyncedGroup,
    >::new()));
    let known_people = Arc::new(tokio::sync::RwLock::new(
        sovra_core::people::PeopleBook::default(),
    ));
    // Observe all connection events before the window receives them, including
    // WhatsApp and Telegram, so paired phones can inspect Connections while closed.
    let mut phone_connections =
        remote_control::connections::PhoneConnections::new(None, commands_tx.clone());
    let ui_events = phone_connections.observe_events(ui_events, &handle);
    // Every event passes the connections task first: answers for WhatsApp and Telegram
    // sessions go back to the phone instead of the chat window.
    let connections = connections::ConnectionsRuntime::start(
        channels,
        ui_events.clone(),
        commands_tx.clone(),
        &handle,
        probes,
        known_groups.clone(),
        known_people.clone(),
    );
    let events = connections.route_events(ui_events, &handle);
    let never_full = events.clone();
    let connector_hub = remote_control::connectors::ConnectorHub::new();
    let events = connector_hub.observe_events(events, &handle);
    let mut auth = auth::AuthRuntime::start_with_gate(
        signin,
        google.clone(),
        models.as_ref().map(|config| config.repository.clone()),
        events.clone(),
        &handle,
        Some(access_gate.clone()),
    );
    auth.configure_plugin(auth_plugin);
    let notebooklm = notebooklm::NotebookLmRuntime::start(notebooklm, events.clone(), &handle);
    let google_reload_notebooklm = {
        let notebooklm_messages = notebooklm.reloader();
        Arc::new(move || notebooklm_messages())
    };
    let google = google::GoogleRuntime::start(
        google,
        events.clone(),
        Some(auth.reloader()),
        Some(google_reload_notebooklm),
        &handle,
    );
    // The plugin reader uses the same connection for private plugin repositories.
    let mut phone_install = phone_install::PhoneInstaller::new(
        github.clone(),
        remote_control.as_ref().map(|services| services.qr.clone()),
        events.clone(),
    );
    let plugin_github = github.clone();
    let github = github::GitHubRuntime::start(github, bug_reports, events.clone(), &handle);
    let microsoft =
        microsoft::MicrosoftRuntime::start(microsoft, files.clone(), events.clone(), &handle);
    let storage = storage::StorageRuntime::start_with_vault(
        storage,
        files.clone(),
        events.clone(),
        &handle,
        vault_cipher.clone(),
    );
    let groups = groups::GroupRuntime::start(group_services, events.clone(), &handle);
    let training =
        training::TrainingRuntime::start(training, events.clone(), groups.training(), &handle);
    let terminal = terminal::TerminalRuntime::start_with_vault(
        terminal,
        events.clone(),
        &handle,
        vault_cipher.clone(),
    )
    .await;
    let chrome_bridge = chrome::start(&handle);
    let mut file_index = file_index::IndexRuntime::start(
        index.clone(),
        events.clone(),
        &handle,
        models.as_ref().map(|m| m.repository.clone()),
        search_helper.clone(),
    );
    let file_jobs = files
        .as_ref()
        .map(|store| files::FileRuntime::start(store.clone(), events.clone(), &handle));
    let load_skills = skill_store.is_some() || plugin_store.is_some();
    let screen_store = plugin_store.clone();
    let code_tools = Arc::new(plugins::code::CodeTools::default());
    // A workflow's shortcut never has a skill's name, so the two tell each other theirs.
    let (skill_shortcuts, workflow_shortcuts) = workflow_desk::ShortcutLink::pair();
    let skills = skills::SkillsRuntime::start(
        skill_store,
        plugins::PluginServices {
            store: plugin_store,
            hosts: plugin_hosts,
            github: plugin_github,
            engine: plugin_code,
            code: Arc::clone(&code_tools),
        },
        skill_shortcuts,
        events.clone(),
        commands_tx.clone(),
        &handle,
    );
    let mut session_files = std::collections::BTreeMap::<String, Vec<String>>::new();
    let harness = build_harness(&agent_config);
    let search = SearchClient::built_in(agent_config.searxng_base_url.as_deref(), dns::lookup())
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "web search client unavailable");
            SearchClient::failing(error.to_string())
        });
    let memory_control = remembering::MemoryControl::new();
    let memory_repository = models.as_ref().map(|config| config.repository.clone());
    let mcp_repository = models.as_ref().map(|config| config.repository.clone());
    if models.is_none() {
        memory_control.publish(true, harness.clone(), false);
    }
    let models = models.map(|config| {
        models::ModelsRuntime::start(
            config,
            agent_config.clone(),
            events.clone(),
            memory_control.clone(),
        )
    });
    let mut mcp = mcp::McpRuntime::start_with_vault(
        mcp_repository,
        mcp_catalogue,
        mcp_sample_program,
        terminal.environment(),
        events.clone(),
        &handle,
        vault_cipher.clone(),
    );
    mcp.set_home(code.as_ref().and_then(|code| code.home.clone()));
    // First after the store opens: it closes the gate until projects are read.
    let mut projects = projects::ProjectsRuntime::start(
        memory_control.projects().clone(),
        projects::Services {
            store: memory.clone(),
            index: index.clone(),
            index_commands: file_index.adder(),
            commands: commands_tx.clone(),
            directory: projects_directory,
        },
        events.clone(),
        &handle,
    );
    projects.share_live(groups.clone());
    projects.configure_recording(voice.as_ref().map(|v| v.audio.clone()), recording_selector);
    let mut memory_semantic = memory_semantic::SemanticRuntime::start(
        memory.clone(),
        memory_repository,
        search_helper,
        memory_control.clone(),
        events.clone(),
        &handle,
    );
    // Browser views are throwaway copies, so the OS temp directory is the right home.
    let artifact_library = artifacts::ArtifactRuntime::new(
        memory.clone(),
        events.clone(),
        std::env::temp_dir().join("sovra-artifact-views"),
        terminal.project_access(),
    );
    artifact_library.attach_mining(Arc::clone(&code_tools));
    artifact_library.attach_actions(mcp.workflow_actions());
    // The desk names each workflow it turns off; whatever runs workflows
    // listens, and the desk knows nothing more of it.
    let (workflow_turned_off, workflows_turned_off) = async_channel::unbounded();
    // What looks at this computer's folders is handed over for the built-in
    // actions. The desk asks the same one where a folder a person picked
    // really is.
    let workflow_files = workflow_services
        .as_ref()
        .and_then(|services| match &services.actions {
            WorkflowActions::BuiltIn { files } => Some(Arc::clone(files)),
            WorkflowActions::Runner(_) => None,
        });
    let workflow_desk = workflow_desk::WorkflowDesk::start(
        memory.clone(),
        artifact_library.clone(),
        workflow_files,
        mcp.workflow_actions(),
        workflow_door.clone(),
        workflow_desk::DeskTells {
            events: events.clone(),
            turned_off: workflow_turned_off,
            shortcuts: workflow_shortcuts,
        },
        &handle,
    );
    let workflow_builders = workflow_builder::ChatBuilders::new(
        workflow_desk.reader(),
        mcp.services(),
        events.clone(),
        &handle,
    );
    // Before the runtimes whose events become notifications (Code, updates,
    // schedules): everything started from here emits through the inbox, which picks
    // out what to tell. Ready goes through it too and stays ahead of the saved list.
    let (notifications, events) = notifications::NotificationsRuntime::start_with_vault(
        notifications_directory,
        events,
        &handle,
        memory_control.projects().clone(),
        vault_cipher.clone(),
    );
    let screens = screens::ScreenRuntime::new(
        artifact_library.clone(),
        screen_store,
        {
            let services = mcp.remote_tools();
            let code_tools = Arc::clone(&code_tools);
            Box::new(move |session: &str| {
                let mut offers = services.offers_for(session);
                offers.extend(code_tools.offers());
                offers
            })
        },
        Arc::new(plugins::code::ToolRouter {
            tried: None,
            services: mcp.caller(),
            code: Arc::clone(&code_tools),
            handle: handle.clone(),
        }),
        events.clone(),
        screen_packages,
    );
    screens.tidy(&handle);
    let map_tiles = map_tiles::MapTileService::new(map_tiles_dir, events.clone());
    let home_folder = code.as_ref().and_then(|config| config.home.clone());
    let mut project_prep = project_prep::Worker::new(
        home_folder.clone(),
        code.as_ref().and_then(|config| config.projects.clone()),
        schedule_search_override
            .clone()
            .unwrap_or_else(|| search.clone()),
        events.clone(),
    );
    let mut code = code::CodeRuntime::start(
        code,
        code::CodeServices {
            project_commands: Some(commands_tx.clone()),
            results: Some(artifact_library.clone()),
            harnesses: models.as_ref().map(models::ModelsRuntime::harness_source),
            commands: terminal.command_host(),
            search: Some(search.clone()),
            web_search_enabled: models
                .as_ref()
                .map(|models| models.web_search_enabled.clone()),
            remote: Some(mcp.remote_tools()),
            knowledge: memory.clone().map(|store| {
                code::Knowledge::new(
                    store,
                    memory_control.clone(),
                    memory_semantic.service.clone(),
                )
                .with_groups(groups.knowledge.clone())
            }),
            show_unfinished: presence.is_some(),
            vault: vault_cipher.clone(),
        },
        events.clone(),
        &handle,
    );
    let mut runs = std::collections::BTreeMap::<String, ActiveRun>::new();
    let mut memory_taps = tokio::task::JoinSet::new();
    let chat_groups = chat_group::ChatGroups {
        knowledge: groups.knowledge.clone(),
        projects: projects.meetings(),
        events: never_full,
    };
    let mut group_looks = tokio::task::JoinSet::new();
    let mut routing_config = RoutingConfig::default();
    let mut specialists = default_sovra_srx_agents();
    auth.attach_store(memory.clone());
    if let Some(store) = &memory {
        // A group is answered from the details ticked for it, and only while
        // remembering is on.
        groups.attach_memory(
            groups::AnswerMemory::new(store.clone(), memory_control.clone()),
            &handle,
        );
    }
    {
        // Work handoff answers group members with whichever AI is selected now.
        let execution = models.as_ref().map(|models| models.execution.clone());
        let legacy = harness.clone();
        groups.attach_model_unless_given(Arc::new(move || {
            let execution = execution.clone();
            let legacy = legacy.clone();
            Box::pin(async move {
                let selected = match execution {
                    Some(execution) => match execution.read().await.clone() {
                        models::ModelExecution::Selected { harness, .. } => Some(*harness),
                        models::ModelExecution::Legacy => legacy,
                        models::ModelExecution::Unavailable(_) => None,
                    },
                    None => legacy,
                };
                selected.map(|harness| harness.work_model())
            })
        }));
    }
    let mut memory_review = memory_review::MemoryReviewRuntime::start(
        memory.clone(),
        memory_control.clone(),
        memory_semantic.service.clone(),
        events.clone(),
        &handle,
    );
    training.attach_knowledge(training::MarkedKnowledge {
        index: index.clone(),
        artifacts: artifact_library.clone(),
        memory: memory.clone(),
        projects: memory_control.projects().clone(),
        personal: models
            .as_ref()
            .map(|models| models.personal_train_ok.clone()),
    });
    let mut explorer = knowledge_analysis::Explorer::new(
        knowledge_analysis::Sources {
            groups: groups.knowledge.clone(),
            media: files.clone(),
            indexed: file_index.reader.clone(),
            files: index,
            memory: memory.clone(),
            control: memory_control.clone(),
            semantics: memory_semantic.service.clone(),
            artifacts: artifact_library.clone(),
        },
        events.clone(),
    );
    let team = teams::TeamRuntime::new(memory.clone(), events.clone());
    let research_gates: ResearchGates = Arc::default();
    connections.attach_store(memory.clone());
    tracing::info!(
        %version,
        adk_configured = harness.is_some(),
        memory_configured = memory.is_some(),
        vault_locked = started_locked,
        "runtime started"
    );
    if let Some(status) = initial_vault_status
        && events
            .send(Event::Vault(sovra_core::VaultEvent::Status(status)))
            .await
            .is_err()
    {
        return;
    }
    if events
        .send(Event::Ready {
            version: version.clone(),
        })
        .await
        .is_err()
    {
        return;
    }
    // Workflows start by themselves, so the apps they use are connected before
    // anybody opens a window.
    mcp.begin();
    let updates = updates::UpdatesRuntime::start(updates_config, &version, events.clone(), &handle);
    let voice = voice::VoiceRuntime::start(voice, events.clone(), &handle);
    let mut media_playback =
        media_playback::MediaPlaybackRuntime::new(playback.clone(), events.clone());
    let live_attachments = chat_media::LiveChatAttachments::default();
    let chat_media_provider = chat_media::RuntimeChatMediaProvider {
        meetings: Some(projects.meetings()),
        artifacts: Some(artifact_library.clone()),
        memory: memory.clone(),
        files: files.clone(),
        live_attachments: live_attachments.clone(),
        playback: playback.clone(),
        turn: chat_group::TurnMark::default(),
    };
    let mut remembering = memory.as_ref().map(|store| {
        remembering::RememberingRuntime::start(
            store.clone(),
            memory_control.clone(),
            events.clone(),
            &handle,
            memory_extraction_slots,
        )
    });
    if load_skills {
        skills.send(sovra_core::skills::SkillCommand::Refresh);
    }
    let mut chat_history =
        chat_history::ChatHistoryRuntime::start(memory.clone(), events.clone(), &handle);
    // After the inbox and the counting: a question that waits becomes an item
    // behind the bell, and a run in progress keeps Sovra when its window closes.
    // After the saved chats too: the built-in actions write into them. The driver
    // itself comes up in the background, once its store is open.
    let workflow_talk = workflow_talk::WorkflowTalk::new(
        chat_history.lines(),
        workflow_desk.reader(),
        memory_control.projects().clone(),
        groups.knowledge.clone(),
    );
    let workflow_runs = workflow_runs::WorkflowRuns::start(
        workflow_services.map(|services| {
            let runner: Arc<dyn sovra_core::workflows::ActionRunner> = match services.actions {
                WorkflowActions::Runner(runner) => runner,
                WorkflowActions::BuiltIn { files } => {
                    let titles = workflow_desk.titles();
                    Arc::new(
                        workflow_actions::BuiltinActionRunner::new(
                            notifications.poster(),
                            workflow_talk.clone(),
                            artifact_library.clone(),
                            files,
                        )
                        .with_ai(Arc::new(workflow_actions::ChosenForChats {
                            chosen: models.as_ref().map(|models| models.execution.clone()),
                            otherwise: harness.clone(),
                        }))
                        .with_titles(move |workflow| titles.of(workflow)),
                    )
                }
            };
            // A step that uses a connected app goes the way a chat's call does.
            let clock = services
                .clock
                .clone()
                .unwrap_or_else(|| workflows::WorkflowClock::system(local_zone));
            let apps =
                workflow_actions::ConnectedRunner::new(mcp.caller(), mcp.workflow_actions(), clock);
            workflow_runs::BringUp {
                store: services.store,
                runner: Arc::new(workflow_actions::Runners::new(apps).with(&runner)),
                settings: services.settings,
                clock: services.clock,
                records: memory.clone(),
            }
        }),
        workflow_runs::FromTheDesk {
            reader: workflow_desk.reader(),
            run_door: workflow_desk.run_door(),
            turned_off: workflows_turned_off,
        },
        workflow_talk,
        mcp.workflow_actions(),
        workflow_door,
        events.clone(),
        &handle,
    );
    if memory.is_some() && !started_locked {
        chat_history.load();
    }
    let development = development
        .map(|config| development::DevelopmentRuntime::start(config, events.clone(), &handle));
    google.send(sovra_core::google::GoogleCommand::Load);
    notebooklm.send(sovra_core::notebooklm::NotebookLmCommand::Load);
    github.send(sovra_core::github::GitHubCommand::Load);
    microsoft.send(sovra_core::microsoft::MicrosoftCommand::Load);
    storage.send(sovra_core::storage::StorageCommand::Load);
    let (schedules, events) = schedules::SchedulesRuntime::start(
        schedule_store,
        events,
        commands_tx.clone(),
        &handle,
        schedules::Surroundings {
            zone_clock: Arc::new(local_zone),
            groups: known_groups,
            people: known_people.clone(),
            search: schedule_search_override.unwrap_or_else(|| search.clone()),
            web: models.as_ref().map_or_else(
                || tokio::sync::watch::channel(sovra_core::WebLookups::On).1,
                |models| models.web_lookups.clone(),
            ),
            skills: Arc::clone(&skills.catalog),
        },
    );
    // After the schedules runtime: a paired phone reads the schedule book through it.
    let open_chat: remote_control::OpenChat = Arc::default();
    let connector_hub = {
        let chrome_bridge = Arc::clone(&chrome_bridge);
        let events = events.clone();
        let handle_for_install = handle.clone();
        let commands_for_install = commands_tx.clone();
        connector_hub.with_installer(move |id| {
            use sovra_core::skills::ConnectorId;
            match id {
                ConnectorId::Chrome => {
                    let chrome_bridge = Arc::clone(&chrome_bridge);
                    let events = events.clone();
                    handle_for_install.spawn(async move {
                        let status = chrome_bridge.setup().await;
                        let _ = events.send(Event::Chrome(status)).await;
                    });
                    Ok(())
                }
                ConnectorId::Supabase | ConnectorId::RaspberryPi => {
                    let Some(id) = id
                        .official_plugin()
                        .map(sovra_core::plugins::OfficialPlugin::id)
                    else {
                        return Err("Official plugin not found.".to_owned());
                    };
                    commands_for_install
                        .try_send(Command::Plugins(
                            sovra_core::plugins::PluginCommand::InstallOfficial { id },
                        ))
                        .map_err(|_| "Could not start plugin installation right now.".to_owned())
                }
                ConnectorId::Google => commands_for_install
                    .try_send(Command::Google(sovra_core::google::GoogleCommand::Connect))
                    .map_err(|_| "Could not start Google sign-in right now.".to_owned()),
                ConnectorId::Microsoft => commands_for_install
                    .try_send(Command::Microsoft(
                        sovra_core::microsoft::MicrosoftCommand::Connect,
                    ))
                    .map_err(|_| "Could not start Microsoft sign-in right now.".to_owned()),
                ConnectorId::GitHub => commands_for_install
                    .try_send(Command::GitHub(sovra_core::github::GitHubCommand::Connect))
                    .map_err(|_| "Could not start GitHub sign-in right now.".to_owned()),
                ConnectorId::NotebookLm
                | ConnectorId::Storage
                | ConnectorId::Messaging
                | ConnectorId::Voice => {
                    Err("Open the computer setup page to link this service.".to_owned())
                }
            }
        })
    };
    // What a phone does with workflows works while the window is closed, and
    // building one by chat does not: the window tells the runtime which it is.
    let window_open = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let phone_workflows = remote_control::workflows::PhoneWorkflows::new(
        workflow_desk.reader(),
        workflow_desk.person(),
        workflow_runs.reader(),
        workflow_builders.clone(),
        Arc::clone(&window_open),
        handle.clone(),
    );
    let remote_control = remote_control::RemoteRuntime::start(
        remote_control,
        events.clone(),
        &handle,
        remote_control::RemoteData {
            meetings: Some(projects.meetings()),
            groups: Some(groups.summary.clone()),
            groups_runtime: Some(groups.clone()),
            artifacts: Some(artifact_library.clone()),
            files: files.clone(),
            memory: memory.clone(),
            skills: Arc::clone(&skills.catalog),
            schedules: Some(schedules.reader()),
            notifications: Some(notifications.reader()),
            agents: Some((notifications.agents(), code.sender())),
            updates: Some(updates.reader()),
            open_chat: Arc::clone(&open_chat),
            workspaces: Some(skills.workspaces.host.clone()),
            home: home_folder,
            approvals: terminal.phone_bridge(),
            messaging: Some(connections.clone()),
            connectors: Some(connector_hub.clone()),
            workflows: Some(phone_workflows.clone()),
            knowledge: Some(remote_control::knowledge::PhoneKnowledge {
                details: memory.clone(),
                changes: memory_review.changes(),
                control: memory_control.clone(),
                switch: models
                    .as_ref()
                    .map(models::ModelsRuntime::remembering_switch),
                folders: file_index.folders(),
                people: known_people,
                searcher: explorer.searcher(),
                commands: commands_tx.clone(),
            }),
            research: Some(commands_tx.clone()),
            connections: Some({
                phone_connections.attach_desk(workflow_desk.reader());
                phone_connections
            }),
            vault: vault_cipher,
            workspace_locked_or_signed_out: access_gate.flag(),
            live_attachments: live_attachments.clone(),
            playback: playback.clone(),
        },
    );
    let mut vault_runtime = {
        let auth_reload = auth.reloader();
        let chat_reload = chat_history.loader();
        let apps_unlocked = mcp.unlocked();
        let models_unlocked = models.as_ref().map(models::ModelsRuntime::unlocked);
        let links_unlocked = connections.unlocked();
        let rules_unlocked = terminal.unlocked();
        let phones_unlocked = remote_control.unlocked();
        let projects_unlocked = projects.unlocked();
        let control_unlock = memory_control.clone();
        let remote_lock = remote_control.clone_lock_notifier();
        let control_lock = memory_control.clone();
        vault::VaultRuntime::start(
            vault_startup,
            vault::VaultHooks {
                on_unlock: Arc::new(move || {
                    control_unlock.invalidate_recall();
                    apps_unlocked();
                    if let Some(models) = &models_unlocked {
                        models();
                    }
                    links_unlocked();
                    rules_unlocked();
                    phones_unlocked();
                    projects_unlocked();
                    auth_reload();
                    chat_reload();
                }),
                before_lock: chat_history.writer(),
                on_lock: Arc::new(move || {
                    control_lock.invalidate_recall();
                    remote_lock();
                }),
                gate: access_gate,
            },
            events.clone(),
            &handle,
        )
    };
    while let Ok(command) = commands.recv().await {
        tracing::debug!("command received");
        if !matches!(
            &command,
            Command::Ping
                | Command::Vault(sovra_core::VaultCommand::Load | sovra_core::VaultCommand::Lock)
        ) {
            vault_runtime.note_activity();
        }
        // Protect setup and capture too: immediately dispatched extraction must
        // not race ahead of the foreground guard owned by the spawned turn.
        let _interactive_dispatch = matches!(
            &command,
            Command::RunPrompt { .. }
                | Command::RunWithFiles { .. }
                | Command::Teams(sovra_core::teams::TeamCommand::Run { .. })
        )
        .then(model_priority::interactive);
        let turn = match &command {
            Command::RunPrompt {
                session_id,
                prompt,
                context,
            }
            | Command::RunWithFiles {
                session_id,
                prompt,
                context,
                ..
            } => Some((session_id, prompt, context.as_ref())),
            Command::Teams(sovra_core::teams::TeamCommand::Run {
                session_id,
                prompt,
                context,
                ..
            }) => Some((session_id, prompt, Some(context))),
            _ => None,
        };
        // Reject stale project messages before they can become memories of an
        // ordinary chat, even if no model is configured for this kind of turn.
        let expected_project = turn
            .and_then(|(session, _, context)| context?.expected_project().map(|id| (session, id)));
        if let Some((session_id, expected)) = expected_project
            && !projects.check_membership(session_id, expected).await
        {
            let _ = events
                .send(Event::AgentError {
                    session_id: session_id.clone(),
                    message:
                        "I couldn’t confirm this chat’s project. Open the project and try again."
                            .into(),
                })
                .await;
            continue;
        }
        // Nobody types what a task asks when it runs by itself, and what an AI wrote for a
        // group is not the person's to be remembered by.
        let captured_input = if let (Some(worker), Some((session_id, prompt, context))) =
            (&remembering, turn)
            && connections.private_access(session_id)
            && !schedules.is_unattended(session_id)
            && let current = context.and_then(sovra_core::ConversationContext::current)
            && current.is_none_or(|said| said.from.is_none())
        {
            worker.record_user(session_id, prompt, current).await
        } else {
            None
        };
        // The project composer sends RunWithFiles for attachment follow-ups.
        // Never restore those files to a project lookup that left them out.
        let inherit_files = expected_project.is_none();
        runs.retain(|_, run| !run.task.is_finished());
        while memory_taps.try_join_next().is_some() {}
        while group_looks.try_join_next().is_some() {}
        let skill_catalog = skills.catalog.read().await.clone();
        // Files stay on the session. An explicit web-search question is still
        // answered by the orchestrator, which delegates to WebSearchAgent.
        // Loading those files on the search turn would hide that delegation.
        let web_search_enabled = models.as_ref().is_none_or(|runtime| {
            runtime
                .web_search_enabled
                .load(std::sync::atomic::Ordering::Relaxed)
        });
        // Planning and building a workflow need the helper's workflow tools,
        // which answering from attached files does not have.
        let for_workflows =
            |session_id: &str, prompt: &str, context: Option<&sovra_core::ConversationContext>| {
                workflow_builders.takes(
                    session_id,
                    &skill_catalog,
                    schedules.is_unattended(session_id),
                    prompt,
                    context,
                )
            };
        let command = match command {
            Command::RunPrompt {
                session_id,
                prompt,
                context,
            } if inherit_files
                && session_files.contains_key(&session_id)
                && !for_workflows(&session_id, &prompt, context.as_ref())
                && !(web_search_enabled && skills::web_without_files(&skill_catalog, &prompt)) =>
            {
                let attachment_ids = session_files.get(&session_id).cloned().unwrap_or_default();
                Command::RunWithFiles {
                    context,
                    session_id,
                    prompt,
                    attachment_ids,
                }
            }
            Command::RunWithFiles {
                context,
                session_id,
                prompt,
                attachment_ids,
            } if for_workflows(&session_id, &prompt, context.as_ref())
                || (web_search_enabled && skills::web_without_files(&skill_catalog, &prompt)) =>
            {
                session_files.insert(session_id.clone(), attachment_ids);
                Command::RunPrompt {
                    session_id,
                    prompt,
                    context,
                }
            }
            other => other,
        };
        match command {
            Command::Code(command) => code.send(command),
            Command::Training(command) => training.send(command),
            Command::Auth(command) => auth.handle(command),
            Command::Vault(command) => vault_runtime.send(command),
            Command::Decisions(command) => auth.decisions(command),
            Command::Records(command) => auth.company_records(command),
            Command::Memory(command) => memory_review.send(command),
            Command::Skills(command) => skills.send(command),
            Command::Plugins(command) => {
                if let sovra_core::plugins::PluginCommand::InstallOfficial { id } = &command {
                    for connector in [
                        sovra_core::skills::ConnectorId::Supabase,
                        sovra_core::skills::ConnectorId::RaspberryPi,
                    ] {
                        if connector
                            .official_plugin()
                            .is_some_and(|plugin| plugin.id() == *id)
                        {
                            connector_hub.mark_installing(connector);
                        }
                    }
                }
                skills.send_plugin(command);
            }
            Command::Voice(command) => {
                if matches!(command, sovra_core::voice::VoiceCommand::Speak { .. }) {
                    media_playback.stop().await;
                }
                voice.send(command);
            }
            Command::MediaPlayback(command) => {
                let meetings = projects.meetings();
                let started = media_playback
                    .handle(
                        command,
                        &handle,
                        Some(&meetings),
                        memory.as_ref(),
                        files.as_ref(),
                    )
                    .await;
                if started {
                    voice.stop_speaking();
                }
            }
            Command::LoadMediaPreview { request_id, source } => {
                let meetings = projects.meetings();
                let artifacts = artifact_library.clone();
                let memory_opt = memory.clone();
                let files_opt = files.clone();
                let live_opt = live_attachments.clone();
                let playback_opt = media_playback.device();
                let events_out = events.clone();
                handle.spawn(async move {
                    let result = media_playback::load_media_preview(
                        source,
                        Some(&meetings),
                        Some(&artifacts),
                        memory_opt.as_ref(),
                        files_opt.as_ref(),
                        Some(&live_opt),
                        playback_opt.as_ref(),
                    )
                    .await;
                    let _ = events_out
                        .send(Event::MediaPreviewLoaded { request_id, result })
                        .await;
                });
            }
            Command::PresentInChat { session_id, item } => {
                let meetings = projects.meetings();
                let artifacts = artifact_library.clone();
                let memory_opt = memory.clone();
                let live_opt = live_attachments.clone();
                let playback_opt = media_playback.device();
                let events_out = events.clone();
                handle.spawn(async move {
                    match chat_media::validate_present_in_chat(
                        &session_id,
                        &item,
                        Some(&meetings),
                        Some(&artifacts),
                        memory_opt.as_ref(),
                        Some(&live_opt),
                        playback_opt.as_ref(),
                    )
                    .await
                    {
                        Ok(validated) => {
                            let _ = events_out
                                .send(Event::AgUiSurface {
                                    session_id,
                                    widget: sovra_core::AgUiWidget::MediaItem(validated),
                                })
                                .await;
                        }
                        Err(message) => {
                            let _ = events_out
                                .send(Event::AgentError {
                                    session_id,
                                    message,
                                })
                                .await;
                        }
                    }
                });
            }
            Command::Google(command) => google.send(command),
            Command::NotebookLm(command) => notebooklm.send(command),
            Command::GitHub(command) => github.send(command),
            Command::PhoneInstall(command) => phone_install.handle(command).await,
            Command::Storage(command) => storage.send(command),
            Command::Microsoft(command) => microsoft.send(command),
            Command::Schedule(command) => schedules.send(command),
            Command::WorkflowDesk(command) => workflow_desk.send(command),
            Command::WorkflowPlan(command) => {
                // The screens are told where the plan stands, whoever asked.
                let _ = workflow_builders.answer(command).await;
            }
            Command::Workflow(command) => workflow_runs.send(command),
            Command::FollowWorkflowRuns { runs } => workflow_runs.follow(runs),
            Command::Group(command) => match groups::live_projects::LiveShare::take(command) {
                Ok(share) => {
                    let (group, request_id) = (share.group, share.request_id);
                    if let Err(problem) = projects.share(share).await {
                        let failed = match request_id {
                            Some(request_id) => sovra_core::group::GroupEvent::ShareFailed {
                                request_id,
                                group,
                                problem,
                            },
                            None => sovra_core::group::GroupEvent::Problem(problem),
                        };
                        let _ = events.send(Event::Group(Box::new(failed))).await;
                    }
                }
                Err(command) => match *command {
                    sovra_core::group::GroupCommand::JoinLiveProject {
                        group,
                        space,
                        project_uid,
                    } => {
                        let place =
                            sovra_core::projects::SharedPlace::new(group, space, project_uid);
                        if let Err(message) = projects.join_live(place).await {
                            let problem = sovra_core::group::GroupProblem::Other(message);
                            let _ = events
                                .send(Event::Group(Box::new(
                                    sovra_core::group::GroupEvent::Problem(problem),
                                )))
                                .await;
                        }
                    }
                    other => {
                        if let Err(reply) = groups.send(other) {
                            let _ = events.send(Event::Group(reply)).await;
                        }
                    }
                },
            },
            Command::Projects(command) => projects.handle(command, &artifact_library).await,
            Command::FileIndex(command) => {
                match &command {
                    sovra_core::file_index::IndexCommand::AddRoot { path } => {
                        projects.connected(vec![path.clone()]);
                    }
                    sovra_core::file_index::IndexCommand::AddRoots { paths } => {
                        projects.connected(paths.clone());
                    }
                    _ => {}
                }
                file_index.send(command);
            }
            Command::Teams(sovra_core::teams::TeamCommand::Run {
                session_id,
                prompt,
                context,
                room,
            }) => {
                let selected = match models.as_ref() {
                    Some(models) => match models.execution.read().await.clone() {
                        models::ModelExecution::Legacy => harness.clone().map(|h| (h, None)),
                        models::ModelExecution::Selected { harness, timeout } => {
                            Some((*harness, Some(timeout)))
                        }
                        models::ModelExecution::Unavailable(message) => {
                            let _ = events
                                .send(Event::AgUiSurface {
                                    session_id: session_id.clone(),
                                    widget: sovra_core::default_llm_setup_widget(Some(&message)),
                                })
                                .await;
                            None
                        }
                    },
                    None => harness.clone().map(|h| (h, None)),
                };
                let Some((base, timeout)) = selected else {
                    let _ = events
                        .send(Event::AgUi {
                            session_id,
                            event: sovra_core::AgUiEvent::RunError {
                                message: "Connect an AI in Models so your team can answer.".into(),
                            },
                        })
                        .await;
                    continue;
                };
                let private_access = connections.private_access(&session_id);
                let turn_group = chat_groups
                    .decide(chat_group::Asked {
                        session_id: &session_id,
                        prompt: &prompt,
                        context: Some(&context),
                        private_access,
                        unattended: schedules.is_unattended(&session_id),
                        task_from: schedules.task_holds(&session_id),
                        remembers: memory_control.enabled(),
                    })
                    .await;
                let mark = turn_group.mark.clone();
                let base = base
                    .with_artifact_saver(artifact_library.saver(
                        &session_id,
                        memory_control.projects(),
                        mark.clone(),
                    ))
                    .unwrap_or(base);
                let context = context.only_with(|from| mark.may_read(Some(from)));
                let capture = memory_capture::Capture::new(Some(&context), captured_input);
                if mark.holds().is_some() {
                    capture.inputs.untracked();
                }
                let inputs = capture.inputs.clone();
                let project = projects
                    .chat(&session_id, &artifact_library, file_index.reader.as_ref())
                    .await;
                let project = turn_group.project(project);
                let memory_reader = chat_group::ChatMemory {
                    store: memory.as_ref(),
                    control: &memory_control,
                    semantics: memory_semantic.service.clone(),
                    knowledge: &groups.knowledge,
                }
                .reader(&session_id, private_access, turn_group.notes());
                let recovery = quiet_deadline::recovery(&events, &session_id);
                let base = match base
                    .with_turn_retries(&recovery)
                    .and_then(|base| base.with_reply_input_observer(inputs.clone()))
                    // Inside the memory wrapper, so the time line comes first
                    // and the evidence JSON stays last in the system text.
                    .and_then(|base| base.with_local_time(&user_zone(), now()))
                    .and_then(|base| {
                        base.with_conversation_memory(inputs.reader(memory_reader), &prompt, now())
                    })
                    .and_then(|base| {
                        base.with_chat_project(
                            project.map(|p| p as Arc<dyn sovra_core::projects::ChatProject>),
                            &prompt,
                        )
                    })
                    .and_then(|base| {
                        base.with_indexed_files(
                            memory_control
                                .projects()
                                .scoped(file_index.reader.as_ref(), Some(&session_id)),
                        )
                    }) {
                    Ok(base) => base,
                    Err(error) => {
                        let _ = events
                            .send(Event::AgUi {
                                session_id,
                                event: sovra_core::AgUiEvent::RunError {
                                    message: error.to_string(),
                                },
                            })
                            .await;
                        continue;
                    }
                };
                let google_tools = google.tools().await;
                let base = base.with_google(google_tools.as_ref()).unwrap_or(base);
                let github_tools = github.tools().await;
                let base = base.with_github(github_tools.as_ref()).unwrap_or(base);
                let microsoft_tools = microsoft.tools().await;
                let base = base
                    .with_microsoft(microsoft_tools.as_ref())
                    .unwrap_or(base);
                let notebooklm_tools = if connections.private_access(&session_id) {
                    let pages = sovra_core::chrome_helper::PagesToFetch::now(
                        web_search_enabled,
                        schedules.is_unattended(&session_id),
                        Some(&context),
                    );
                    notebooklm.tools(pages).await
                } else {
                    None
                };
                let base = base
                    .with_notebooklm(notebooklm_tools.as_ref())
                    .unwrap_or(base);
                let storage_tools = storage.tools().await;
                let base = base.with_storage(storage_tools.as_ref()).unwrap_or(base);
                let schedule_tools =
                    schedules.tools_for(&session_id, context.typed_lately(), mark.clone());
                let base = base.with_schedules(Some(&schedule_tools)).unwrap_or(base);
                let base = base.with_chat_media_provider(chat_media_provider.for_turn(mark));
                if let Some(previous) = runs.remove(&session_id) {
                    previous.interrupt(&session_id);
                    previous.task.abort();
                }
                let output = if private_access && memory_control.enabled() {
                    memory.as_ref().map_or_else(
                        || events.clone(),
                        |store| {
                            memory_capture::tap(
                                &mut memory_taps,
                                store.clone(),
                                events.clone(),
                                memory_control.clone(),
                                capture,
                            )
                        },
                    )
                } else {
                    events.clone()
                };
                chat_groups.look(&mut group_looks, turn_group);
                let run = team.with_events(output).spawn_run(
                    &handle,
                    base,
                    teams::TeamRunRequest {
                        session_id: session_id.clone(),
                        prompt,
                        history: context.team_history(),
                        recovery,
                        room,
                        timeout,
                    },
                );
                writing(&run);
                runs.insert(session_id, run);
            }
            Command::Teams(command) => team.handle(&handle, command),
            Command::Research(command) => {
                use sovra_adk::ResearchReviewAction;
                use sovra_core::ResearchCommand;
                let (key, action) = match command {
                    ResearchCommand::PauseCountdown { session_id, run_id } => {
                        ((session_id, run_id), ResearchReviewAction::PauseCountdown)
                    }
                    ResearchCommand::StartNow {
                        session_id,
                        run_id,
                        config,
                    } => ((session_id, run_id), ResearchReviewAction::StartNow(config)),
                    ResearchCommand::RegeneratePlan {
                        session_id,
                        run_id,
                        config,
                    } => (
                        (session_id, run_id),
                        ResearchReviewAction::RegeneratePlan(config),
                    ),
                    ResearchCommand::Cancel { session_id, run_id } => {
                        ((session_id, run_id), ResearchReviewAction::Cancel)
                    }
                };
                let sender = research_gates
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&key)
                    .cloned();
                if let Some(sender) = sender {
                    let _ = sender.try_send(action);
                }
            }
            Command::KnowledgeMap(request) => explorer.map(&handle, request),
            Command::FetchMapTiles { tiles } => map_tiles.fetch(&handle, tiles),
            Command::PrepareProject(request) => {
                let enabled = web_search_enabled
                    && skill_catalog
                        .find("web-search")
                        .is_some_and(|skill| skill.enabled);
                project_prep.run(&handle, request, enabled);
            }
            Command::Explore(request) => explorer.search(&handle, request),
            // A workflow that is on must be turned off before it is deleted,
            // whichever page asks, so the desk looks at every delete first.
            Command::Artifacts(sovra_core::artifacts::ArtifactCommand::Delete { id }) => {
                workflow_desk.delete_artifact(id);
            }
            Command::Artifacts(command) => artifact_library.handle(&handle, command),
            Command::Screens(command) => screens.handle(&handle, command),
            Command::Connections(command) => {
                // "Check links" asks every linked service, storage places included.
                if matches!(command, sovra_core::connections::ConnectionCommand::Refresh) {
                    storage.send(sovra_core::storage::StorageCommand::Load);
                }
                connections.handle(command);
            }
            Command::RemoteControl(command) => remote_control.send(command),
            Command::Notifications(command) => notifications.send(command),
            Command::Updates(command) => updates.send(command),
            Command::Presence(command) => {
                use sovra_core::residency::{PresenceCommand, WindowState};
                if command == PresenceCommand::Window(WindowState::Closed) {
                    projects.window_closed();
                }
                if let PresenceCommand::Window(state) = &command {
                    window_open.store(
                        *state == WindowState::Open,
                        std::sync::atomic::Ordering::SeqCst,
                    );
                }
                if let Some(presence) = &presence {
                    presence.send(command);
                }
            }
            Command::Development(command) => {
                if let Some(worker) = &development {
                    worker.send(command);
                }
            }
            Command::Mcp(command) => mcp.handle(command),
            Command::Terminal(command) => terminal.handle(command),
            Command::Files(command) => {
                if let Some(jobs) = &file_jobs {
                    jobs.send(command);
                } else if let sovra_core::files::FileCommand::Prepare { session_id, id, .. }
                | sovra_core::files::FileCommand::PreparePhoto {
                    session_id, id, ..
                }
                | sovra_core::files::FileCommand::PreparePastedImage {
                    session_id,
                    id,
                    ..
                } = command
                {
                    let _ = events
                        .send(Event::FilePrepared(sovra_core::files::FilePrepared {
                            session_id,
                            id,
                            result: Err(sovra_core::files::FileError(
                                "File reading is not available in this session.".into(),
                            )),
                        }))
                        .await;
                }
            }
            Command::RunWithFiles {
                context,
                session_id,
                prompt,
                attachment_ids,
            } => {
                let (Some(store), Some(models)) = (&files, &models) else {
                    let _ = events
                        .send(Event::AgentError {
                            session_id,
                            message: "Connect a model in Models to read your files.".into(),
                        })
                        .await;
                    continue;
                };
                if let Some(previous) = runs.remove(&session_id) {
                    previous.interrupt(&session_id);
                    previous.task.abort();
                }
                session_files.insert(session_id.clone(), attachment_ids.clone());
                let private_access = connections.private_access(&session_id);
                let turn_group = chat_groups
                    .decide(chat_group::Asked {
                        session_id: &session_id,
                        prompt: &prompt,
                        context: context.as_ref(),
                        private_access,
                        unattended: schedules.is_unattended(&session_id),
                        task_from: schedules.task_holds(&session_id),
                        remembers: memory_control.enabled(),
                    })
                    .await;
                let mark = turn_group.mark.clone();
                let context =
                    context.map(|context| context.only_with(|from| mark.may_read(Some(from))));
                let memory_reader = chat_group::ChatMemory {
                    store: memory.as_ref(),
                    control: &memory_control,
                    semantics: memory_semantic.service.clone(),
                    knowledge: &groups.knowledge,
                }
                .reader(&session_id, private_access, turn_group.notes());
                let project = if private_access {
                    projects
                        .chat(&session_id, &artifact_library, file_index.reader.as_ref())
                        .await
                } else {
                    None
                };
                let project = (turn_group.project(project))
                    .map(|project| project as Arc<dyn sovra_core::projects::ChatProject>);
                chat_groups.look(&mut group_looks, turn_group);
                let capture = memory_capture::Capture::new(context.as_ref(), captured_input);
                capture.inputs.untracked();
                let output = if connections.private_access(&session_id) && memory_control.enabled()
                {
                    memory.as_ref().map_or_else(
                        || events.clone(),
                        |store| {
                            memory_capture::tap(
                                &mut memory_taps,
                                store.clone(),
                                events.clone(),
                                memory_control.clone(),
                                capture,
                            )
                        },
                    )
                } else {
                    events.clone()
                };
                let run = files::spawn_prompt(
                    &handle,
                    files::FilePrompt {
                        messaging: connections.messaging(&session_id),
                        artifact_saver: if connections.private_access(&session_id) {
                            Some(artifact_library.saver(
                                &session_id,
                                memory_control.projects(),
                                mark,
                            ))
                        } else {
                            None
                        },
                        google: google.tools().await,
                        github: github.tools().await,
                        notebooklm: if connections.private_access(&session_id) {
                            let pages = sovra_core::chrome_helper::PagesToFetch::now(
                                web_search_enabled,
                                schedules.is_unattended(&session_id),
                                context.as_ref(),
                            );
                            notebooklm.tools(pages).await
                        } else {
                            None
                        },
                        microsoft: microsoft.tools().await,
                        storage: storage.tools().await,
                        terminal: if connections.private_access(&session_id) {
                            let by_itself = schedules.is_unattended(&session_id);
                            terminal.access(&session_id, by_itself && !web_search_enabled)
                        } else {
                            None
                        },
                        context,
                        session_id: session_id.clone(),
                        prompt,
                        ids: attachment_ids,
                        store: store.clone(),
                        skills: skill_catalog.clone(),
                        skill_resources: skills.resources.clone(),
                        indexed_files: memory_control
                            .projects()
                            .scoped(file_index.reader.as_ref(), Some(&session_id)),
                        memory_reader,
                        project,
                        models: models.file_models.clone(),
                        events: output,
                        web_search_enabled,
                        search: search.clone(),
                    },
                );
                writing(&run);
                runs.insert(session_id, run);
            }
            Command::Models(command) => {
                if let Some(models) = &models {
                    models.send(command);
                } else {
                    let _ = events
                        .send(Event::Models(sovra_core::models::ModelEvent::Error(
                            "Model connections are unavailable in this runtime.".into(),
                        )))
                        .await;
                }
            }
            Command::LoadChatHistory => {
                chat_history.load();
            }
            Command::ConversationShown { session_id } => {
                *open_chat
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session_id);
            }
            Command::SaveChatThread { thread } => {
                if let Some(message) = thread
                    .messages
                    .iter()
                    .rev()
                    .find(|message| !message.attachments.is_empty())
                {
                    session_files.insert(
                        thread.id.clone(),
                        message
                            .attachments
                            .iter()
                            .map(|file| file.id.clone())
                            .collect(),
                    );
                }
                chat_history.save(thread);
            }
            Command::SaveChatStep { thread } => chat_history.save_step(thread),
            Command::DeleteChatThread { session_id } => {
                session_files.remove(&session_id);
                live_attachments.remove_chat(&session_id);
                // The chat's Raspberry Pi choice goes with it.
                mcp.forget_session(&session_id);
                workflow_builders.forget(&session_id);
                chat_history.delete(session_id);
            }
            Command::UpdateRouting {
                mode,
                backend,
                global_model,
            } => {
                routing_config.mode = mode;
                routing_config.backend = backend;
                routing_config.global_model = global_model;
            }
            Command::SetSpecialistModel {
                specialist_id,
                model_override,
                preferred_tier,
            } => {
                if let Some(agent) = specialists.iter_mut().find(|a| a.id == specialist_id) {
                    agent.model_override = model_override;
                    agent.preferred_tier = preferred_tier;
                }
            }
            Command::SimulateRoute { prompt } => {
                spawn_route_simulation(
                    &handle,
                    routing_config.clone(),
                    specialists.clone(),
                    prompt,
                    events.clone(),
                );
            }
            Command::Ping => {
                if events.send(Event::Pong).await.is_err() {
                    return;
                }
            }
            Command::Chrome(sovra_core::chrome_helper::ChromeCommand::Prepare) => {
                connector_hub.mark_installing(sovra_core::skills::ConnectorId::Chrome);
                let events = events.clone();
                let chrome_bridge = Arc::clone(&chrome_bridge);
                handle.spawn(async move {
                    let status = chrome_bridge.setup().await;
                    let _ = events.send(Event::Chrome(status)).await;
                });
            }
            Command::RunPrompt {
                session_id,
                prompt,
                context,
            } => {
                let private_access = connections.private_access(&session_id);
                let project = if private_access {
                    projects
                        .chat(&session_id, &artifact_library, file_index.reader.as_ref())
                        .await
                } else {
                    None
                };
                if let Some(expected) = context
                    .as_ref()
                    .and_then(sovra_core::ConversationContext::expected_project)
                    && project.as_ref().is_none_or(|p| !p.belongs_to(expected))
                {
                    let _ = events
                        .send(Event::AgentError {
                            session_id,
                            message: "This chat’s project changed. Open the project and try again."
                                .into(),
                        })
                        .await;
                    continue;
                }
                if !schedules.is_unattended(&session_id)
                    && sovra_core::channel_of_session(&session_id).is_none()
                    && let Some(project) = &project
                    && let Some(request) = project.asked(&prompt)
                {
                    if let Some(previous) = runs.remove(&session_id) {
                        previous.interrupt(&session_id);
                        previous.task.abort();
                    }
                    let mark = chat_groups.project_answers(&session_id, context.as_ref());
                    let run = project.local(request, mark.await, &handle, &events);
                    writing(&run);
                    runs.insert(session_id, run);
                    continue;
                }
                let turn_group = chat_groups
                    .decide(chat_group::Asked {
                        session_id: &session_id,
                        prompt: &prompt,
                        context: context.as_ref(),
                        private_access,
                        unattended: schedules.is_unattended(&session_id),
                        task_from: schedules.task_holds(&session_id),
                        remembers: memory_control.enabled(),
                    })
                    .await;
                let (notes, lender) = (turn_group.notes(), turn_group.lender);
                let mark = turn_group.mark.clone();
                let project = turn_group.project(project);
                let context =
                    context.map(|context| context.only_with(|from| mark.may_read(Some(from))));
                // With a chat model ready (the usual case) the AI is chosen by
                // difficulty in the prompt's own task: sorting a message can
                // take over a second, and Stop and every other command would
                // wait behind it here. The chat model is what that task falls
                // back to. Only with no chat model is the choice made here,
                // where a free computer in the group can be asked instead.
                let chat = match &models {
                    Some(models) => Some(models.execution.read().await.clone()),
                    None => None,
                };
                let (selected, timeout, router) = if let Some(models) = &models
                    && let Some(models::ModelExecution::Selected { harness, timeout }) = &chat
                {
                    (
                        Some(harness.as_ref().clone()),
                        Some(*timeout),
                        Some(models.router()),
                    )
                } else if let (Some(models), Some(chat)) = (&models, chat) {
                    let execution = models.route(&prompt).await.unwrap_or(chat);
                    let (selected, timeout) = match execution {
                        models::ModelExecution::Legacy => match harness.clone() {
                            Some(harness) => (Some(harness), None),
                            None if project.is_none() => (
                                group_harness(&groups, &agent_config, lender).await.ok(),
                                None,
                            ),
                            None => (None, None),
                        },
                        models::ModelExecution::Selected { harness, timeout } => {
                            (Some(*harness), Some(timeout))
                        }
                        models::ModelExecution::Unavailable(message) => {
                            // No AI here: a free computer in the group may answer instead.
                            let helper = if project.is_none() {
                                group_harness(&groups, &agent_config, lender).await
                            } else {
                                Err(groups::NoLender::SwitchedOff)
                            };
                            match helper {
                                Ok(helper) => (Some(helper), None),
                                Err(none) => {
                                    let asked = if schedules.is_unattended(&session_id) {
                                        groups::AskedBy::Task
                                    } else if private_access {
                                        groups::AskedBy::Person
                                    } else {
                                        groups::AskedBy::SomebodyElse
                                    };
                                    let hint = none.hint(asked);
                                    // The chat window never sees what belongs to a linked
                                    // chat, so Connections says it.
                                    if let (groups::AskedBy::SomebodyElse, Some(hint)) =
                                        (asked, hint)
                                    {
                                        let _ = events
                                            .send(Event::Connections(
                                                sovra_core::ConnectionEvent::Notice(format!(
                                                    "Could not answer a message: {hint}"
                                                )),
                                            ))
                                            .await;
                                    }
                                    let message = hint.map_or(message, str::to_owned);
                                    // A scheduled run with no AI did nothing; record it as
                                    // not finished before the completion below could count
                                    // it as a success.
                                    schedules.run_finished(
                                        session_id.clone(),
                                        false,
                                        Some(message.clone()),
                                    );
                                    let _ = events
                                        .send(Event::AgUiSurface {
                                            session_id: session_id.clone(),
                                            widget: sovra_core::default_llm_setup_widget(Some(
                                                &message,
                                            )),
                                        })
                                        .await;
                                    let _ = events.send(Event::AgentCompleted { session_id }).await;
                                    continue;
                                }
                            }
                        }
                    };
                    (selected, timeout, None)
                } else {
                    match harness.clone() {
                        Some(harness) => (Some(harness), None, None),
                        None if project.is_none() => {
                            let helper = group_harness(&groups, &agent_config, lender).await;
                            (helper.ok(), None, None)
                        }
                        None => (None, None, None),
                    }
                };
                let memory_enabled = models
                    .as_ref()
                    .is_none_or(|m| m.memory_enabled.load(std::sync::atomic::Ordering::Relaxed));
                let web_search_enabled = models.as_ref().is_none_or(|m| {
                    m.web_search_enabled
                        .load(std::sync::atomic::Ordering::Relaxed)
                });
                let capture = memory_capture::Capture::new(context.as_ref(), captured_input);
                if mark.holds().is_some() {
                    capture.inputs.untracked();
                }
                let inputs = capture.inputs.clone();
                let events = if memory_enabled && connections.private_access(&session_id) {
                    memory.as_ref().map_or_else(
                        || events.clone(),
                        |store| {
                            memory_capture::tap(
                                &mut memory_taps,
                                store.clone(),
                                events.clone(),
                                memory_control.clone(),
                                capture,
                            )
                        },
                    )
                } else {
                    events.clone()
                };
                if let Some(previous) = runs.remove(&session_id) {
                    previous.interrupt(&session_id);
                    previous.task.abort();
                }
                let google_tools = if private_access {
                    google.tools().await
                } else {
                    None
                };
                let github_tools = if private_access {
                    github.tools().await
                } else {
                    None
                };
                let microsoft_tools = if private_access {
                    microsoft.tools().await
                } else {
                    None
                };
                let notebooklm_tools = if private_access {
                    let pages = sovra_core::chrome_helper::PagesToFetch::now(
                        web_search_enabled,
                        schedules.is_unattended(&session_id),
                        context.as_ref(),
                    );
                    notebooklm.tools(pages).await
                } else {
                    None
                };
                let storage_tools = if private_access {
                    storage.tools().await
                } else {
                    None
                };
                // The workflow tools need what is true of this chat's plan and
                // workflow as the turn begins, so the prompt's task adds them.
                let workflows = if private_access {
                    workflow_builders.for_turn(
                        &session_id,
                        &skill_catalog,
                        schedules.is_unattended(&session_id),
                        &prompt,
                        context.as_ref(),
                        mark.clone(),
                    )
                } else {
                    None
                };
                // Gives whichever AI answers the owner's own tools. Applied in
                // the prompt's task, once the AI is chosen.
                let equip: Equip = if private_access {
                    let projects = memory_control.projects();
                    let saver = artifact_library.saver(&session_id, projects, mark.clone());
                    let screen_maker = screens.maker(mark.clone());
                    let by_itself = schedules.is_unattended(&session_id);
                    let terminal_access =
                        terminal.access(&session_id, by_itself && !web_search_enabled);
                    // Without the chat's context nobody can say who typed the message.
                    let typed = (context.as_ref())
                        .map_or(&[][..], sovra_core::ConversationContext::typed_lately);
                    let schedule_tools = schedules.tools_for(&session_id, typed, mark.clone());
                    let observer = inputs.clone();
                    let may_use_chrome = sovra_core::chrome_helper::may_use_chrome(
                        web_search_enabled,
                        by_itself,
                        context.as_ref(),
                    );
                    let chrome_control = may_use_chrome.then(|| {
                        chrome_window.clone().unwrap_or_else(|| {
                            Arc::new(chrome::SessionChromeControl::new(
                                Arc::clone(&chrome_bridge),
                                session_id.clone(),
                                events.clone(),
                                files.clone(),
                                live_attachments.clone(),
                            ))
                        })
                    });
                    let screen_search = web_search_enabled.then(|| search.clone());
                    let media_provider = chat_media_provider.for_turn(mark);
                    Box::new(move |base: AdkHarness| {
                        let base = base.with_artifact_saver(saver).unwrap_or(base);
                        let base = base
                            .with_screens(&screen_maker, screen_search.as_ref())
                            .unwrap_or(base);
                        let base = base.with_google(google_tools.as_ref()).unwrap_or(base);
                        let base = base.with_github(github_tools.as_ref()).unwrap_or(base);
                        let base = base
                            .with_microsoft(microsoft_tools.as_ref())
                            .unwrap_or(base);
                        let base = base
                            .with_notebooklm(notebooklm_tools.as_ref())
                            .unwrap_or(base);
                        let base = base.with_storage(storage_tools.as_ref()).unwrap_or(base);
                        let base = match terminal_access {
                            Some(access) => base.with_terminal(access).unwrap_or(base),
                            None => base,
                        };
                        let base = match chrome_control {
                            Some(window) => base.with_chrome(window).unwrap_or(base),
                            None => base,
                        };
                        let base = base.with_schedules(Some(&schedule_tools)).unwrap_or(base);
                        let base = base.with_chat_media_provider(media_provider);
                        base.with_reply_input_observer(observer).unwrap_or(base)
                    })
                } else {
                    Box::new(|base| base)
                };
                chat_groups.look(&mut group_looks, turn_group);
                let run = spawn_prompt(
                    &handle,
                    PromptJob {
                        private_access,
                        context,
                        harness: selected,
                        router,
                        equip,
                        workflows,
                        session_id: session_id.clone(),
                        prompt,
                        events,
                        timeout,
                        routing: routing_config.clone(),
                        specialists: specialists.clone(),
                        web_search_enabled,
                        search: search.clone(),
                        skills: skill_catalog.clone(),
                        skill_resources: skills.resources.clone(),
                        project: project.map(|p| p as Arc<dyn sovra_core::projects::ChatProject>),
                        indexed_files: if private_access {
                            memory_control
                                .projects()
                                .scoped(file_index.reader.as_ref(), Some(&session_id))
                        } else {
                            None
                        },
                        messaging: connections.messaging(&session_id),
                        remote_tools: if private_access {
                            let mut offers = mcp.offers_for(&session_id);
                            offers.extend(code_tools.offers());
                            offers
                        } else {
                            Vec::new()
                        },
                        remote_caller: Arc::new(plugins::code::ToolRouter {
                            tried: Some(screens.tried()),
                            services: mcp.caller(),
                            code: Arc::clone(&code_tools),
                            handle: handle.clone(),
                        }),
                        approvals: terminal.approval_watch(),
                        pi_deployment: if private_access {
                            mcp.pi_deployment(&session_id)
                        } else {
                            None
                        },
                        memory_reader: inputs.reader(
                            chat_group::ChatMemory {
                                store: memory.as_ref(),
                                control: &memory_control,
                                semantics: memory_semantic.service.clone(),
                                knowledge: &groups.knowledge,
                            }
                            .reader(&session_id, private_access, notes),
                        ),
                        unattended: schedules.is_unattended(&session_id)
                            || sovra_core::channel_of_session(&session_id).is_some(),
                        research_preferences: if let Some(models) = &models {
                            models.research_preferences.read().await.clone()
                        } else {
                            sovra_core::ResearchPreferences::default()
                        },
                        research_save_hook: models
                            .as_ref()
                            .map(models::ModelsRuntime::save_research_hook),
                        research_web_search: models
                            .as_ref()
                            .map(models::ModelsRuntime::web_search_allowed),
                        research_team: team.clone(),
                        research_gates: Arc::clone(&research_gates),
                    },
                );
                writing(&run);
                runs.insert(session_id, run);
            }
            Command::InterruptSession { session_id } => {
                schedules.run_finished(
                    session_id.clone(),
                    false,
                    Some("Stopped before it finished.".to_owned()),
                );
                let cancelled: Vec<_> = {
                    let mut gates = research_gates
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let keys: Vec<_> = gates
                        .keys()
                        .filter(|(sid, _)| sid == &session_id)
                        .cloned()
                        .collect();
                    keys.into_iter()
                        .filter_map(|key| gates.remove(&key))
                        .collect()
                };
                for sender in cancelled {
                    let _ = sender.try_send(sovra_adk::ResearchReviewAction::Cancel);
                }
                if let Some(run) = runs.remove(&session_id) {
                    run.interrupt(&session_id);
                    run.task.abort();
                    tracing::info!(%session_id, "session interrupted");
                }
            }
            Command::GenerateChatTitle {
                session_id,
                prompt,
                reply,
            } => {
                let selected = if let Some(models) = &models {
                    match models.execution.read().await.clone() {
                        models::ModelExecution::Legacy => harness.clone(),
                        models::ModelExecution::Selected { harness, .. } => Some(*harness),
                        models::ModelExecution::Unavailable(_) => None,
                    }
                } else {
                    harness.clone()
                };
                if let Some(adk) = selected {
                    let events = events.clone();
                    drop(handle.spawn(async move {
                        let _ = tokio::time::timeout(
                            std::time::Duration::from_secs(15),
                            adk.generate_title(&session_id, &prompt, &reply, &events),
                        )
                        .await;
                    }));
                } else {
                    let fallback = sovra_core::derive_chat_title(&prompt);
                    if !fallback.is_empty() && fallback != sovra_core::NEW_CHAT_TITLE {
                        let _ = events
                            .send(Event::ChatTitleGenerated {
                                session_id,
                                title: fallback,
                            })
                            .await;
                    }
                }
            }
            Command::Shutdown => break,
        }
    }
    // Written beside everything else that stops: Sovra may be closed for it before the
    // chats have their turn below.
    chat_history.write_now();
    if let Some(presence) = &presence {
        presence.stopping();
    }
    for (session, run) in runs {
        run.interrupt(&session);
        run.task.abort();
    }
    drop(project_prep);
    media_playback.stop().await;
    voice.stop().await;
    code.stop().await;
    training.stop().await;
    screens.stop();
    // What a phone asked for first: it asks the runs, the desk and the plans.
    phone_workflows.stop().await;
    // Then the runs: a run asks the desk for its version of the workflow.
    workflow_runs.stop().await;
    // A draft that is being made still asks the desk.
    workflow_builders.stop().await;
    // Before the library: a change being saved goes through it.
    workflow_desk.stop().await;
    artifact_library.stop().await;
    memory_taps.abort_all();
    while memory_taps.join_next().await.is_some() {}
    group_looks.abort_all();
    while group_looks.join_next().await.is_some() {}
    if let Some(worker) = &mut remembering {
        worker.stop().await;
    }
    memory_review.stop().await;
    memory_semantic.stop().await;
    chat_history.stop().await;
    projects.stop().await;
    file_index.stop().await;
    remote_control.stop().await;
    if let Some(worker) = development {
        worker.stop().await;
    }
    mcp.stop().await;
    auth.stop().await;
    groups.stop().await;
    vault_runtime.stop().await;
    if let Some(presence) = presence {
        presence.close().await;
    }
    tracing::info!("runtime stopped");
}

fn spawn_route_simulation(
    handle: &tokio::runtime::Handle,
    routing: RoutingConfig,
    specialists: Vec<SpecialistAgentSpec>,
    prompt: String,
    events: Sender<Event>,
) {
    drop(handle.spawn(async move {
        let evaluation = evaluate_routing(
            &routing,
            &specialists,
            &prompt,
            None,
            sovra_core::DecisionBackend::EmbeddedHeuristic,
        );
        let _ = events
            .send(Event::RouteEvaluated {
                evaluation: Box::new(evaluation),
            })
            .await;
    }));
}

async fn open_memory(factory: Option<MemoryFactory>) -> Option<Arc<dyn MemoryStore>> {
    let store = match factory {
        Some(build) => match build().await {
            Ok(store) => store,
            Err(error) => {
                tracing::error!(%error, "failed to open the memory store; continuing without memory");
                return None;
            }
        },
        None => return None,
    };
    if let Err(error) = store.health().await {
        tracing::error!(%error, "memory store failed its health check; continuing without memory");
        return None;
    }
    Some(store)
}

/// This computer's time zone, with its name and daylight-saving rules. Read
/// fresh each time so a change of zone is seen while the app stays open.
/// `None` when the zone cannot be found, rather than a silent guess of UTC.
/// On Windows the system zone is mapped to its IANA name and the bundled zone
/// database is used, so the rules are the same on every platform.
pub(crate) fn local_zone() -> Option<sovra_core::LocalZone> {
    jiff::tz::TimeZone::try_system()
        .ok()
        .map(sovra_core::LocalZone::new)
}

/// This computer's zone, for the AI's sense of "today" and for dates that
/// fall due on the person's clock; UTC marked as a stand-in when the system
/// will not say.
pub(crate) fn user_zone() -> sovra_core::LocalZone {
    local_zone().unwrap_or_else(|| sovra_core::LocalZone::unknown(0))
}

fn now() -> Timestamp {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Timestamp(millis)
}

fn build_harness(agent_config: &AgentConfig) -> Option<AdkHarness> {
    if !agent_config.has_api_key() {
        tracing::debug!("no Gemini API key configured; ADK harness waiting for credentials");
        return None;
    }
    match AdkHarness::from_gemini_config(agent_config) {
        Ok(harness) => Some(harness),
        Err(error) => {
            tracing::warn!(%error, "failed to initialize ADK Gemini harness");
            None
        }
    }
}

struct ActiveRun {
    harness: Arc<std::sync::RwLock<Option<AdkHarness>>>,
    task: tokio::task::JoinHandle<()>,
}

impl ActiveRun {
    fn interrupt(&self, session_id: &str) {
        let guard = self
            .harness
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(harness) = guard.as_ref() {
            harness.interrupt(session_id);
        }
    }
}

/// Adds the tools a turn may use to the AI that answers it.
type Equip = Box<dyn FnOnce(AdkHarness) -> AdkHarness + Send>;

/// Active deep-research review channels keyed by `(session_id, run_id)`.
type ResearchGates = Arc<
    std::sync::Mutex<
        std::collections::HashMap<(String, String), Sender<sovra_adk::ResearchReviewAction>>,
    >,
>;

struct PromptJob {
    private_access: bool,
    /// Where to look up the project this chat is in; `None` for other senders.
    project: Option<Arc<dyn sovra_core::projects::ChatProject>>,
    context: Option<sovra_core::ConversationContext>,
    memory_reader: Option<Arc<dyn sovra_core::MemoryReader>>,
    /// The AI that answers, unless `router` picks another for this message.
    harness: Option<AdkHarness>,
    /// Chooses the AI by the message's difficulty, in the prompt's own task.
    router: Option<models::Router>,
    equip: Equip,
    /// The workflow tools of this turn, when this chat's helper has them.
    workflows: Option<workflow_builder::WorkflowTurn>,
    session_id: String,
    prompt: String,
    events: Sender<Event>,
    timeout: Option<std::time::Duration>,
    routing: RoutingConfig,
    specialists: Vec<SpecialistAgentSpec>,
    web_search_enabled: bool,
    search: SearchClient,
    skills: Arc<sovra_core::skills::SkillCatalog>,
    skill_resources: Option<Arc<dyn sovra_core::skills::SkillResources>>,
    indexed_files: Option<Arc<dyn sovra_core::file_index::IndexedFiles>>,
    messaging: Option<Arc<dyn sovra_core::communications::MessagingAccess>>,
    remote_tools: Vec<sovra_core::mcp::ToolOffer>,
    remote_caller: Arc<plugins::code::ToolRouter>,
    approvals: terminal::ApprovalWatch,
    pi_deployment: Option<Arc<dyn sovra_core::raspberry_pi::PiDeployment>>,
    /// A scheduled task, or a chat on a linked phone service, cannot click a choice.
    unattended: bool,
    research_preferences: sovra_core::ResearchPreferences,
    research_save_hook: Option<sovra_adk::SaveResearchPreferencesHook>,
    /// Asked again when a plan that waited for the person is about to start.
    research_web_search: Option<sovra_adk::WebSearchAllowed>,
    research_team: teams::TeamRuntime,
    research_gates: ResearchGates,
}

fn spawn_prompt(handle: &tokio::runtime::Handle, job: PromptJob) -> ActiveRun {
    let PromptJob {
        private_access,
        project,
        mut context,
        memory_reader,
        harness,
        router,
        equip,
        workflows,
        session_id,
        prompt,
        events,
        timeout,
        routing,
        specialists,
        web_search_enabled,
        search,
        skills,
        skill_resources,
        indexed_files,
        messaging,
        remote_tools,
        remote_caller,
        approvals,
        pi_deployment,
        unattended,
        research_preferences,
        research_save_hook,
        research_web_search,
        research_team,
        research_gates,
    } = job;
    let asking = {
        let session_id = session_id.clone();
        move || approvals.waiting_on_person(&session_id)
    };
    let slot = Arc::new(std::sync::RwLock::new(harness.clone()));
    let harness_slot = Arc::clone(&slot);
    let interactive = model_priority::interactive();
    let runtime = handle.clone();
    let task = handle.spawn(async move {
        let _interactive = interactive;
        // A plan's card says that the helper is building its workflow for as
        // long as this is held, whichever way this reply ends.
        let writing = match &workflows {
            Some(turn) => Some(turn.writing().await),
            None => None,
        };
        // The message as it was typed decides its difficulty, or the plan when
        // the message only says to build it. A tier that has no AI ready
        // leaves the message with the chat model.
        let judged = workflows
            .as_ref()
            .and_then(workflow_builder::WorkflowTurn::judged_by)
            .unwrap_or_else(|| prompt.clone());
        let (harness, timeout) = match router {
            Some(router) => match router.route(&judged).await {
                Some(models::ModelExecution::Selected { harness, timeout }) => {
                    (Some(*harness), Some(timeout))
                }
                Some(models::ModelExecution::Legacy | models::ModelExecution::Unavailable(_))
                | None => (harness, timeout),
            },
            None => (harness, timeout),
        };
        let recovery = quiet_deadline::recovery(&events, &session_id);
        let waiting = || asking() || recovery.waiting();
        // What the person wrote after the shortcut is the message.
        let described = workflows
            .as_ref()
            .and_then(|turn| turn.words().map(str::to_owned));
        let (skill, prompt) = match if let Some(words) = described {
            Ok((None, words))
        } else if private_access {
            skills::resolve(&skills, &prompt)
        } else {
            Ok((None, prompt.clone()))
        } {
            Ok(resolved) => resolved,
            Err(error) => {
                let _ = events.send(Event::AgentError { session_id, message: error.to_string() }).await;
                return;
            }
        };
        let deep_research = skill.as_ref().is_some_and(|skill| {
            sovra_core::is_deep_research_skill(&skill.name)
                || sovra_core::skill_requests_deep_research(&skill.tools)
        });
        let harness = match harness
            .map(|base| {
                if deep_research {
                    base.for_research(&recovery)
                } else {
                    base.with_turn_retries(&recovery)
                }
            })
            .transpose()
        {
            Ok(harness) => harness.map(|base| {
                // Borrowed group AI turns must never receive owner tools (terminal,
                // files, connectors, schedules, screens) or personal memory.
                if base.is_borrowed_group_llm() {
                    base
                } else {
                    equip(base)
                }
            }),
            Err(error) => {
                let _ = events.send(Event::AgentError { session_id, message: error.to_string() }).await;
                return;
            }
        };
        let builds = workflows.as_ref().is_some_and(workflow_builder::WorkflowTurn::builds);
        let about_a_workflow = workflows
            .as_ref()
            .is_some_and(workflow_builder::WorkflowTurn::about_a_workflow);
        // What answers a message a workflow was tried for and could not be made of.
        let mut otherwise = None;
        let harness = match (harness, &workflows) {
            (Some(base), Some(turn)) => {
                if builds && !base.can_build_workflows() {
                    let _ = events
                        .send(Event::AgentError {
                            session_id,
                            message: turn.needs_tools().into(),
                        })
                        .await;
                    return;
                }
                turn.made_ready().await;
                let facts = turn.facts().await;
                // The chat still reads as if what the person undid were wanted.
                if facts.changes().is_some_and(|workflow| workflow.undone) {
                    context = context.map(sovra_core::ConversationContext::without_what_was_said);
                }
                if facts.gives_way && private_access {
                    // Without the request it is a message like any other.
                    otherwise = base
                        .with_workflow_builder(&turn.port(), &facts.without_the_request())
                        .ok();
                }
                match base.with_workflow_builder(&turn.port(), &facts) {
                    Ok(equipped) => Some(equipped),
                    // `base` has every other tool, and this turn is to have none of them.
                    Err(error) if facts.only_workflows() => {
                        let _ = events
                            .send(Event::AgentError {
                                session_id,
                                message: error.to_string(),
                            })
                            .await;
                        return;
                    }
                    Err(_) => Some(base),
                }
            }
            (harness, _) => harness,
        };
        let (events, _helper_turn) = plugins::code::CodeTools::watch_helper_turn(
            &runtime,
            events,
            Arc::clone(&remote_caller.code),
            session_id.clone(),
            skill.as_ref().map(|skill| skill.name.clone()),
        );
        // Record that a turn started. The words themselves are not the mining
        // history, and private reasoning is not stored.
        remote_caller.code.note_agent_turn(&session_id);
        if let Some(skill) = skill.as_ref()
            && let Some(plugin_id) = skill
                .metadata
                .get(sovra_core::plugins::PLUGIN_METADATA_KEY)
        {
            remote_caller
                .code
                .note_instruction(&session_id, plugin_id, &skill.name);
        }
        // A coding shortcut, or a private chat that asks to build or change
        // something, writes files. Explanations stay on the chat path.
        let coding_enabled = skills
            .find(sovra_core::CODING_SKILL)
            .is_some_and(|coding_skill| coding_skill.enabled);
        let (skill_name, skill_tools) = match skill.as_ref() {
            Some(skill) => (Some(skill.name.as_str()), skill.tools.as_slice()),
            None => (None, [].as_slice()),
        };
        let about_it = workflows.as_ref().is_some_and(workflow_builder::WorkflowTurn::about_it);
        let documents_only=!builds && !about_it && project.is_some() && (skill.as_ref().is_some_and(|s|s.name=="search-files") || (skill.is_none() && sovra_core::projects::documents_only(&prompt)));
        let coding = !documents_only && !about_a_workflow && sovra_core::starts_coding_run(
            skill_name,
            skill_tools,
            coding_enabled,
            private_access,
            &prompt,
        );
        let evaluation = evaluate_routing(
            &routing,
            &specialists,
            &prompt,
            None,
            sovra_core::DecisionBackend::EmbeddedHeuristic,
        );
        if events
            .send(Event::RouteEvaluated {
                evaluation: Box::new(evaluation),
            })
            .await
            .is_err()
        {
            return;
        }
        let Some(base) = harness else {
            let _ = events
                .send(Event::AgentError {
                    session_id,
                    message:
                        "Gemini API key is not configured (set GEMINI_API_KEY or GOOGLE_API_KEY)"
                            .to_owned(),
                })
                .await;
            return;
        };
        // A linked chat is unattended too, and somebody waits for its answer.
        let by_itself = unattended && sovra_core::channel_of_session(&session_id).is_none();
        let needs_web = if by_itself && !web_search_enabled {
            sovra_core::TaskNeedsWeb::of(&prompt, skill.as_ref())
        } else {
            sovra_core::TaskNeedsWeb::No
        };
        if needs_web == sovra_core::TaskNeedsWeb::Yes {
            let message = sovra_core::TASK_NEEDS_WEB_SEARCH.to_owned();
            let _ = events.send(Event::AgentError { session_id, message }).await;
            return;
        }
        // Every turn is the orchestrator. The setting only adds or removes
        // WebSearchAgent; it does not replace the parent with that specialist.
        // Deep research always needs web search for its parallel goal helpers.
        if deep_research && !web_search_enabled {
            let _ = events
                .send(Event::AgUi {
                    session_id,
                    event: sovra_core::AgUiEvent::RunError {
                        message: "Deep research needs web search. Turn on Web search in Settings under Memory & tools.".into(),
                    },
                })
                .await;
            return;
        }
        let borrowed_group_llm = base.is_borrowed_group_llm();
        // Everything this message comes with. Called again for `otherwise`.
        let put_together = |base: AdkHarness| -> Result<AdkHarness, sovra_adk::Error> {
            if borrowed_group_llm {
                // Privacy boundary: borrowed group turns send text-only conversation
                // turns to the peer computer — never personal memories, about_you,
                // indexed files, messaging channels, skills, or remote tools.
                return base
                    .without_web_search()?
                    .with_local_time(&user_zone(), now());
            }
            let base = if private_access {
                base
            } else {
                base.for_untrusted_sender()?
            };
            let adk = if web_search_enabled {
                base.with_web_search(search.clone())?
            } else {
                base.without_web_search()?
            };
            if documents_only && let Some(scope) = project.clone() {
                return adk.with_linked_documents(scope, indexed_files.clone());
            }
            let mut adk = adk
                .with_working_context(context.as_ref())?
                .with_local_time(&user_zone(), now())?
                .with_chat_project(project.clone(), &prompt)?
                .with_conversation_memory(memory_reader.clone(), &prompt, now())?
                .with_indexed_files(indexed_files.clone())?
                .with_messaging(messaging.clone())?;
            if private_access {
                adk = adk.with_skill_library(skills.clone(), skill_resources.clone())?;
            }
            // Dedicated runs skip the specialist procedure.
            if !deep_research && !coding && let Some(skill) = &skill {
                adk = adk.with_skill(skill)?;
            }
            if remote_tools.is_empty() {
                Ok(adk)
            } else {
                adk.with_remote_tools(&remote_tools, Arc::clone(&remote_caller))
            }
        };
        let adk = match put_together(base) {
            Ok(adk) => adk,
            Err(error) => {
                let _ = events.send(Event::AgentError { session_id, message: error.to_string() }).await;
                return;
            }
        };
        {
            let mut guard = harness_slot
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = Some(adk.clone());
        }
        if deep_research {
            let run_id = sovra_adk::new_research_run_id();
            let team_members = research_team.snapshot().await;
            let available_helpers = sovra_core::available_research_helpers(&team_members);
            let (actions_tx, actions_rx) = async_channel::bounded(8);
            let gate_key = (session_id.clone(), run_id.clone());
            if !unattended && research_preferences.countdown_secs != Some(0) {
                research_gates
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(gate_key.clone(), actions_tx);
            }
            let turn = sovra_adk::DeepResearchTurn {
                session_id: session_id.clone(),
                run_id,
                prompt,
                unattended,
                preferences: research_preferences,
                available_helpers,
                review_actions: (!unattended).then_some(actions_rx),
                on_save_preferences: research_save_hook,
                web_search_allowed: research_web_search,
            };
            // A quiet helper must never discard another helper's completed work.
            let sleep: sovra_adk::RetrySleep = Arc::new(|delay| Box::pin(tokio::time::sleep(delay)));
            adk.run_deep_research(&turn, &events, &sleep).await;
            research_gates
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&gate_key);
            return;
        }
        if coding {
            let turn = sovra_adk::OpenCodeTurn {
                session_id: session_id.clone(),
                run_id: sovra_adk::new_opencode_run_id(),
                prompt,
            };
            if let Some(timeout) = timeout {
                let (relay, relayed) = quiet_deadline::relay();
                let run = adk.run_opencode_for_pi(&turn, &relay, pi_deployment);
                if Box::pin(quiet_deadline::forward(run, &relayed, &events, timeout, &waiting)).await.is_err() {
                    adk.interrupt(&session_id);
                    let _ = events
                        .send(Event::AgUi {
                            session_id,
                            event: sovra_core::AgUiEvent::RunError {
                                message: "Coding timed out. Increase the connection timeout or try a smaller request.".into(),
                            },
                        })
                        .await;
                }
            } else {
                adk.run_opencode_for_pi(&turn, &events, pi_deployment).await;
            }
            return;
        }
        let run = async |adk: &AdkHarness, events: &Sender<Event>| {
            let Some(timeout) = timeout else {
                return adk.run_prompt(&session_id, &prompt, events).await;
            };
            let (relay, relayed) = quiet_deadline::relay();
            let run = adk.run_prompt(&session_id, &prompt, &relay);
            if let Ok(ended) = Box::pin(quiet_deadline::forward(run, &relayed, events, timeout, &waiting)).await {
                return ended;
            }
            adk.interrupt(&session_id);
            let _ = events
                .send(Event::AgentError {
                    session_id: session_id.clone(),
                    message: "The AI stopped responding. Increase the connection timeout or try again.".into(),
                })
                .await;
            false
        };
        let ended = match (&workflows, otherwise) {
            (Some(turn), Some(otherwise)) => {
                let (relay, relayed) = quiet_deadline::relay();
                let first = held_words::until_it_ends(run(&adk, &relay), &relayed, &events);
                let (ended, held) = Box::pin(first).await;
                // A question goes to the person: a workflow may still come of the answer.
                if !ended || turn.made_one() || sovra_core::workflow_builder::only_asks(&held.words()) {
                    held.say(&events).await;
                    ended
                } else {
                    tracing::info!(%session_id, "no workflow came of this message, so it is answered as any other");
                    turn.gives_way();
                    match put_together(otherwise) {
                        Ok(adk) => {
                            *harness_slot
                                .write()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(adk.clone());
                            Box::pin(run(&adk, &events)).await
                        }
                        Err(error) => {
                            let _ = events
                                .send(Event::AgentError { session_id, message: error.to_string() })
                                .await;
                            false
                        }
                    }
                }
            }
            _ if needs_web == sovra_core::TaskNeedsWeb::Perhaps => {
                let (relay, relayed) = quiet_deadline::relay();
                let run = run(&adk, &relay);
                let first = sovra_core::ANSWERED_WITHOUT_WEB_SEARCH;
                Box::pin(held_words::after(first, run, &relayed, &events)).await
            }
            _ => run(&adk, &events).await,
        };
        if let Some(writing) = writing {
            writing.ended(ended);
        }
    });
    ActiveRun {
        harness: slot,
        task,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn auth_commands_are_dispatched_and_drained_before_shutdown() {
        let client = start("auth-test").unwrap();
        let events = client.events();
        assert!(matches!(events.recv().await.unwrap(), Event::Ready { .. }));
        client
            .send(Command::Auth(sovra_core::AuthCommand::Load))
            .unwrap();
        client.send(Command::Ping).unwrap();
        client.send(Command::Shutdown).unwrap();
        let received = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            let mut received = Vec::new();
            loop {
                let event = events.recv().await.unwrap();
                let stopped = event == Event::Stopped;
                received.push(event);
                if stopped {
                    return received;
                }
            }
        })
        .await
        .expect("sign-in work must drain without leaving a detached task alive");
        assert!(received.contains(&Event::Pong));
        assert!(
            received.contains(&Event::Auth(sovra_core::AuthEvent::Loaded {
                session: None,
                has_accounts: false,
                google_ready: false,
            }))
        );
    }

    /// Regression: the quit hook could not wait for the runtime, and a wait
    /// there would have used up the one signal `shutdown_blocking` needs.
    #[tokio::test]
    async fn quit_can_wait_for_the_runtime_and_a_later_blocking_wait_still_succeeds() {
        let client = start("stop-test").unwrap();
        let events = client.events();
        let waiting = client.stopped();
        let also_waiting = client.clone().stopped();
        client.send(Command::Shutdown).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            waiting.await;
            also_waiting.await;
        })
        .await
        .expect("the runtime finishes");
        // Everything the runtime had to say was sent before the wait ended.
        let mut last = None;
        while let Ok(event) = events.try_recv() {
            last = Some(event);
        }
        assert_eq!(last, Some(Event::Stopped));
        let after = client.clone();
        tokio::task::spawn_blocking(move || after.shutdown_blocking())
            .await
            .unwrap()
            .expect("a wait after the quit hook's wait still reports a clean stop");
        // No runtime behind a loopback client: nothing to wait for.
        Client::loopback().0.stopped().await;
    }

    #[test]
    fn answers_ping_and_shuts_down() {
        let client = start("9.9.9").unwrap();
        let events = client.events();

        assert_eq!(
            events.recv_blocking().unwrap(),
            Event::Ready {
                version: "9.9.9".into()
            }
        );
        client.send(Command::Ping).unwrap();
        assert_eq!(events.recv_blocking().unwrap(), Event::Pong);
        client.send(Command::Shutdown).unwrap();
        assert_eq!(events.recv_blocking().unwrap(), Event::Stopped);
    }

    #[tokio::test]
    async fn routing_runs_inside_the_binary_even_with_a_legacy_backend_choice() {
        use sovra_core::{DecisionBackend, SelectionMode, models::ModelKey};
        assert_eq!(
            RoutingConfig::default().backend,
            DecisionBackend::EmbeddedHeuristic
        );
        let client = start("test").unwrap();
        let events = client.events();
        assert!(matches!(events.recv().await.unwrap(), Event::Ready { .. }));
        let key = ModelKey {
            connection_id: "saved".into(),
            model_id: "my-chat-ai".into(),
        };
        for backend in DecisionBackend::ALL {
            client
                .send(Command::UpdateRouting {
                    mode: SelectionMode::SingleGlobalModel,
                    backend,
                    global_model: Some(key.clone()),
                })
                .unwrap();
            client
                .send(Command::SimulateRoute {
                    prompt: "Explain this Rust function".into(),
                })
                .unwrap();
            let result = tokio::time::timeout(std::time::Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap();
            let Event::RouteEvaluated { evaluation } = result else {
                panic!("expected embedded evaluation");
            };
            assert_eq!(evaluation.backend_used, DecisionBackend::EmbeddedHeuristic);
            assert_eq!(evaluation.selected_model, key);
            client
                .send(Command::RunPrompt {
                    context: None,
                    session_id: "embedded".into(),
                    prompt: "Hello".into(),
                })
                .unwrap();
            let result = tokio::time::timeout(std::time::Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap();
            let Event::RouteEvaluated { evaluation } = result else {
                panic!("expected embedded prompt classification");
            };
            assert_eq!(evaluation.backend_used, DecisionBackend::EmbeddedHeuristic);
            assert_eq!(evaluation.selected_model, key);
            assert!(matches!(
                events.recv().await.unwrap(),
                Event::AgentError { .. }
            ));
        }
        client.send(Command::Shutdown).unwrap();
        assert_eq!(events.recv().await.unwrap(), Event::Stopped);
    }

    #[test]
    fn unconfigured_prompt_emits_agent_error() {
        let client = start("9.9.9").unwrap();
        let events = client.events();

        assert_eq!(
            events.recv_blocking().unwrap(),
            Event::Ready {
                version: "9.9.9".into()
            }
        );
        client
            .send(Command::RunPrompt {
                context: None,
                session_id: "s-test".into(),
                prompt: "Hello".into(),
            })
            .unwrap();
        loop {
            match events.recv_blocking().unwrap() {
                Event::RouteEvaluated { .. } => {}
                Event::AgentError {
                    session_id,
                    message,
                } => {
                    assert_eq!(session_id, "s-test");
                    assert!(message.contains("GEMINI_API_KEY"));
                    break;
                }
                other => panic!("expected AgentError, got {other:?}"),
            }
        }
        client.send(Command::Shutdown).unwrap();
        assert_eq!(events.recv_blocking().unwrap(), Event::Stopped);
    }

    #[test]
    fn run_prompt_labels_explicit_web_search_before_the_missing_key_error() {
        let client = start("9.9.9").unwrap();
        let events = client.events();
        assert!(matches!(
            events.recv_blocking().unwrap(),
            Event::Ready { .. }
        ));

        client
            .send(Command::RunPrompt {
                context: None,
                session_id: "s-search".into(),
                prompt: "search the web for rust release notes".into(),
            })
            .unwrap();
        match events.recv_blocking().unwrap() {
            Event::RouteEvaluated { evaluation } => {
                assert_eq!(
                    evaluation.specialist_id.as_deref(),
                    Some(sovra_core::WEB_SEARCH_AGENT_ID)
                );
            }
            other => panic!("expected RouteEvaluated before the missing-key error, got {other:?}"),
        }
        match events.recv_blocking().unwrap() {
            Event::AgentError {
                session_id,
                message,
            } => {
                assert_eq!(session_id, "s-search");
                assert!(message.contains("GEMINI_API_KEY"));
            }
            other => panic!("expected missing-key error after the route, got {other:?}"),
        }

        client
            .send(Command::RunPrompt {
                context: None,
                session_id: "s-hello".into(),
                prompt: "hello".into(),
            })
            .unwrap();
        match events.recv_blocking().unwrap() {
            Event::RouteEvaluated { evaluation } => {
                assert_ne!(
                    evaluation.specialist_id.as_deref(),
                    Some(sovra_core::WEB_SEARCH_AGENT_ID)
                );
            }
            other => panic!("expected a route for the greeting, got {other:?}"),
        }
        match events.recv_blocking().unwrap() {
            Event::AgentError { session_id, .. } => assert_eq!(session_id, "s-hello"),
            other => panic!("expected missing-key error for the greeting, got {other:?}"),
        }

        client.send(Command::Shutdown).unwrap();
        assert_eq!(events.recv_blocking().unwrap(), Event::Stopped);
    }

    #[test]
    fn attached_files_do_not_hide_an_explicit_web_search() {
        let client = start("9.9.9").unwrap();
        let events = client.events();
        assert!(matches!(
            events.recv_blocking().unwrap(),
            Event::Ready { .. }
        ));

        client
            .send(Command::RunWithFiles {
                context: None,
                session_id: "s-files".into(),
                prompt: "search the web for rust release notes".into(),
                attachment_ids: vec!["cargo-deny-gather".into()],
            })
            .unwrap();
        match events.recv_blocking().unwrap() {
            Event::RouteEvaluated { evaluation } => {
                assert_eq!(
                    evaluation.specialist_id.as_deref(),
                    Some(sovra_core::WEB_SEARCH_AGENT_ID)
                );
            }
            other => panic!("expected WebSearchAgent before any file error, got {other:?}"),
        }
        match events.recv_blocking().unwrap() {
            Event::AgentError {
                session_id,
                message,
            } => {
                assert_eq!(session_id, "s-files");
                assert!(message.contains("GEMINI_API_KEY"), "{message}");
            }
            other => panic!("expected missing-key error after the route, got {other:?}"),
        }

        client
            .send(Command::RunPrompt {
                context: None,
                session_id: "s-files".into(),
                prompt: "what does this file say?".into(),
            })
            .unwrap();
        match events.recv_blocking().unwrap() {
            Event::AgentError {
                session_id,
                message,
            } => {
                assert_eq!(session_id, "s-files");
                assert!(
                    message.contains("Connect a model"),
                    "file question left the file path: {message}"
                );
            }
            other => panic!("expected the file reader path, got {other:?}"),
        }

        client.send(Command::Shutdown).unwrap();
        assert_eq!(events.recv_blocking().unwrap(), Event::Stopped);
    }
}
