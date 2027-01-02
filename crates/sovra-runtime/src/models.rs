//! Model-library actor. Owns background discovery, persistence, cancellation and
//! the selected ADK harness; provider IO never blocks the UI or command loop.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, Sender};
use sovra_adk::AdkHarness;
use sovra_core::ai_tiers::{LayaStatus, Sorter, ThinkingLevel, TierRouting};
use sovra_core::files::ModelPurpose;
use sovra_core::models::{
    Authentication, CatalogSnapshot, CatalogState, CredentialChange, ModelCommand, ModelConnection,
    ModelError, ModelEvent, ModelInfo, ModelKey, ModelProvider, ModelSecret, ProviderKind,
};
use sovra_core::providers::ModelTier;
use sovra_core::{AgentConfig, Event};

use crate::ai_tiers::{Laya, LayaSetup, TierExecution, TierState};
use sovra_providers::{ModelRepository, SavedModels, validate_connection};
use tokio::sync::RwLock;
use tokio::task::{AbortHandle, JoinSet};

/// The composition root supplies storage paths, credentials and concrete adapters.
pub struct ModelsConfig {
    pub repository: ModelRepository,
    pub readiness: Option<Arc<dyn sovra_core::models::ModelReadiness>>,
    pub providers: Vec<Arc<dyn ModelProvider>>,
    /// Laya's folder and loader; `None` leaves only the quick sorter.
    pub laya: Option<LayaSetup>,
    /// Fast system hardware probe for PC-aware local model fit; `None` in tests.
    pub hardware: Option<Arc<dyn Fn() -> sovra_core::training::HardwareInfo + Send + Sync>>,
}

impl std::fmt::Debug for ModelsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelsConfig")
            .field("repository", &self.repository)
            .field("readiness", &self.readiness.is_some())
            .field("providers", &self.providers.len())
            .field("laya", &self.laya)
            .field("hardware", &self.hardware.is_some())
            .finish()
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ModelExecution {
    Legacy,
    Selected {
        // Boxed: `AdkHarness` dwarfs the other variants (`clippy::large_enum_variant`).
        harness: Box<AdkHarness>,
        timeout: Duration,
    },
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub(crate) struct FileModel {
    pub(crate) model: ModelInfo,
    pub(crate) provider: ProviderKind,
    pub(crate) execution: ModelExecution,
}

/// A request for a configured harness on a specific model (the Code tab's per-session
/// model). Answered by the models actor, which owns connections and credentials.
enum HarnessRequest {
    Model(
        ModelKey,
        ThinkingLevel,
        tokio::sync::oneshot::Sender<Result<AdkHarness, String>>,
    ),
    ResolveCodeModel(
        String,
        tokio::sync::oneshot::Sender<Result<ModelKey, String>>,
    ),
    /// Switches remembering on or off for somebody who is not at the window, and
    /// says whether the choice was saved.
    SetRemembering(bool, tokio::sync::oneshot::Sender<Result<(), String>>),
}

/// The switch "Remember things from my chats", without the other settings.
#[derive(Clone)]
pub(crate) struct RememberingSwitch {
    requests: Sender<HarnessRequest>,
    control: crate::remembering::MemoryControl,
    enabled: Arc<std::sync::atomic::AtomicBool>,
}

impl RememberingSwitch {
    pub(crate) async fn set(&self, on: bool) -> Result<(), String> {
        request_remembering(&self.control, &self.enabled, on);
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.requests
            .send(HarnessRequest::SetRemembering(on, reply))
            .await
            .map_err(|_| "Model settings are unavailable. Restart Sovra.".to_owned())?;
        answer
            .await
            .map_err(|_| "Model settings are unavailable. Restart Sovra.".to_owned())?
    }
}

/// Off holds from this moment on, before the choice is saved.
fn request_remembering(
    control: &crate::remembering::MemoryControl,
    enabled: &std::sync::atomic::AtomicBool,
    on: bool,
) {
    control.request(on);
    if !on {
        enabled.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Hands out harnesses for the selected chat model or a chosen one.
#[derive(Clone)]
pub(crate) struct HarnessSource {
    execution: Arc<RwLock<ModelExecution>>,
    requests: Sender<HarnessRequest>,
}

impl HarnessSource {
    /// The harness for `key`, or for the selected chat model when `None`. Errors are
    /// safe to show.
    pub(crate) async fn harness(
        &self,
        key: Option<ModelKey>,
        thinking: ThinkingLevel,
    ) -> Result<AdkHarness, String> {
        let Some(key) = key else {
            return match self.execution.read().await.clone() {
                ModelExecution::Selected { harness, .. } => Ok(*harness),
                ModelExecution::Legacy => {
                    Err("Choose a model for this session, or pick a chat model in Models.".into())
                }
                ModelExecution::Unavailable(message) => Err(message),
            };
        };
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.requests
            .send(HarnessRequest::Model(key, thinking, reply))
            .await
            .map_err(|_| "Model settings are unavailable. Restart Sovra.".to_owned())?;
        answer
            .await
            .map_err(|_| "Model settings are unavailable. Restart Sovra.".to_owned())?
    }

    pub(crate) async fn configured_code_model(
        &self,
        reference: String,
    ) -> Result<ModelKey, String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.requests
            .send(HarnessRequest::ResolveCodeModel(reference, reply))
            .await
            .map_err(|_| "Model settings are unavailable. Restart Sovra.".to_owned())?;
        answer
            .await
            .map_err(|_| "Model settings are unavailable. Restart Sovra.".to_owned())?
    }
}

pub(crate) struct ModelsRuntime {
    commands: Sender<ModelCommand>,
    harness_requests: Sender<HarnessRequest>,
    memory_control: crate::remembering::MemoryControl,
    pub(crate) execution: Arc<RwLock<ModelExecution>>,
    pub(crate) file_models: Arc<RwLock<BTreeMap<ModelPurpose, FileModel>>>,
    pub(crate) memory_enabled: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) web_search_enabled: Arc<std::sync::atomic::AtomicBool>,
    /// The same switch for the scheduler, which must know when it changes and
    /// must not take "not read yet" for "off".
    pub(crate) web_lookups: tokio::sync::watch::Receiver<sovra_core::WebLookups>,
    /// The About you details are marked OK to train on.
    pub(crate) personal_train_ok: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) research_preferences: Arc<RwLock<sovra_core::ResearchPreferences>>,
    tiers: Arc<RwLock<TierState>>,
    laya: Arc<Laya>,
    task: tokio::task::JoinHandle<()>,
}

impl ModelsRuntime {
    pub(crate) fn start(
        config: ModelsConfig,
        agent: AgentConfig,
        events: Sender<Event>,
        memory_control: crate::remembering::MemoryControl,
    ) -> Self {
        let (commands, receiver) = async_channel::unbounded();
        let (harness_requests, harness_incoming) = async_channel::bounded(8);
        let execution = Arc::new(RwLock::new(ModelExecution::Unavailable(
            "Model settings are still loading.".into(),
        )));
        let file_models = Arc::new(RwLock::new(BTreeMap::new()));
        let memory_enabled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // Wait for saved settings before sending any search, including project research.
        let web_search_enabled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (web_lookups_out, web_lookups) =
            tokio::sync::watch::channel(sovra_core::WebLookups::NotKnownYet);
        let personal_train_ok = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let research_preferences =
            Arc::new(RwLock::new(sovra_core::ResearchPreferences::default()));
        let tiers = Arc::new(RwLock::new(TierState::default()));
        let laya = Arc::new(Laya::new(config.laya));
        let actor = ModelActor {
            tiers: tiers.clone(),
            laya: laya.clone(),
            laya_install: None,
            laya_loading: false,
            getting_ready: false,
            hardware_probe: config.hardware,
            hardware: None,
            ollama_library: sovra_core::models::OllamaLibraryState::default(),
            library_refresh: None,
            library_generation: 0,
            built: Vec::new(),
            details_in_flight: std::collections::BTreeSet::new(),
            laya_progress: async_channel::bounded(16),
            memory_control: memory_control.clone(),
            repository: config.repository,
            readiness: config.readiness,
            providers: config
                .providers
                .into_iter()
                .map(|p| (p.kind(), p))
                .collect(),
            saved: SavedModels::default(),
            catalogs: BTreeMap::new(),
            loaded: false,
            generations: BTreeMap::new(),
            refreshes: BTreeMap::new(),
            jobs: JoinSet::new(),
            pull: None,
            pull_generation: 0,
            pull_progress: async_channel::bounded(16),
            agent,
            execution: execution.clone(),
            active_abilities: None,
            file_models: file_models.clone(),
            memory_enabled: memory_enabled.clone(),
            web_search_enabled: web_search_enabled.clone(),
            web_lookups: web_lookups_out,
            personal_train_ok: personal_train_ok.clone(),
            research_preferences: research_preferences.clone(),
            events,
        };
        Self {
            memory_control,
            commands,
            harness_requests,
            execution,
            file_models,
            memory_enabled,
            web_search_enabled,
            web_lookups,
            personal_train_ok,
            research_preferences,
            tiers,
            laya,
            // sovra-runtime owns the executor; this actor is the sanctioned spawn point
            // (owned JoinHandle, aborted on drop). The workspace-wide disallow steers
            // other crates here.
            #[expect(
                clippy::disallowed_methods,
                reason = "runtime-owned actor with abort-on-drop"
            )]
            task: tokio::spawn(actor.run(receiver, harness_incoming)),
        }
    }

    /// The execution for this message when choosing by difficulty; `None` uses the
    /// single chat model.
    pub(crate) async fn route(&self, prompt: &str) -> Option<ModelExecution> {
        self.router().route(prompt).await
    }

    /// What choosing by difficulty reads, for a prompt's own task: sorting a
    /// message can take over a second, and the command loop must not wait.
    pub(crate) fn router(&self) -> Router {
        Router {
            tiers: self.tiers.clone(),
            laya: self.laya.clone(),
        }
    }

    pub(crate) fn harness_source(&self) -> HarnessSource {
        HarnessSource {
            execution: self.execution.clone(),
            requests: self.harness_requests.clone(),
        }
    }

    pub(crate) fn remembering_switch(&self) -> RememberingSwitch {
        RememberingSwitch {
            requests: self.harness_requests.clone(),
            control: self.memory_control.clone(),
            enabled: self.memory_enabled.clone(),
        }
    }

    /// Asks the Web search switch as it stands at that moment.
    pub(crate) fn web_search_allowed(&self) -> sovra_adk::WebSearchAllowed {
        let on = Arc::clone(&self.web_search_enabled);
        Arc::new(move || on.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub(crate) fn save_research_hook(&self) -> sovra_adk::SaveResearchPreferencesHook {
        let commands = self.commands.clone();
        let prefs = self.research_preferences.clone();
        Arc::new(move |next: sovra_core::ResearchPreferences| {
            let normalized = next.normalized();
            if let Ok(mut guard) = prefs.try_write() {
                *guard = normalized.clone();
            }
            let _ = commands.try_send(ModelCommand::SetResearchPreferences {
                preferences: normalized,
            });
        })
    }

    pub(crate) fn send(&self, command: ModelCommand) {
        if let ModelCommand::SetAgentSettings { settings } = &command {
            request_remembering(
                &self.memory_control,
                &self.memory_enabled,
                settings.memory_enabled,
            );
        }
        if let ModelCommand::SetResearchPreferences { preferences } = &command
            && let Ok(mut guard) = self.research_preferences.try_write()
        {
            *guard = preferences.clone().normalized();
        }
        let _ = self.commands.try_send(command);
    }

    /// For when Sovra is unlocked: reads the settings if they could not be read before.
    pub(crate) fn unlocked(&self) -> impl Fn() + Send + Sync + 'static {
        let commands = self.commands.downgrade();
        move || {
            if let Some(commands) = commands.upgrade() {
                let _ = commands.try_send(ModelCommand::Load);
            }
        }
    }
}

/// Chooses the AI for one message by its difficulty. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Router {
    tiers: Arc<RwLock<TierState>>,
    laya: Arc<Laya>,
}

impl Router {
    /// The execution for this message when choosing by difficulty; `None` uses
    /// the single chat model.
    pub(crate) async fn route(&self, prompt: &str) -> Option<ModelExecution> {
        let state = self.tiers.read().await.clone();
        crate::ai_tiers::route(&state, &self.laya, prompt).await
    }
}

impl Drop for ModelsRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

enum Completed {
    Catalog {
        connection: ModelConnection,
        generation: u64,
        result: Result<Vec<ModelInfo>, ModelError>,
    },
    Details {
        key: ModelKey,
        generation: u64,
        // Boxed: ModelInfo dwarfs the other variants (clippy::large_enum_variant).
        result: Result<Box<ModelInfo>, ModelError>,
    },
    Test(Result<String, ModelError>),
    Pull {
        connection_id: String,
        generation: u64,
        result: Result<(), ModelError>,
    },
    LayaInstalled(Result<(), String>),
    LayaLoaded(Result<(), String>),
    /// An AI on this computer was loaded, or could not be. Sending the message says why.
    Ready,
    TierTest {
        prompt: String,
        decision: sovra_core::ai_tiers::TierDecision,
    },
    Hardware(sovra_core::training::HardwareInfo),
    OllamaLibrary {
        generation: u64,
        result: Result<Vec<sovra_core::models::OllamaLibraryModel>, ModelError>,
    },
}

struct RunningPull {
    connection_id: String,
    generation: u64,
    task: AbortHandle,
}

type PullProgressChannel = (Sender<(u64, String)>, Receiver<(u64, String)>);
/// Bytes received and total, from the Laya download to the actor.
type LayaProgressChannel = (Sender<(u64, u64)>, Receiver<(u64, u64)>);

/// The details of a model that decide how it is asked: what it takes, how much it reads
/// and how much it writes. Its price, date or description change nothing.
#[derive(PartialEq, Eq)]
struct Abilities {
    parameters: std::collections::BTreeSet<String>,
    context_length: Option<u64>,
    max_output_tokens: Option<u64>,
}

impl Abilities {
    fn of(model: &ModelInfo) -> Self {
        Self {
            parameters: model.supported_parameters.iter().cloned().collect(),
            context_length: model.context_length,
            max_output_tokens: model.max_output_tokens,
        }
    }
}

struct ModelActor {
    memory_control: crate::remembering::MemoryControl,
    repository: ModelRepository,
    readiness: Option<Arc<dyn sovra_core::models::ModelReadiness>>,
    providers: BTreeMap<ProviderKind, Arc<dyn ModelProvider>>,
    saved: SavedModels,
    catalogs: BTreeMap<String, CatalogState>,
    loaded: bool,
    generations: BTreeMap<String, u64>,
    refreshes: BTreeMap<String, AbortHandle>,
    jobs: JoinSet<Completed>,
    pull: Option<RunningPull>,
    pull_generation: u64,
    pull_progress: PullProgressChannel,
    agent: AgentConfig,
    execution: Arc<RwLock<ModelExecution>>,
    /// What the chat model could do when `execution` was built.
    active_abilities: Option<Abilities>,
    file_models: Arc<RwLock<BTreeMap<ModelPurpose, FileModel>>>,
    memory_enabled: Arc<std::sync::atomic::AtomicBool>,
    web_search_enabled: Arc<std::sync::atomic::AtomicBool>,
    web_lookups: tokio::sync::watch::Sender<sovra_core::WebLookups>,
    personal_train_ok: Arc<std::sync::atomic::AtomicBool>,
    research_preferences: Arc<RwLock<sovra_core::ResearchPreferences>>,
    tiers: Arc<RwLock<TierState>>,
    laya: Arc<Laya>,
    laya_install: Option<AbortHandle>,
    /// Whether a background load of Laya is out.
    laya_loading: bool,
    /// An AI on this computer is being loaded while the person writes.
    getting_ready: bool,
    hardware_probe: Option<Arc<dyn Fn() -> sovra_core::training::HardwareInfo + Send + Sync>>,
    hardware: Option<sovra_core::training::HardwareInfo>,
    ollama_library: sovra_core::models::OllamaLibraryState,
    library_refresh: Option<AbortHandle>,
    library_generation: u64,
    laya_progress: LayaProgressChannel,
    events: Sender<Event>,
    /// Harnesses already built for tiers and file kinds, newest last. A phone
    /// chat's earlier turns live in its harness, so one is built again only
    /// when what it was built from changed.
    built: Vec<Built>,
    /// Models whose details are being fetched, so browsing the list does not
    /// ask for the same one twice.
    details_in_flight: std::collections::BTreeSet<ModelKey>,
}

/// One harness and everything it was built from, apart from the saved key
/// (a changed key drops the connection's entries instead; see
/// [`ModelActor::forget_built`]).
struct Built {
    key: ModelKey,
    thinking: ThinkingLevel,
    connection: ModelConnection,
    model: ModelInfo,
    instruction: String,
    execution: ModelExecution,
}

/// More than every tier and every file kind at once.
const MAX_BUILT: usize = 16;

/// A model checked and ready to have a harness built for it. Making one reads
/// no key and builds nothing.
struct Prepared {
    connection: ModelConnection,
    /// The model as the harness sees it (tools left out when they are off).
    model: ModelInfo,
    agent: AgentConfig,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ModelError> + Send + 'static,
) -> Result<T, ModelError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ModelError("The settings operation could not complete.".into()))?
}

async fn ensure_ready(
    readiness: Option<&dyn sovra_core::models::ModelReadiness>,
    connection: &ModelConnection,
) -> Result<(), ModelError> {
    if let Some(readiness) = readiness {
        readiness.ensure_ready(connection).await?;
    }
    Ok(())
}

impl ModelActor {
    fn is_selected(&self, id: &str) -> bool {
        self.saved
            .preferences
            .active
            .as_ref()
            .is_some_and(|key| key.connection_id == id)
            || self
                .saved
                .preferences
                .purposes
                .values()
                .any(|key| key.connection_id == id)
    }
    async fn publish_memory(&self) {
        let harness = match self.execution.read().await.clone() {
            ModelExecution::Legacy => crate::build_harness(&self.agent),
            ModelExecution::Selected { harness, .. } => Some(*harness),
            ModelExecution::Unavailable(_) => None,
        };
        let active = self.saved.preferences.active.as_ref();
        let connection = active.and_then(|active| {
            let mut connections = self.saved.connections.iter();
            connections.find(|connection| connection.id == active.connection_id)
        });
        // A server that wants no key is the person's own.
        let is_their_own =
            connection.is_some_and(|connection| connection.authentication == Authentication::None);
        self.memory_control.publish(
            self.saved.preferences.agent_settings.memory_enabled,
            harness,
            is_their_own,
        );
    }
    async fn emit(&self, event: ModelEvent) {
        let _ = self.events.send(Event::Models(event)).await;
    }

    async fn run(
        mut self,
        commands: Receiver<ModelCommand>,
        harness_requests: Receiver<HarnessRequest>,
    ) {
        if let Err(error) = self.load().await {
            self.emit(ModelEvent::Error(error.0)).await;
        }
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    Ok(command) => if let Err(error) = self.command(command).await { self.emit(ModelEvent::Error(error.0)).await; },
                    Err(_) => break,
                },
                Ok(request) = harness_requests.recv() => {
                    match request {
                        HarnessRequest::Model(key, thinking, reply) => {
                            // A project's own level wins; the chat preference stands in
                            // when the project has none.
                            let thinking = match thinking {
                                ThinkingLevel::ModelDefault => {
                                    self.saved.preferences.tier_routing.chat_thinking
                                }
                                chosen => chosen,
                            };
                            let harness = self
                                .configure_model(&key, thinking)
                                .await
                                .map(|(harness, _, _)| harness)
                                .map_err(|error| error.0);
                            let _ = reply.send(harness);
                        }
                        HarnessRequest::ResolveCodeModel(reference, reply) => {
                            let _ = reply.send(sovra_core::code::configured_model_key(&reference, &self.saved.connections));
                        }
                        HarnessRequest::SetRemembering(on, reply) => {
                            let _ = reply.send(self.set_remembering(on).await.map_err(|error| error.0));
                        }
                    }
                }
                progress = self.pull_progress.1.recv() => {
                    if let Ok((generation, message)) = progress
                        && self.pull.as_ref().is_some_and(|pull| pull.generation == generation)
                    {
                        self.emit(ModelEvent::PullProgress(Some(message))).await;
                    }
                }
                progress = self.laya_progress.1.recv() => {
                    if let Ok((received, total)) = progress && self.laya_install.is_some() {
                        self.emit(ModelEvent::LayaStatus(LayaStatus::Downloading { received, total })).await;
                    }
                }
                completed = self.jobs.join_next(), if !self.jobs.is_empty() => {
                    if let Some(Ok(completed)) = completed { self.completed(completed).await; }
                }
            }
        }
        self.jobs.abort_all();
    }

    /// Tells chat, Code and the scheduler what the saved Web search switch says.
    fn follow_web_search_switch(&self) {
        let on = self.saved.preferences.agent_settings.web_search_enabled;
        self.web_search_enabled
            .store(on, std::sync::atomic::Ordering::Relaxed);
        self.web_lookups
            .send_replace(sovra_core::WebLookups::from_switch(on));
    }

    async fn load(&mut self) -> Result<(), ModelError> {
        let repository = self.repository.clone();
        self.saved = blocking(move || repository.load()).await?;
        self.memory_enabled.store(
            self.saved.preferences.agent_settings.memory_enabled,
            std::sync::atomic::Ordering::Relaxed,
        );
        self.follow_web_search_switch();
        self.personal_train_ok.store(
            self.saved.preferences.agent_settings.personal_train_ok,
            std::sync::atomic::Ordering::Relaxed,
        );
        *self.research_preferences.write().await = self.saved.preferences.research.clone();
        // One saved connection that no longer passes the checks must not block
        // every other setting (and chatting) for good. It stays in the list,
        // marked with what is wrong, so the person can fix or remove it; it is
        // never used, and it is written back to the settings file unchanged.
        let mut problems = Vec::new();
        for index in 0..self.saved.connections.len() {
            let saved = &mut self.saved.connections[index];
            let mut connection = match validate_connection(saved) {
                Ok(connection) => connection,
                Err(error) => {
                    tracing::warn!(id = %saved.id, %error, "saved connection cannot be used");
                    problems.push(format!("\"{}\" ({})", saved.name, error.0));
                    saved.problem = Some(error.0);
                    continue;
                }
            };
            connection.environment_credential = self.repository.has_environment_key(&connection);
            match self.secret(&connection).await {
                Ok(secret) if connection.has_credential && secret.0.is_empty() => {
                    // The settings file says a key was saved, but this credential store
                    // has none (a reset keychain, or a dev build reading its separate
                    // dev store). Say so, so setup asks for the key instead of claiming
                    // to be ready and failing on the first message.
                    tracing::warn!(id = %connection.id, "saved key is missing from the credential store");
                    connection.has_credential = false;
                    connection.key_preview = self
                        .secret(&connection)
                        .await
                        .unwrap_or_default()
                        .masked_preview();
                }
                Ok(secret) => connection.key_preview = secret.masked_preview(),
                // A locked keychain must not block loading every other setting.
                Err(error) => {
                    tracing::warn!(id = %connection.id, %error, "could not read saved key");
                }
            }
            self.saved.connections[index] = connection;
        }
        self.loaded = true;
        self.publish().await;
        if !problems.is_empty() {
            self.emit(ModelEvent::Error(format!(
                "A saved connection cannot be used as it is: {}. Fix or remove it in Settings.",
                problems.join(", ")
            )))
            .await;
        }
        for connection in self.saved.connections.clone() {
            if connection.problem.is_some() {
                continue;
            }
            let repository = self.repository.clone();
            let id = connection.id.clone();
            if let Ok(Some(mut snapshot)) = blocking(move || repository.load_catalog(&id)).await {
                merge_manual(&mut snapshot.models, &connection.manual_models);
                self.catalogs.insert(
                    connection.id.clone(),
                    CatalogState {
                        snapshot: snapshot.clone(),
                        cached: true,
                        ..CatalogState::default()
                    },
                );
                self.emit(ModelEvent::CatalogLoaded {
                    connection_id: connection.id.clone(),
                    snapshot,
                    cached: true,
                })
                .await;
            }
            let fresh = self
                .catalogs
                .get(&connection.id)
                .is_some_and(|c| now().saturating_sub(c.snapshot.fetched_at) < 900);
            if (!fresh || connection.kind != ProviderKind::OpenRouter)
                && let Err(error) = self
                    .refresh(&connection.id, self.is_selected(&connection.id))
                    .await
            {
                self.catalogs
                    .entry(connection.id.clone())
                    .or_default()
                    .error = Some(error.0.clone());
                self.emit(ModelEvent::CatalogFailed {
                    connection_id: connection.id.clone(),
                    message: error.0,
                })
                .await;
            }
        }
        if let Some(key) = self.saved.preferences.active.clone() {
            // Restore from a cached/manual model while refreshing metadata in the background.
            if let Err(error) = self.activate(&key, false).await {
                self.mark_unavailable(error.0).await;
            }
        } else if self.agent.has_api_key() {
            *self.execution.write().await = ModelExecution::Legacy;
        } else {
            *self.execution.write().await = ModelExecution::Unavailable(
                "No AI model is active yet. Open Models → API keys to add a provider key, set up free local Ollama, or connect an OpenAI-compatible URL, then pick a model in Models.".into(),
            );
        }
        self.publish_memory().await;
        self.rebuild_file_models().await;
        self.emit(ModelEvent::LayaStatus(self.laya.status())).await;
        self.preload_laya();
        if let Some(probe) = self.hardware_probe.clone() {
            self.jobs.spawn(async move {
                let base = tokio::task::spawn_blocking(move || probe())
                    .await
                    .unwrap_or_default();
                Completed::Hardware(crate::local_models::enrich_hardware_with_gpu(base).await)
            });
        }
        let repository = self.repository.clone();
        if let Ok(Some((models, fetched_at))) =
            blocking(move || repository.load_ollama_library()).await
        {
            self.ollama_library = sovra_core::models::OllamaLibraryState {
                models: models.clone(),
                fetched_at,
                loading: false,
                cached: true,
                error: None,
            };
            self.emit(ModelEvent::OllamaLibraryLoaded {
                models,
                fetched_at,
                cached: true,
            })
            .await;
        }
        Ok(())
    }

    /// Whether messages are sorted by Laya. It takes about 1.3 GB of memory.
    fn sorts_with_laya(&self) -> bool {
        let routing = &self.saved.preferences.tier_routing;
        routing.enabled && routing.sorter == Sorter::Laya
    }

    /// Lets Laya's memory go when no message is sorted by it.
    fn let_idle_laya_go(&self) {
        if !self.sorts_with_laya() {
            self.laya.forget();
        }
    }

    /// Loads Laya in the background when it sorts the messages and is downloaded, so
    /// the first message does not wait for it.
    fn preload_laya(&mut self) {
        if !self.sorts_with_laya()
            || !self.laya.installed()
            || self.laya.is_loaded()
            // One load at a time: every extra one reads the whole model again
            // only to be thrown away.
            || self.laya_loading
        {
            return;
        }
        self.laya_loading = true;
        let laya = self.laya.clone();
        self.jobs.spawn(async move {
            let result = tokio::task::spawn_blocking(move || laya.load_blocking())
                .await
                .unwrap_or_else(|_| Err("Laya stopped while loading.".into()));
            Completed::LayaLoaded(result)
        });
    }

    /// Loads the AI on this computer that will answer the message being written. Not
    /// when questions are shared out between several AIs: which one answers is known
    /// only once the message is sent, and loading another could push that one out.
    fn get_ready(&mut self) {
        let active = self.saved.preferences.active.as_ref();
        let routing = &self.saved.preferences.tier_routing;
        let mut keys = ModelTier::ALL
            .into_iter()
            .filter_map(|tier| routing.resolve(tier, active).map(|(key, _)| key));
        let first = keys.next();
        let key = first.filter(|first| keys.all(|key| key == *first));
        let (Some(key), Some(readiness), false) = (key, self.readiness.clone(), self.getting_ready)
        else {
            return;
        };
        let Ok(connection) = self.connection(&key.connection_id) else {
            return;
        };
        if connection.kind != ProviderKind::Ollama {
            return;
        }
        self.getting_ready = true;
        self.jobs.spawn(async move {
            readiness.loaded_context(&connection, &key.model_id).await;
            Completed::Ready
        });
    }

    /// Builds one harness per tier. A tier whose model cannot be prepared is left
    /// out, so its messages go to the chat model instead of failing.
    async fn rebuild_tiers(&mut self) {
        let routing = self.saved.preferences.tier_routing.clone();
        let active = self.saved.preferences.active.clone();
        let mut tiers = BTreeMap::new();
        if routing.enabled {
            for tier in ModelTier::ALL {
                let Some((key, thinking)) = routing.resolve(tier, active.as_ref()) else {
                    continue;
                };
                let execution = if Some(&key) == active.as_ref()
                    && thinking == routing.chat_thinking
                {
                    self.execution.read().await.clone()
                } else {
                    match self.execution_for(&key, thinking).await {
                        Ok((execution, _, _)) => execution,
                        Err(error) => {
                            tracing::warn!(?tier, model = %key.model_id, %error, "tier model unavailable; using the chat model");
                            continue;
                        }
                    }
                };
                tiers.insert(
                    tier,
                    TierExecution {
                        execution,
                        thinking,
                    },
                );
            }
        }
        *self.tiers.write().await = TierState { routing, tiers };
    }

    async fn set_tier_routing(&mut self, routing: TierRouting) -> Result<(), ModelError> {
        for tier in ModelTier::ALL {
            if let Some(key) = &routing.choice(tier).model {
                let model = self.find_model(key)?;
                if let Some(reason) = model.chat_unavailable_reason() {
                    return Err(ModelError(reason.into()));
                }
            }
        }
        let thinking_changed =
            routing.chat_thinking != self.saved.preferences.tier_routing.chat_thinking;
        let mut saved = self.saved.clone();
        saved.preferences.tier_routing = routing;
        self.persist(saved.clone()).await?;
        self.saved = saved;
        // The choice is saved by now: the screen hears about it and the tiers
        // are rebuilt even when the chat model could not be made ready again.
        let activated = match self.saved.preferences.active.clone() {
            // Rebuilds the chat harness at the new thinking level, then every tier.
            Some(active) if thinking_changed => {
                let activated = self.activate(&active, false).await;
                if activated.is_err() {
                    self.rebuild_tiers().await;
                }
                activated
            }
            Some(_) | None => {
                self.rebuild_tiers().await;
                Ok(())
            }
        };
        if self.laya.is_loaded() && !self.sorts_with_laya() {
            self.let_idle_laya_go();
            self.emit(ModelEvent::LayaStatus(self.laya.status())).await;
        }
        self.preload_laya();
        self.emit(ModelEvent::PreferencesChanged(
            self.saved.preferences.clone(),
        ))
        .await;
        activated?;
        Ok(())
    }

    /// The chosen model cannot answer: stop using it and tell the UI why, so setup
    /// asks for a new choice instead of showing "ready".
    async fn mark_unavailable(&self, message: String) {
        *self.execution.write().await = ModelExecution::Unavailable(message.clone());
        self.publish_memory().await;
        self.emit(ModelEvent::ActiveModelStatus {
            problem: Some(message),
        })
        .await;
    }

    async fn publish(&self) {
        self.emit(ModelEvent::Loaded {
            connections: self.saved.connections.clone(),
            preferences: self.saved.preferences.clone(),
        })
        .await;
    }

    /// The connection `id`, for using it. One marked with a problem is never
    /// handed out: it can only be edited or removed.
    fn connection(&self, id: &str) -> Result<ModelConnection, ModelError> {
        let connection = self
            .saved
            .connections
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| ModelError("This connection no longer exists.".into()))?;
        match &connection.problem {
            Some(problem) => Err(ModelError(format!(
                "\"{}\" cannot be used as it is: {problem} Fix or remove it in Settings.",
                connection.name
            ))),
            None => Ok(connection.clone()),
        }
    }

    fn provider(&self, kind: ProviderKind) -> Result<Arc<dyn ModelProvider>, ModelError> {
        self.providers
            .get(&kind)
            .cloned()
            .ok_or_else(|| ModelError("This provider protocol is unavailable.".into()))
    }

    async fn secret(&self, connection: &ModelConnection) -> Result<ModelSecret, ModelError> {
        let repository = self.repository.clone();
        let connection = connection.clone();
        blocking(move || repository.credential(&connection)).await
    }

    /// The window's own change of settings, with only this switch moved. Saying
    /// again what is saved already changes nothing.
    async fn set_remembering(&mut self, on: bool) -> Result<(), ModelError> {
        let mut settings = self.saved.preferences.agent_settings.clone();
        if self.loaded && settings.memory_enabled == on {
            self.memory_enabled
                .store(on, std::sync::atomic::Ordering::Relaxed);
            self.publish_memory().await;
            return Ok(());
        }
        settings.memory_enabled = on;
        self.command(ModelCommand::SetAgentSettings { settings })
            .await
    }

    async fn persist(&self, saved: SavedModels) -> Result<(), ModelError> {
        let repository = self.repository.clone();
        blocking(move || repository.save(&saved)).await
    }

    async fn refresh(&mut self, id: &str, start_server: bool) -> Result<(), ModelError> {
        let connection = self.connection(id)?;
        let provider = self.provider(connection.kind)?;
        let secret = self.secret(&connection).await?;
        if let Some(previous) = self.refreshes.remove(id) {
            previous.abort();
        }
        let generation = self.generations.entry(id.to_owned()).or_default();
        *generation += 1;
        let generation = *generation;
        let catalog = self.catalogs.entry(id.to_owned()).or_default();
        catalog.loading = true;
        catalog.error = None;
        self.emit(ModelEvent::CatalogLoading {
            connection_id: id.to_owned(),
        })
        .await;
        let readiness = self.readiness.clone().filter(|_| start_server);
        let job = self.jobs.spawn(async move {
            let result = async {
                ensure_ready(readiness.as_deref(), &connection).await?;
                provider.list(&connection, &secret).await
            }
            .await;
            Completed::Catalog {
                connection,
                generation,
                result,
            }
        });
        self.refreshes.insert(id.to_owned(), job);
        Ok(())
    }

    async fn command(&mut self, command: ModelCommand) -> Result<(), ModelError> {
        let rebuild_files = matches!(
            &command,
            ModelCommand::SaveConnection { .. }
                | ModelCommand::DeleteConnection { .. }
                | ModelCommand::RemoveManualModel { .. }
                | ModelCommand::SetAgentSettings { .. }
        );
        let result = self.run_command(command).await;
        // Also after a failure: by then the change itself is usually saved, and
        // the models for documents and pictures must match it, not stay empty
        // (or keep a deleted connection's key) until some unrelated job ends.
        if rebuild_files && self.loaded {
            self.publish_memory().await;
            self.rebuild_file_models().await;
        }
        result
    }

    async fn run_command(&mut self, command: ModelCommand) -> Result<(), ModelError> {
        if !self.loaded {
            if matches!(command, ModelCommand::Load) {
                return self.load().await;
            }
            return Err(ModelError(
                "Model settings could not be loaded. Retry loading before saving changes.".into(),
            ));
        }
        match command {
            ModelCommand::Load => {
                self.publish().await;
                if let Some(info) = self.hardware.clone() {
                    self.emit(ModelEvent::HardwareLoaded(info)).await;
                }
                if !self.ollama_library.models.is_empty() {
                    self.emit(ModelEvent::OllamaLibraryLoaded {
                        models: self.ollama_library.models.clone(),
                        fetched_at: self.ollama_library.fetched_at,
                        cached: self.ollama_library.cached,
                    })
                    .await;
                }
                if self.ollama_library.loading {
                    self.emit(ModelEvent::OllamaLibraryLoading).await;
                }
                if let Some(error) = self.ollama_library.error.clone() {
                    self.emit(ModelEvent::OllamaLibraryFailed(error)).await;
                }
                for (id, catalog) in &self.catalogs {
                    self.emit(ModelEvent::CatalogLoaded {
                        connection_id: id.clone(),
                        snapshot: catalog.snapshot.clone(),
                        cached: catalog.cached,
                    })
                    .await;
                    if catalog.loading {
                        self.emit(ModelEvent::CatalogLoading {
                            connection_id: id.clone(),
                        })
                        .await;
                    }
                    if let Some(message) = &catalog.error {
                        self.emit(ModelEvent::CatalogFailed {
                            connection_id: id.clone(),
                            message: message.clone(),
                        })
                        .await;
                    }
                }
            }
            ModelCommand::Refresh { connection_id } => self.refresh(&connection_id, true).await?,
            ModelCommand::SaveConnection {
                connection,
                credential,
            } => self.save_connection(connection, credential).await?,
            ModelCommand::TestConnection {
                connection,
                credential,
            } => {
                let connection = validate_connection(&connection)?;
                let secret = self.draft_secret(&connection, credential).await?;
                let provider = self.provider(connection.kind)?;
                self.emit(ModelEvent::OperationStarted).await;
                let readiness = self.readiness.clone();
                self.jobs.spawn(async move {
                    if let Err(error) = ensure_ready(readiness.as_deref(), &connection).await {
                        return Completed::Test(Err(error));
                    }
                    Completed::Test(sovra_providers::test_connection(provider.as_ref(), &connection, &secret).await.map(|count| format!("It works! Sovra can reach this service · {count} AI models available.")))
                });
            }
            ModelCommand::DeleteConnection { id } => self.delete_connection(&id).await?,
            ModelCommand::AddManualModel {
                connection_id,
                mut model,
            } => {
                let trimmed_id = model.id.trim().to_owned();
                model.id = trimmed_id;
                if model.id.is_empty()
                    || model.id.len() > 256
                    || model.id.chars().any(char::is_control)
                {
                    return Err(ModelError(
                        "Enter the exact model ID accepted by your server.".into(),
                    ));
                }
                let trimmed_name = model.name.trim().to_owned();
                model.name = trimmed_name;
                if model.name.is_empty() {
                    model.name.clone_from(&model.id);
                }
                model.manual = true;
                model.details_loaded = true;
                let mut connection = self.connection(&connection_id)?;
                if connection.kind == ProviderKind::OpenRouter {
                    return Err(ModelError(
                        "OpenRouter models come from its live catalog.".into(),
                    ));
                }
                connection.manual_models.retain(|m| m.id != model.id);
                connection.manual_models.push(*model);
                self.save_connection(connection, CredentialChange::Keep)
                    .await?;
            }
            ModelCommand::RemoveManualModel { key } => {
                let mut connection = self.connection(&key.connection_id)?;
                connection.manual_models.retain(|m| m.id != key.model_id);
                self.save_connection(connection, CredentialChange::Keep)
                    .await?;
            }
            ModelCommand::SetFavorite { key, favorite } => {
                let mut saved = self.saved.clone();
                if favorite {
                    saved.preferences.favorites.insert(key);
                } else {
                    saved.preferences.favorites.remove(&key);
                }
                self.persist(saved.clone()).await?;
                self.saved = saved;
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
            }
            ModelCommand::SetAppearance { appearance } => {
                let mut saved = self.saved.clone();
                saved.preferences.appearance = appearance;
                self.persist(saved.clone()).await?;
                self.saved = saved;
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
            }
            ModelCommand::SetLanguage { language } => {
                let mut saved = self.saved.clone();
                saved.preferences.language = language;
                self.persist(saved.clone()).await?;
                self.saved = saved;
                if let Some(active) = self.saved.preferences.active.clone() {
                    let _ = self.activate(&active, false).await;
                }
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
            }
            ModelCommand::SetInterfaceScale { scale } => {
                let mut saved = self.saved.clone();
                saved.preferences.interface_scale = scale;
                self.persist(saved.clone()).await?;
                self.saved = saved;
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
            }
            ModelCommand::SetCodeBoxLines { lines } => {
                let mut saved = self.saved.clone();
                saved.preferences.code_box_lines = lines;
                self.persist(saved.clone()).await?;
                self.saved = saved;
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
            }
            ModelCommand::SetCodePanes { sizes } => {
                let mut saved = self.saved.clone();
                saved.preferences.code_panes = sizes;
                self.persist(saved.clone()).await?;
                self.saved = saved;
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
            }
            ModelCommand::SetAgentSettings { settings } => {
                let mut saved = self.saved.clone();
                saved.preferences.agent_settings = settings;
                self.persist(saved.clone()).await?;
                self.saved = saved;
                self.file_models.write().await.clear();
                self.memory_enabled.store(
                    self.saved.preferences.agent_settings.memory_enabled,
                    std::sync::atomic::Ordering::Relaxed,
                );
                self.follow_web_search_switch();
                self.personal_train_ok.store(
                    self.saved.preferences.agent_settings.personal_train_ok,
                    std::sync::atomic::Ordering::Relaxed,
                );
                self.publish_memory().await;
                if let Some(active) = self.saved.preferences.active.clone() {
                    let _ = self.activate(&active, false).await;
                }
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
                self.emit(ModelEvent::Notice(
                    "Saved your Personal AI instructions and behavior settings.".into(),
                ))
                .await;
            }
            ModelCommand::SetOnboardingCompleted { completed } => {
                let mut saved = self.saved.clone();
                saved.preferences.onboarding_completed = completed;
                self.persist(saved.clone()).await?;
                self.saved = saved;
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
            }
            ModelCommand::Activate { key } => self.activate(&key, true).await?,
            ModelCommand::SetTierRouting { routing } => self.set_tier_routing(routing).await?,
            ModelCommand::SetResearchPreferences { preferences } => {
                let normalized = preferences.normalized();
                let mut saved = self.saved.clone();
                saved.preferences.research = normalized.clone();
                self.persist(saved.clone()).await?;
                self.saved = saved;
                *self.research_preferences.write().await = normalized;
                self.emit(ModelEvent::PreferencesChanged(
                    self.saved.preferences.clone(),
                ))
                .await;
                self.emit(ModelEvent::Notice(
                    "Saved your deep research defaults.".into(),
                ))
                .await;
            }
            ModelCommand::InstallLaya => {
                let Some(dir) = self.laya.dir().map(std::path::Path::to_path_buf) else {
                    return Err(ModelError("Laya is not available in this build.".into()));
                };
                if self.laya_install.is_some() || self.laya.installed() {
                    self.emit(ModelEvent::LayaStatus(self.laya.status())).await;
                    return Ok(());
                }
                let progress = self.laya_progress.0.clone();
                self.emit(ModelEvent::LayaStatus(LayaStatus::Downloading {
                    received: 0,
                    total: sovra_core::ai_tiers::laya_download_bytes(),
                }))
                .await;
                self.laya_install = Some(self.jobs.spawn(async move {
                    Completed::LayaInstalled(crate::ai_tiers::install(dir, progress).await)
                }));
            }
            ModelCommand::CancelLayaInstall => {
                if let Some(job) = self.laya_install.take() {
                    job.abort();
                    if let Some(dir) = self.laya.dir() {
                        let _ = crate::ai_tiers::uninstall(&dir.with_extension("download")).await;
                    }
                }
                self.emit(ModelEvent::LayaStatus(self.laya.status())).await;
            }
            ModelCommand::RemoveLaya => {
                if let Some(job) = self.laya_install.take() {
                    job.abort();
                }
                self.laya.forget();
                if let Some(dir) = self.laya.dir() {
                    crate::ai_tiers::uninstall(dir).await.map_err(ModelError)?;
                }
                self.emit(ModelEvent::LayaStatus(self.laya.status())).await;
            }
            ModelCommand::TestTierDecision { prompt } => {
                let routing = self.saved.preferences.tier_routing.clone();
                let laya = self.laya.clone();
                self.jobs.spawn(async move {
                    if routing.sorter == Sorter::Laya && laya.installed() && !laya.is_loaded() {
                        let loading = laya.clone();
                        let _ = tokio::task::spawn_blocking(move || loading.load_blocking()).await;
                    }
                    let decision = crate::ai_tiers::decide(
                        &routing,
                        &laya,
                        &prompt,
                        crate::ai_tiers::TEST_DEADLINE,
                    )
                    .await;
                    Completed::TierTest { prompt, decision }
                });
            }
            ModelCommand::AssignPurpose { purpose, key } => {
                self.assign_purpose(purpose, key).await?;
            }
            ModelCommand::FetchDetails { key } => {
                let connection = self.connection(&key.connection_id)?;
                let model = self.find_model(&key)?;
                // One fetch per model at a time, however often it scrolls into view.
                if !model.details_loaded && !self.details_in_flight.contains(&key) {
                    let provider = self.provider(connection.kind)?;
                    let secret = self.secret(&connection).await?;
                    self.details_in_flight.insert(key.clone());
                    let generation = *self.generations.get(&connection.id).unwrap_or(&0);
                    let readiness = self.readiness.clone();
                    self.jobs.spawn(async move {
                        let result = async {
                            ensure_ready(readiness.as_deref(), &connection).await?;
                            provider
                                .details(&connection, &secret, &model)
                                .await
                                .map(Box::new)
                        }
                        .await;
                        Completed::Details {
                            key,
                            generation,
                            result,
                        }
                    });
                }
            }
            ModelCommand::GetReady => self.get_ready(),
            ModelCommand::PullOllama {
                connection_id,
                model,
            } => {
                if self.pull.is_some() {
                    return Err(ModelError("An Ollama download is already running.".into()));
                }
                let connection = self.connection(&connection_id)?;
                if connection.kind != ProviderKind::Ollama {
                    return Err(ModelError("Downloads require an Ollama connection.".into()));
                }
                let secret = self.secret(&connection).await?;
                let progress = self.pull_progress.0.clone();
                self.pull_generation += 1;
                let generation = self.pull_generation;
                let label = format!("{} · {model}", connection.name);
                self.emit(ModelEvent::PullProgress(Some(format!(
                    "{label} · Connecting to Ollama…"
                ))))
                .await;
                let id = connection_id.clone();
                let readiness = self.readiness.clone();
                let task = self.jobs.spawn(async move {
                    let result = async {
                        ensure_ready(readiness.as_deref(), &connection).await?;
                        sovra_providers::pull_ollama(&connection, &secret, &model, move |message| {
                            let progress = progress.clone();
                            let message = format!("{label} · {message}");
                            Box::pin(async move {
                                let _ = progress.send((generation, message)).await;
                            })
                        })
                        .await
                    }
                    .await;
                    Completed::Pull {
                        connection_id,
                        generation,
                        result,
                    }
                });
                self.pull = Some(RunningPull {
                    connection_id: id,
                    generation,
                    task,
                });
            }
            ModelCommand::CancelPull => {
                if let Some(pull) = self.pull.take() {
                    pull.task.abort();
                }
                self.emit(ModelEvent::PullProgress(None)).await;
                self.emit(ModelEvent::Notice(
                    "Download connection closed. Ollama may keep partial layers for a later retry."
                        .into(),
                ))
                .await;
            }
            ModelCommand::RefreshOllamaLibrary => {
                if let Some(previous) = self.library_refresh.take() {
                    previous.abort();
                }
                self.library_generation += 1;
                let generation = self.library_generation;
                self.ollama_library.loading = true;
                self.ollama_library.error = None;
                self.emit(ModelEvent::OllamaLibraryLoading).await;
                self.library_refresh = Some(self.jobs.spawn(async move {
                    Completed::OllamaLibrary {
                        generation,
                        result: sovra_providers::fetch_ollama_library().await,
                    }
                }));
            }
        }
        Ok(())
    }

    fn find_model(&self, key: &ModelKey) -> Result<ModelInfo, ModelError> {
        self.catalogs.get(&key.connection_id).and_then(|c| c.snapshot.models.iter().find(|m| m.id == key.model_id)).cloned()
            .or_else(|| self.saved.connections.iter().find(|c| c.id == key.connection_id)?.manual_models.iter().find(|m| m.id == key.model_id).cloned())
            .ok_or_else(|| ModelError("This model is no longer in the catalog. Refresh the connection and select a model.".into()))
    }

    /// Checks that `key` names a chat model on a usable connection and works
    /// out what its harness would be built from.
    fn prepare(&self, key: &ModelKey) -> Result<Prepared, ModelError> {
        let connection = self.connection(&key.connection_id)?;
        let mut model = self.find_model(key)?;
        if let Some(reason) = model.chat_unavailable_reason() {
            return Err(ModelError(reason.into()));
        }
        let mut agent = self.agent.clone();
        agent.instruction = self
            .saved
            .preferences
            .agent_settings
            .compose_system_instruction(&self.agent.instruction, &self.saved.preferences.language);
        if !self.saved.preferences.agent_settings.tools_enabled {
            model.supported_parameters.retain(|p| p != "tools");
        }
        Ok(Prepared {
            connection,
            model,
            agent,
        })
    }

    /// Reads the saved key and builds the harness.
    async fn build(
        &self,
        prepared: &Prepared,
        thinking: ThinkingLevel,
    ) -> Result<AdkHarness, ModelError> {
        let connection = &prepared.connection;
        let secret = self.secret(connection).await?;
        if connection.authentication != Authentication::None && secret.0.is_empty() {
            return Err(ModelError(format!(
                "Add an API key to {} before using this model.",
                connection.name
            )));
        }
        AdkHarness::from_selected_model_with_readiness(
            &prepared.agent,
            connection,
            &prepared.model,
            &secret,
            thinking,
            self.readiness.clone(),
        )
        .map_err(|_| {
            ModelError(
                "Could not configure this model. Check its connection URL and authentication settings."
                    .into(),
            )
        })
    }

    async fn configure_model(
        &self,
        key: &ModelKey,
        thinking: ThinkingLevel,
    ) -> Result<(AdkHarness, ModelInfo, ModelConnection), ModelError> {
        let prepared = self.prepare(key)?;
        let harness = self.build(&prepared, thinking).await?;
        Ok((harness, prepared.model, prepared.connection))
    }

    /// The harness for `key` at `thinking`, built only when there is none yet
    /// from the same connection, model details and instructions. Every finished
    /// catalogue refresh asks for these again; handing back the one in use
    /// keeps a phone chat's earlier turns and saves a keychain read.
    async fn execution_for(
        &mut self,
        key: &ModelKey,
        thinking: ThinkingLevel,
    ) -> Result<(ModelExecution, ModelInfo, ModelConnection), ModelError> {
        let prepared = self.prepare(key)?;
        let found = self.built.iter().position(|built| {
            built.key == *key
                && built.thinking == thinking
                && built.connection == prepared.connection
                && built.model == prepared.model
                && built.instruction == prepared.agent.instruction
        });
        let built = if let Some(at) = found {
            self.built.remove(at)
        } else {
            let harness = self.build(&prepared, thinking).await?;
            Built {
                key: key.clone(),
                thinking,
                connection: prepared.connection.clone(),
                model: prepared.model.clone(),
                instruction: prepared.agent.instruction.clone(),
                execution: ModelExecution::Selected {
                    harness: Box::new(harness),
                    timeout: sovra_providers::model_turn_timeout(&prepared.connection),
                },
            }
        };
        let execution = built.execution.clone();
        // An older build of the same choice is of no more use.
        self.built
            .retain(|other| other.key != *key || other.thinking != thinking);
        self.built.push(built);
        if self.built.len() > MAX_BUILT {
            self.built.remove(0);
        }
        Ok((execution, prepared.model, prepared.connection))
    }

    /// Drops what was built for a connection whose key or details were saved
    /// again: the key is not compared, so a kept harness could hold the old one.
    fn forget_built(&mut self, connection_id: &str) {
        self.built
            .retain(|built| built.key.connection_id != connection_id);
    }

    async fn activate(&mut self, key: &ModelKey, persist: bool) -> Result<(), ModelError> {
        let (harness, model, connection) = self
            .configure_model(key, self.saved.preferences.tier_routing.chat_thinking)
            .await?;
        if persist {
            let mut saved = self.saved.clone();
            saved.preferences.active = Some(key.clone());
            self.persist(saved.clone()).await?;
            self.saved = saved;
        }
        *self.execution.write().await = ModelExecution::Selected {
            harness: Box::new(harness),
            timeout: sovra_providers::model_turn_timeout(&connection),
        };
        self.active_abilities = Some(Abilities::of(&model));
        self.publish_memory().await;
        self.rebuild_file_models().await;
        self.emit(ModelEvent::PreferencesChanged(
            self.saved.preferences.clone(),
        ))
        .await;
        self.emit(ModelEvent::ActiveModelStatus { problem: None })
            .await;
        if persist {
            self.emit(ModelEvent::Notice(format!(
                "{} is now the chat model. New model sessions start with fresh provider history.",
                model.name
            )))
            .await;
        }
        Ok(())
    }

    /// Whether the list now says something else about what the chat model can do than when
    /// it was set up. Sovra starts from the saved list and reads a new one just after, and
    /// used to go by the old one until it was closed.
    fn can_do_something_else(&self, active: &ModelKey) -> bool {
        self.prepare(active).is_ok_and(|prepared| {
            self.active_abilities.as_ref() != Some(&Abilities::of(&prepared.model))
        })
    }

    async fn rebuild_file_models(&mut self) {
        let mut executions = BTreeMap::new();
        for purpose in ModelPurpose::ALL {
            let key = self.saved.preferences.file_model(purpose).cloned();
            let Some(key) = key else {
                continue;
            };
            // The chat model's own harness serves a file kind that uses it.
            let active = self.saved.preferences.active.as_ref() == Some(&key);
            let ready = if active {
                match self.prepare(&key) {
                    Ok(prepared) => Ok((
                        self.execution.read().await.clone(),
                        prepared.model,
                        prepared.connection,
                    )),
                    Err(error) => Err(error),
                }
            } else {
                self.execution_for(&key, ThinkingLevel::ModelDefault).await
            };
            if let Ok((execution, model, connection)) = ready
                && purpose.accepts(&model, connection.kind)
            {
                executions.insert(
                    purpose,
                    FileModel {
                        model,
                        provider: connection.kind,
                        execution,
                    },
                );
            }
        }
        *self.file_models.write().await = executions;
        self.rebuild_tiers().await;
    }

    async fn assign_purpose(
        &mut self,
        purpose: ModelPurpose,
        key: Option<ModelKey>,
    ) -> Result<(), ModelError> {
        if let Some(key) = &key {
            let (_, model, connection) = self
                .configure_model(key, ThinkingLevel::ModelDefault)
                .await?;
            if !purpose.accepts(&model, connection.kind) {
                return Err(ModelError(format!(
                    "Choose a model that can {}. This model or connection cannot handle that kind of input.",
                    purpose.label().to_lowercase()
                )));
            }
        }
        let mut saved = self.saved.clone();
        match key {
            Some(key) => {
                saved.preferences.purposes.insert(purpose, key);
            }
            None => {
                saved.preferences.purposes.remove(&purpose);
            }
        }
        self.persist(saved.clone()).await?;
        self.saved = saved;
        self.publish_memory().await;
        self.rebuild_file_models().await;
        self.emit(ModelEvent::PreferencesChanged(
            self.saved.preferences.clone(),
        ))
        .await;
        self.emit(ModelEvent::Notice(format!(
            "Saved: {}. Your chat and attachments are waiting for you.",
            purpose.label()
        )))
        .await;
        Ok(())
    }

    async fn draft_secret(
        &self,
        connection: &ModelConnection,
        credential: CredentialChange,
    ) -> Result<ModelSecret, ModelError> {
        match credential {
            CredentialChange::Replace(secret) => {
                if secret.0.chars().any(char::is_control) {
                    return Err(ModelError(
                        "API keys cannot contain control characters.".into(),
                    ));
                }
                Ok(ModelSecret(secret.0.trim().to_owned()))
            }
            CredentialChange::Remove => Ok(ModelSecret::default()),
            CredentialChange::Keep => {
                if let Ok(existing) = self.connection(&connection.id) {
                    if existing.kind != connection.kind
                        || existing.base_url != connection.base_url
                        || existing.authentication != connection.authentication
                        || existing.api_key_header != connection.api_key_header
                    {
                        if existing.has_credential || existing.environment_credential {
                            return Err(ModelError("Re-enter the API key for the new destination, or clear the saved key. Existing credentials are not forwarded to a changed server.".into()));
                        }
                        return Ok(ModelSecret::default());
                    }
                    self.secret(&existing).await
                } else {
                    Ok(ModelSecret::default())
                }
            }
        }
    }

    async fn save_connection(
        &mut self,
        connection: ModelConnection,
        change: CredentialChange,
    ) -> Result<(), ModelError> {
        let mut connection = validate_connection(&connection)?;
        let secret = self.draft_secret(&connection, change.clone()).await?;
        if matches!(change, CredentialChange::Replace(_)) {
            sovra_providers::verify_key(&connection, &secret).await?;
        }
        let old = self
            .saved
            .connections
            .iter()
            .find(|c| c.id == connection.id)
            .cloned();
        let old_secret = if let Some(old) = &old {
            self.secret(old).await?
        } else {
            ModelSecret::default()
        };
        connection.has_credential = match &change {
            CredentialChange::Keep => old.as_ref().is_some_and(|c| c.has_credential),
            CredentialChange::Replace(_) => !secret.0.is_empty(),
            CredentialChange::Remove => false,
        };
        connection.environment_credential = self.repository.has_environment_key(&connection);
        let preview_secret = if !secret.0.is_empty() {
            secret.clone()
        } else if connection.environment_credential {
            self.secret(&connection).await.unwrap_or_default()
        } else {
            ModelSecret::default()
        };
        connection.key_preview = preview_secret.masked_preview();
        let mut saved = self.saved.clone();
        if let Some(existing) = saved.connections.iter_mut().find(|c| c.id == connection.id) {
            *existing = connection.clone();
        } else {
            saved.connections.push(connection.clone());
        }
        let repository = self.repository.clone();
        let id = connection.id.clone();
        let rollback = old.clone();
        let saved_copy = saved.clone();
        blocking(move || {
            if !matches!(change, CredentialChange::Keep) {
                if secret.0.is_empty() {
                    repository.delete_credential(&id)?;
                } else {
                    repository.set_credential(&id, &secret)?;
                }
            }
            if let Err(error) = repository.save(&saved_copy) {
                if !matches!(change, CredentialChange::Keep) {
                    if rollback.is_some_and(|c| c.has_credential) {
                        let _ = repository.set_credential(&id, &old_secret);
                    } else {
                        let _ = repository.delete_credential(&id);
                    }
                }
                return Err(error);
            }
            Ok(())
        })
        .await?;
        self.saved = saved;
        self.file_models.write().await.clear();
        self.forget_built(&connection.id);
        if let Some(job) = self.refreshes.remove(&connection.id) {
            job.abort();
        }
        *self.generations.entry(connection.id.clone()).or_default() += 1;
        self.cancel_connection_pull(&connection.id).await;
        // Invalidate results for a changed destination before publishing new metadata.
        if old
            .as_ref()
            .is_some_and(|c| c.base_url != connection.base_url || c.kind != connection.kind)
        {
            self.catalogs.remove(&connection.id);
            let repository = self.repository.clone();
            let id = connection.id.clone();
            // The connection is saved by now. A stale model list that could not
            // be removed is replaced by the refresh below; it must not stop the
            // new address and key from being put to use.
            if let Err(error) = blocking(move || repository.delete_catalog(&id)).await {
                tracing::warn!(%error, id = %connection.id, "old model list not removed");
            }
        }
        let catalog = self.catalogs.entry(connection.id.clone()).or_default();
        catalog.loading = false;
        catalog.error = None;
        catalog.snapshot.models.retain(|m| !m.manual);
        merge_manual(&mut catalog.snapshot.models, &connection.manual_models);
        let snapshot = catalog.snapshot.clone();
        let cached = catalog.cached;
        // Re-activate before announcing the saved key: the UI may send a waiting
        // message the moment it sees the key, and that must reach a ready model.
        if let Some(active) = self.saved.preferences.active.clone()
            && active.connection_id == connection.id
            && let Err(error) = self.activate(&active, false).await
        {
            self.mark_unavailable(error.0).await;
        }
        self.publish().await;
        self.emit(ModelEvent::CatalogLoaded {
            connection_id: connection.id.clone(),
            snapshot,
            cached,
        })
        .await;
        self.emit(ModelEvent::ConnectionSaved {
            id: connection.id.clone(),
        })
        .await;
        self.emit(ModelEvent::Notice(
            "Saved. Any key is kept safely in this computer's keychain.".into(),
        ))
        .await;
        self.refresh(&connection.id, true).await
    }

    async fn delete_connection(&mut self, id: &str) -> Result<(), ModelError> {
        // A connection that could not be used may have nothing to clean up
        // (its id may not even name a file); removing it must still succeed.
        let unusable = self
            .saved
            .connections
            .iter()
            .any(|c| c.id == id && c.problem.is_some());
        let mut saved = self.saved.clone();
        saved.connections.retain(|c| c.id != id);
        saved
            .preferences
            .purposes
            .retain(|_, key| key.connection_id != id);
        saved
            .preferences
            .favorites
            .retain(|k| k.connection_id != id);
        saved.preferences.tier_routing.forget_connection(id);
        let removed_active = saved
            .preferences
            .active
            .as_ref()
            .is_some_and(|k| k.connection_id == id);
        if removed_active {
            saved.preferences.active = None;
        }
        self.persist(saved.clone()).await?;
        self.saved = saved;
        if removed_active {
            *self.execution.write().await = ModelExecution::Unavailable(
                "The active connection was removed. Choose another model in Models.".into(),
            );
        }
        self.publish_memory().await;
        if let Some(job) = self.refreshes.remove(id) {
            job.abort();
        }
        self.generations.remove(id);
        self.cancel_connection_pull(id).await;
        self.catalogs.remove(id);
        self.forget_built(id);
        self.details_in_flight.retain(|key| key.connection_id != id);
        let repository = self.repository.clone();
        let id_owned = id.to_owned();
        // The key first, and both whatever happens to the other: a model list
        // that will not delete must never leave the key behind in the keychain
        // for a connection that can no longer be chosen to try again.
        let cleanup = blocking(move || {
            let key = repository.delete_credential(&id_owned);
            let list = repository.delete_catalog(&id_owned);
            key.and(list)
        })
        .await;
        self.emit(ModelEvent::ConnectionDeleted { id: id.to_owned() })
            .await;
        self.publish().await;
        match cleanup {
            Err(error) if unusable => {
                tracing::warn!(%id, %error, "nothing to clean up for an unusable connection");
            }
            other => other?,
        }
        self.emit(ModelEvent::Notice(
            "Connection removed. Nothing was deleted from the service itself.".into(),
        ))
        .await;
        Ok(())
    }

    async fn cancel_connection_pull(&mut self, id: &str) {
        if self
            .pull
            .as_ref()
            .is_some_and(|pull| pull.connection_id == id)
        {
            if let Some(pull) = self.pull.take() {
                pull.task.abort();
            }
            self.emit(ModelEvent::PullProgress(None)).await;
        }
    }

    async fn completed(&mut self, completed: Completed) {
        // Only results that can change which models are usable rebuild the
        // helpers' models. A rebuilt one starts with no memory of a phone
        // chat's earlier turns, so it is not done for a test or for Laya.
        let rebuilds = match &completed {
            Completed::Catalog { .. } | Completed::Details { .. } | Completed::Pull { .. } => true,
            Completed::Test(_)
            | Completed::LayaInstalled(_)
            | Completed::LayaLoaded(_)
            | Completed::Ready
            | Completed::TierTest { .. }
            | Completed::Hardware(_)
            | Completed::OllamaLibrary { .. } => false,
        };
        match completed {
            Completed::Ready => self.getting_ready = false,
            Completed::LayaInstalled(result) => {
                self.laya_install = None;
                match result {
                    Ok(()) => {
                        self.emit(ModelEvent::LayaStatus(self.laya.status())).await;
                        self.preload_laya();
                    }
                    Err(message) => {
                        self.emit(ModelEvent::LayaStatus(LayaStatus::Failed(message)))
                            .await;
                    }
                }
            }
            Completed::LayaLoaded(result) => {
                self.laya_loading = false;
                // Switched off, or another sorter chosen, while it was loading.
                self.let_idle_laya_go();
                let status = match result {
                    Ok(()) => self.laya.status(),
                    Err(message) => {
                        tracing::warn!(%message, "Laya could not load");
                        LayaStatus::Failed(format!(
                            "Laya could not start: {message}. The quick sorter is used instead."
                        ))
                    }
                };
                self.emit(ModelEvent::LayaStatus(status)).await;
            }
            Completed::TierTest { prompt, decision } => {
                // A question can be tried while sorting is off.
                self.let_idle_laya_go();
                self.emit(ModelEvent::LayaStatus(self.laya.status())).await;
                self.emit(ModelEvent::TierTested { prompt, decision }).await;
            }
            Completed::Hardware(info) => {
                self.hardware = Some(info.clone());
                self.emit(ModelEvent::HardwareLoaded(info)).await;
            }
            Completed::OllamaLibrary { generation, result } => {
                if generation != self.library_generation {
                    return;
                }
                self.library_refresh = None;
                match result {
                    Ok(models) => {
                        let fetched_at = now();
                        self.ollama_library = sovra_core::models::OllamaLibraryState {
                            models: models.clone(),
                            fetched_at,
                            loading: false,
                            cached: false,
                            error: None,
                        };
                        self.emit(ModelEvent::OllamaLibraryLoaded {
                            models: models.clone(),
                            fetched_at,
                            cached: false,
                        })
                        .await;
                        let repository = self.repository.clone();
                        let _ =
                            blocking(move || repository.save_ollama_library(&models, fetched_at))
                                .await;
                    }
                    Err(error) => {
                        self.ollama_library.loading = false;
                        self.ollama_library.error = Some(error.0.clone());
                        self.emit(ModelEvent::OllamaLibraryFailed(error.0)).await;
                    }
                }
            }
            Completed::Catalog {
                connection,
                generation,
                result,
            } => {
                if self.generations.get(&connection.id) != Some(&generation) {
                    return;
                }
                self.refreshes.remove(&connection.id);
                match result {
                    Ok(mut models) => {
                        merge_manual(&mut models, &connection.manual_models);
                        let snapshot = CatalogSnapshot {
                            models,
                            fetched_at: now(),
                        };
                        self.catalogs.insert(
                            connection.id.clone(),
                            CatalogState {
                                snapshot: snapshot.clone(),
                                ..CatalogState::default()
                            },
                        );
                        self.emit(ModelEvent::CatalogLoaded {
                            connection_id: connection.id.clone(),
                            snapshot: snapshot.clone(),
                            cached: false,
                        })
                        .await;
                        let repository = self.repository.clone();
                        let id = connection.id.clone();
                        if let Err(error) =
                            blocking(move || repository.save_catalog(&id, &snapshot)).await
                        {
                            self.emit(ModelEvent::Error(error.0)).await;
                        }
                        if let Some(active) = self.saved.preferences.active.clone()
                            && active.connection_id == connection.id
                        {
                            let unavailable = matches!(
                                *self.execution.read().await,
                                ModelExecution::Unavailable(_)
                            );
                            if self.find_model(&active).is_err() {
                                self.mark_unavailable(
                                    "it is no longer offered by this service.".to_owned(),
                                )
                                .await;
                            } else if unavailable {
                                if let Err(error) = self.activate(&active, false).await {
                                    self.mark_unavailable(error.0).await;
                                }
                            } else if self.can_do_something_else(&active)
                                && let Err(error) = self.activate(&active, false).await
                            {
                                // The one in use still answers.
                                tracing::warn!(%error, "the chat model kept its older details");
                            }
                        }
                    }
                    Err(error) => {
                        let catalog = self.catalogs.entry(connection.id.clone()).or_default();
                        catalog.loading = false;
                        catalog.error = Some(error.0.clone());
                        self.emit(ModelEvent::CatalogFailed {
                            connection_id: connection.id,
                            message: error.0,
                        })
                        .await;
                    }
                }
            }
            Completed::Details {
                key,
                generation,
                result,
            } => {
                self.details_in_flight.remove(&key);
                if self
                    .generations
                    .get(&key.connection_id)
                    .copied()
                    .unwrap_or(0)
                    != generation
                    || self.connection(&key.connection_id).is_err()
                {
                    return;
                }
                match result {
                    Ok(model) => {
                        if let Some(snapshot) = self.catalogs.get_mut(&key.connection_id)
                            && let Some(existing) = snapshot
                                .snapshot
                                .models
                                .iter_mut()
                                .find(|m| m.id == key.model_id)
                        {
                            *existing = (*model).clone();
                        }
                        // Background consumers resolve capabilities from the saved
                        // catalogue. Publish the choice only after saving its details.
                        if let Some(catalog) = self.catalogs.get(&key.connection_id) {
                            let snapshot = catalog.snapshot.clone();
                            let id = key.connection_id.clone();
                            let repository = self.repository.clone();
                            if let Err(error) =
                                blocking(move || repository.save_catalog(&id, &snapshot)).await
                            {
                                self.emit(ModelEvent::Error(error.0)).await;
                                return;
                            }
                        }
                        self.emit(ModelEvent::DetailsLoaded { key, model }).await;
                    }
                    Err(error) => self.emit(ModelEvent::Error(error.0)).await,
                }
            }
            Completed::Test(result) => match result {
                Ok(message) => self.emit(ModelEvent::Notice(message)).await,
                Err(error) => self.emit(ModelEvent::Error(error.0)).await,
            },
            Completed::Pull {
                connection_id,
                generation,
                result,
            } => {
                if self
                    .pull
                    .as_ref()
                    .is_none_or(|pull| pull.generation != generation)
                {
                    return;
                }
                // The completion and progress channels can become ready together.
                // Deliver queued progress for this download before clearing it.
                while let Ok((progress_generation, message)) = self.pull_progress.1.try_recv() {
                    if progress_generation == generation {
                        self.emit(ModelEvent::PullProgress(Some(message))).await;
                    }
                }
                self.pull = None;
                self.emit(ModelEvent::PullProgress(None)).await;
                match result {
                    Ok(()) => {
                        self.emit(ModelEvent::Notice(
                            "Model downloaded. Refreshing Ollama…".into(),
                        ))
                        .await;
                        if let Err(error) = self.refresh(&connection_id, true).await {
                            self.emit(ModelEvent::Error(error.0)).await;
                        }
                    }
                    Err(error) => self.emit(ModelEvent::Error(error.0)).await,
                }
            }
        }
        if rebuilds {
            self.publish_memory().await;
            self.rebuild_file_models().await;
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn merge_manual(models: &mut Vec<ModelInfo>, manual: &[ModelInfo]) {
    for model in manual {
        models.retain(|m| m.id != model.id);
        models.push(model.clone());
    }
}
