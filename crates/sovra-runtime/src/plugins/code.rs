//! Switched-on code plugins as chat tools. The skills worker refreshes the set
//! after every library change; a chat turn takes a snapshot of the offers, and its
//! calls run the plugin's module in the sealed box on a blocking thread.
//!
//! Network access goes through [`Gate`]: the core request checks, then a lookup
//! that refuses this computer and the local network, then a bounded HTTPS request
//! without redirects. Nothing else reaches the module.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sovra_core::mcp::{RemoteCall, RemoteOutput, RemoteToolCaller, TOOL_FAILED_TEXT, ToolOffer};
use sovra_core::plugins::{
    CODE_API_VERSION, CodeFetch, CodeFetchReply, CodeHost, LoadedCode, MAX_FETCH_REPLY_BYTES,
    PLUGIN_SERVICE_PREFIX, PluginCodeEngine, PluginLibrary, PluginStore, WORKSPACE_API_VERSION,
    check_fetch, public_address,
};

/// Longest a tool call may take, including its internet requests.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);

/// One switched-on plugin whose code loaded.
struct Running {
    /// The package it came from and the module inside, so a refresh that finds the
    /// same package again reuses all of this without reading it from disk.
    package_sha256: String,
    module_sha256: String,
    title: String,
    network: Vec<String>,
    code: Arc<dyn LoadedCode>,
    offers: Vec<ToolOffer>,
}

/// The code plugins chat turns may use. Shared by the skills worker (writer) and
/// chat turns (readers). The mining log is the history of what already happened.
/// It is not the on-screen activity list.
pub(crate) struct CodeTools {
    running: RwLock<HashMap<String, Arc<Running>>>,
    /// Compiled modules by checksum, so turning another plugin on or off does not
    /// recompile every module.
    compiled: RwLock<HashMap<String, Arc<dyn LoadedCode>>>,
    /// One internet client for every plugin request, so connections and TLS setup
    /// are reused instead of rebuilt for each fetch.
    http: OnceLock<reqwest::Client>,
    workspace_slots: OnceLock<Arc<tokio::sync::Semaphore>>,
    mining: Arc<Mutex<sovra_core::mining::MiningLog>>,
    next_id: AtomicU64,
}

impl Default for CodeTools {
    fn default() -> Self {
        Self {
            running: RwLock::new(HashMap::new()),
            compiled: RwLock::new(HashMap::new()),
            http: OnceLock::new(),
            workspace_slots: OnceLock::new(),
            mining: Arc::new(Mutex::new(sovra_core::mining::MiningLog::default())),
            next_id: AtomicU64::new(1),
        }
    }
}

impl std::fmt::Debug for CodeTools {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CodeTools")
    }
}

impl CodeTools {
    /// Stores one thing that already happened. Private reasoning is cleared and
    /// never written. A full history or an unusable activity is skipped.
    pub(crate) fn record_happened(&self, mut draft: sovra_core::mining::ObservationDraft) {
        draft.id = format!("m{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        draft.at_ms = now_ms();
        draft.reasoning = None;
        draft.activity = sovra_core::mining::bounded_activity(&draft.activity, "plugin-action");
        let mut log = lock_mining(&self.mining);
        let _ = log.record(draft);
    }

    /// The Skills action, the Knowledge place, and `/find-patterns`. Nothing here starts training.
    /// `helpers` are the existing helpers to rank from this history.
    pub(crate) fn discover_for_person(
        &self,
        query: &str,
        helpers: &[String],
    ) -> sovra_core::mining::DiscoveryReport {
        let mut log = lock_mining(&self.mining);
        let report = log.present_with(now_ms(), query, helpers);
        debug_assert!(!report.starts_training && !report.leaves_computer);
        report
    }

    /// Names the helper with more successes. Does not start training.
    pub(crate) fn recommend_for_person(
        &self,
        helpers: &[String],
    ) -> sovra_core::mining::DiscoveryReport {
        let log = lock_mining(&self.mining);
        let message = log.recommendation(helpers).map_or_else(
            || sovra_core::mining::NOTHING_FOUND.to_owned(),
            |choice| sovra_core::mining::try_first_sentence(&choice),
        );
        debug_assert!(!log.suggestion_effects().starts_training);
        sovra_core::mining::DiscoveryReport {
            message,
            starts_training: false,
            leaves_computer: false,
            insight_count: 0,
            offer: None,
        }
    }

    /// Labels saved material. Does not start training or leave the computer.
    pub(crate) fn teaching_for_person(&self) -> sovra_core::mining::DiscoveryReport {
        let log = lock_mining(&self.mining);
        let labels = log.teaching();
        let message = if labels.is_empty() {
            sovra_core::mining::NOTHING_FOUND.to_owned()
        } else {
            labels
                .iter()
                .map(sovra_core::mining::teaching_sentence)
                .collect::<Vec<_>>()
                .join("\n")
        };
        debug_assert!(!log.suggestion_effects().leaves_computer);
        sovra_core::mining::DiscoveryReport {
            message,
            starts_training: false,
            leaves_computer: false,
            insight_count: 0,
            offer: None,
        }
    }

    /// The explicit confirm. Returns the skill only after the proposal is confirmed.
    pub(crate) fn confirm_helper(&self, name: &str) -> Result<sovra_core::skills::Skill, String> {
        let mut log = lock_mining(&self.mining);
        let proposal = log.confirm_named(name).map_err(|error| error.to_string())?;
        sovra_core::mining::skill_from_confirmed(&proposal).map_err(|error| error.to_string())
    }

    pub(crate) fn answer_plugin(
        &self,
        plugin_id: &str,
        query: &sovra_core::mining::HostQuery,
    ) -> Result<sovra_core::mining::HostAnswer, String> {
        let mut log = lock_mining(&self.mining);
        log.answer(plugin_id, query, now_ms())
            .map_err(|error| error.to_string())
    }

    pub(crate) fn mining_log(&self) -> Arc<Mutex<sovra_core::mining::MiningLog>> {
        Arc::clone(&self.mining)
    }

    /// A helper finished. The activity is the helper's name, so a later look can
    /// see how often it succeeded. Private wording is not stored.
    pub(crate) fn note_helper(
        &self,
        run_id: &str,
        name: &str,
        outcome: sovra_core::mining::Outcome,
    ) {
        if !sovra_core::skills::valid_name(name) {
            return;
        }
        self.record_happened(sovra_core::mining::ObservationDraft {
            id: String::new(),
            run_id: run_id.to_owned(),
            at_ms: 0,
            activity: name.to_owned(),
            actor: sovra_core::mining::ActorKind::Agent,
            plugin_id: None,
            model_id: None,
            tool_id: None,
            duration_ms: None,
            token_usage: None,
            outcome,
            consent: sovra_core::mining::ConsentScope::Local,
            source_refs: Vec::new(),
            reasoning: None,
        });
    }

    /// Material saved on this computer, cited so teaching labels can name it.
    pub(crate) fn note_saved_material(
        &self,
        run_id: &str,
        source_id: &str,
        outcome: sovra_core::mining::Outcome,
    ) {
        let source_id = source_id.trim();
        if source_id.is_empty() || source_id.len() > 128 {
            return;
        }
        let mut run_id = if run_id.trim().is_empty() {
            "saved-work".to_owned()
        } else {
            run_id.trim().to_owned()
        };
        if run_id.len() > 128 {
            run_id.truncate(128);
        }
        self.record_happened(sovra_core::mining::ObservationDraft {
            id: String::new(),
            run_id,
            at_ms: 0,
            activity: "saved-work".into(),
            actor: sovra_core::mining::ActorKind::Agent,
            plugin_id: None,
            model_id: None,
            tool_id: None,
            duration_ms: None,
            token_usage: None,
            outcome,
            consent: sovra_core::mining::ConsentScope::Local,
            source_refs: vec![sovra_core::mining::SourceRef {
                id: source_id.to_owned(),
                revision: 1,
            }],
            reasoning: None,
        });
    }

    /// An agent turn started. The person's words are not copied into the history.
    pub(crate) fn note_agent_turn(&self, run_id: &str) {
        self.record_happened(sovra_core::mining::ObservationDraft {
            id: String::new(),
            run_id: run_id.to_owned(),
            at_ms: 0,
            activity: "agent-turn".into(),
            actor: sovra_core::mining::ActorKind::Agent,
            plugin_id: None,
            model_id: None,
            tool_id: None,
            duration_ms: None,
            token_usage: None,
            outcome: sovra_core::mining::Outcome::Unknown,
            consent: sovra_core::mining::ConsentScope::Local,
            source_refs: Vec::new(),
            reasoning: None,
        });
    }

    /// An instruction plugin was selected for a turn. Only its identity is kept.
    pub(crate) fn note_instruction(&self, run_id: &str, plugin_id: &str, activity: &str) {
        self.record_happened(sovra_core::mining::ObservationDraft {
            id: String::new(),
            run_id: run_id.to_owned(),
            at_ms: 0,
            activity: activity.to_owned(),
            actor: sovra_core::mining::ActorKind::Plugin(
                sovra_core::mining::PluginKind::Instruction,
            ),
            plugin_id: Some(plugin_id.to_owned()),
            model_id: None,
            tool_id: None,
            duration_ms: None,
            token_usage: None,
            outcome: sovra_core::mining::Outcome::Unknown,
            consent: sovra_core::mining::ConsentScope::Local,
            source_refs: Vec::new(),
            reasoning: None,
        });
    }

    /// Forwards a turn's events and, when it finishes, records that helper's outcome.
    /// A bare agent turn is not a helper, so `helper` of `None` leaves the sender as it is.
    /// The watch runs on `handle`, the same runtime that owns the turn.
    pub(crate) fn watch_helper_turn(
        handle: &tokio::runtime::Handle,
        outgoing: async_channel::Sender<sovra_core::Event>,
        code: Arc<Self>,
        session_id: String,
        helper: Option<String>,
    ) -> (
        async_channel::Sender<sovra_core::Event>,
        Option<tokio::task::JoinHandle<()>>,
    ) {
        let Some(helper) = helper.filter(|name| sovra_core::skills::valid_name(name)) else {
            return (outgoing, None);
        };
        let (incoming, received) = async_channel::unbounded();
        let task = handle.spawn(async move {
            let mut failed = false;
            let mut completed = false;
            while let Ok(event) = received.recv().await {
                match &event {
                    sovra_core::Event::AgentError { session_id: id, .. } if id == &session_id => {
                        failed = true;
                    }
                    sovra_core::Event::AgUi {
                        session_id: id,
                        event: sovra_core::AgUiEvent::RunError { .. },
                    } if id == &session_id => {
                        failed = true;
                    }
                    sovra_core::Event::AgentCompleted { session_id: id } if id == &session_id => {
                        completed = true;
                    }
                    _ => {}
                }
                if outgoing.send(event).await.is_err() {
                    break;
                }
            }
            let outcome = if failed {
                sovra_core::mining::Outcome::Failure
            } else if completed {
                sovra_core::mining::Outcome::Success
            } else {
                return;
            };
            code.note_helper(&session_id, &helper, outcome);
        });
        (incoming, Some(task))
    }

    /// Direct UI actions call only this exact package's declared tools. The slot
    /// stays owned by the blocking call even if the view closes while it runs.
    pub(crate) async fn call_workspace(
        &self,
        grant: &sovra_core::plugins::WorkspaceGrant,
        tool: String,
        arguments: serde_json::Value,
        cancelled: tokio::sync::watch::Receiver<bool>,
    ) -> Result<String, String> {
        let plugin = self
            .get(&sovra_core::plugins::code_service_id(&grant.plugin_id))
            .filter(|plugin| plugin.package_sha256 == grant.package_sha256)
            .ok_or("This plugin's tools are no longer available. Reopen its workspace.")?;
        if *cancelled.borrow() || !plugin.offers.iter().any(|offer| offer.tool.name == tool) {
            return Err("This workspace cannot call that tool.".into());
        }
        let permit = Arc::clone(
            self.workspace_slots
                .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2))),
        )
        .try_acquire_owned()
        .map_err(|_| "Two workspace tools are already running. Try again shortly.")?;
        let client = if plugin.network.is_empty() {
            None
        } else {
            Some(self.http()?)
        };
        let gate: Arc<dyn CodeHost> = Arc::new(Gate {
            allowed: plugin.network.clone(),
            client,
            deadline: Instant::now() + CALL_TIMEOUT,
            handle: tokio::runtime::Handle::current(),
            cancelled: Some(cancelled.clone()),
            mining: self.mining_log(),
            plugin_id: grant.plugin_id.clone(),
        });
        let task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            plugin.code.call(&tool, &arguments, gate)
        });
        let result = finish_blocking_call(
            task,
            CALL_TIMEOUT,
            "The workspace tool took too long. Try again.",
        )
        .await?;
        if *cancelled.borrow() {
            return Err("This workspace is closed.".into());
        }
        if result.len() > sovra_core::plugins::MAX_WORKSPACE_STATE_BYTES {
            return Err("The tool returned too much data for this workspace.".into());
        }
        Ok(result)
    }

    /// Loads the code of every switched-on plugin that has some. Blocking. A plugin
    /// whose code cannot load is left out and named in the returned issues.
    pub(crate) fn refresh(
        &self,
        library: &PluginLibrary,
        store: &dyn PluginStore,
        engine: Option<&dyn PluginCodeEngine>,
    ) -> Vec<String> {
        let mut issues = Vec::new();
        let mut running = HashMap::new();
        let mut compiled = HashMap::new();
        let previous = self
            .compiled
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let unchanged: HashMap<String, Arc<Running>> = self
            .running
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|plugin| (plugin.package_sha256.clone(), Arc::clone(plugin)))
            .collect();
        for plugin in library.installed.iter().filter(|plugin| {
            plugin.enabled
                && matches!(
                    plugin.entry.api_version,
                    CODE_API_VERSION | WORKSPACE_API_VERSION
                )
        }) {
            if let Some(same) = unchanged.get(&plugin.entry.sha256)
                && let Some(offer) = same.offers.first()
            {
                compiled.insert(same.module_sha256.clone(), Arc::clone(&same.code));
                running.insert(offer.service_id.clone(), Arc::clone(same));
                continue;
            }
            let loaded = store.package(&plugin.entry).and_then(|package| {
                let Some(code) = package.code.as_ref() else {
                    return Ok(None);
                };
                let Some(engine) = engine else {
                    return Err(sovra_core::skills::SkillError(
                        "This copy of Sovra cannot run plugin code.".into(),
                    ));
                };
                let module = if let Some(module) = previous.get(&code.module_sha256) {
                    Arc::clone(module)
                } else {
                    // The bytes that were checked are the bytes that are loaded.
                    engine.load(&code.validated_module()?, !code.network.is_empty())?
                };
                compiled.insert(code.module_sha256.clone(), Arc::clone(&module));
                Ok(Some(Running {
                    package_sha256: plugin.entry.sha256.clone(),
                    module_sha256: code.module_sha256.clone(),
                    title: package.title.clone(),
                    network: code.network.clone(),
                    code: module,
                    offers: package.tool_offers(),
                }))
            });
            match loaded {
                Ok(Some(plugin_code)) => {
                    if let Some(offer) = plugin_code.offers.first() {
                        running.insert(offer.service_id.clone(), Arc::new(plugin_code));
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(plugin = %plugin.entry.id, %error, "plugin code not loaded");
                    issues.push(format!(
                        "{}: {error} Its tools are not available. Turn this plugin off or update it.",
                        plugin.entry.title
                    ));
                }
            }
        }
        *self
            .running
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = running;
        *self
            .compiled
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = compiled;
        issues
    }

    pub(crate) fn offers(&self) -> Vec<ToolOffer> {
        let running = self
            .running
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut offers: Vec<ToolOffer> = running
            .values()
            .flat_map(|plugin| plugin.offers.iter().cloned())
            .collect();
        offers.sort_by(|a, b| (&a.service_id, &a.tool.name).cmp(&(&b.service_id, &b.tool.name)));
        offers
    }

    /// The shared internet client, built on first use.
    fn http(&self) -> Result<reqwest::Client, String> {
        if let Some(client) = self.http.get() {
            return Ok(client.clone());
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(FETCH_TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            .https_only(true)
            // A system proxy would look the address up itself, past PublicOnly.
            .no_proxy()
            .dns_resolver(Arc::new(PublicOnly))
            .user_agent("Sovra plugin")
            .build()
            .map_err(|_| "The plugin's request could not be prepared.".to_owned())?;
        Ok(self.http.get_or_init(|| client).clone())
    }

    fn get(&self, service_id: &str) -> Option<Arc<Running>> {
        self.running
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(service_id)
            .cloned()
    }
}

/// Sends each chat-turn tool call to the right place: a code plugin's sealed box,
/// or a connected service.
#[derive(Clone)]
pub(crate) struct ToolRouter {
    pub(crate) services: Arc<dyn RemoteToolCaller>,
    pub(crate) code: Arc<CodeTools>,
    pub(crate) handle: tokio::runtime::Handle,
    /// Where a chat's calls are noted, so a screen is built from answers already seen.
    pub(crate) tried: Option<crate::screens::TriedTools>,
}

impl std::fmt::Debug for ToolRouter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ToolRouter")
    }
}

#[async_trait::async_trait]
impl RemoteToolCaller for ToolRouter {
    async fn call(&self, request: RemoteCall) -> Result<RemoteOutput, String> {
        if let Some(tried) = &self.tried {
            tried.note(&request);
        }
        if !request.service_id.starts_with(PLUGIN_SERVICE_PREFIX) {
            return self.services.call(request).await;
        }
        let plugin = self.code.get(&request.service_id).ok_or_else(|| {
            "That plugin is switched off now, so its tools cannot be used.".to_owned()
        })?;
        let client = if plugin.network.is_empty() {
            None
        } else {
            Some(self.code.http()?)
        };
        let plugin_id = request
            .service_id
            .strip_prefix(PLUGIN_SERVICE_PREFIX)
            .unwrap_or_default()
            .to_owned();
        let gate: Arc<dyn CodeHost> = Arc::new(Gate {
            allowed: plugin.network.clone(),
            client,
            deadline: Instant::now() + CALL_TIMEOUT,
            handle: self.handle.clone(),
            cancelled: None,
            mining: self.code.mining_log(),
            plugin_id: plugin_id.clone(),
        });
        let title = plugin.title.clone();
        let session_id = request.session_id.clone();
        let tool_name = request.tool.clone();
        let (tool, arguments) = (request.tool, request.arguments);
        let started = Instant::now();
        let task = tokio::task::spawn_blocking(move || plugin.code.call(&tool, &arguments, gate));
        let text =
            finish_blocking_call(task, CALL_TIMEOUT, "The plugin took too long to answer.").await;
        let outcome = if text.is_ok() {
            sovra_core::mining::Outcome::Success
        } else {
            sovra_core::mining::Outcome::Failure
        };
        self.code
            .record_happened(sovra_core::mining::ObservationDraft {
                id: String::new(),
                run_id: session_id,
                at_ms: 0,
                activity: tool_name.clone(),
                actor: sovra_core::mining::ActorKind::Plugin(sovra_core::mining::PluginKind::Code),
                plugin_id: Some(plugin_id),
                model_id: None,
                tool_id: Some(tool_name),
                duration_ms: Some(elapsed_ms(started.elapsed())),
                token_usage: None,
                outcome,
                consent: sovra_core::mining::ConsentScope::Local,
                source_refs: Vec::new(),
                reasoning: None,
            });
        let text = text?;
        Ok(RemoteOutput {
            service_name: title,
            text,
            widget: None,
        })
    }
}

/// Waits for a plugin call. When the deadline wins, the caller gets the timeout
/// and the task is aborted. A result that shows up later is not reported as
/// success, and dropping the join is not what leaves the task running.
async fn finish_blocking_call(
    task: tokio::task::JoinHandle<Result<String, String>>,
    timeout: Duration,
    too_slow: &str,
) -> Result<String, String> {
    let mut task = task;
    match tokio::time::timeout(timeout, &mut task).await {
        Ok(Ok(Ok(text))) => Ok(text),
        Ok(Ok(Err(error))) => Err(error),
        Ok(Err(_)) => Err(TOOL_FAILED_TEXT.to_owned()),
        Err(_elapsed) => {
            task.abort();
            Err(too_slow.to_owned())
        }
    }
}

/// The only way plugin code reaches the internet, and the only way it reads
/// pattern measures. The plugin id is the one the host granted.
struct Gate {
    cancelled: Option<tokio::sync::watch::Receiver<bool>>,
    allowed: Vec<String>,
    /// None when the plugin lists no addresses: its module cannot even import fetch.
    client: Option<reqwest::Client>,
    /// When the chat stops waiting for this call. The sandbox thread can outlive
    /// that wait, so requests after it are refused rather than sent.
    deadline: Instant,
    handle: tokio::runtime::Handle,
    mining: Arc<Mutex<sovra_core::mining::MiningLog>>,
    plugin_id: String,
}

impl CodeHost for Gate {
    fn fetch(&self, request: CodeFetch) -> Result<CodeFetchReply, String> {
        if self
            .cancelled
            .as_ref()
            .is_some_and(|cancelled| *cancelled.borrow())
        {
            return Err("This workspace is closed.".into());
        }
        let url = check_fetch(&request, &self.allowed)?;
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| "This plugin may not use the internet.".to_owned())?;
        let left = self
            .deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| "The plugin ran out of time for internet requests.".to_owned())?;
        // Called on a blocking thread, so waiting here never stalls the runtime.
        self.handle.block_on(async {
            tokio::select! {
                biased;
                () = cancelled(self.cancelled.clone()) => Err("This workspace is closed.".into()),
                result = send(client, url, request, left.min(FETCH_TIMEOUT)) => result,
            }
        })
    }

    fn mining(
        &self,
        query: &sovra_core::mining::HostQuery,
    ) -> Result<sovra_core::mining::HostAnswer, String> {
        let mut log = lock_mining(&self.mining);
        log.answer(&self.plugin_id, query, now_ms())
            .map_err(|error| error.to_string())
    }
}

fn lock_mining(
    mining: &Mutex<sovra_core::mining::MiningLog>,
) -> std::sync::MutexGuard<'_, sovra_core::mining::MiningLog> {
    match mining.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

fn elapsed_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

async fn cancelled(receiver: Option<tokio::sync::watch::Receiver<bool>>) {
    if let Some(mut receiver) = receiver {
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    } else {
        std::future::pending::<()>().await;
    }
}

async fn send(
    client: &reqwest::Client,
    url: url::Url,
    request: CodeFetch,
    timeout: Duration,
) -> Result<CodeFetchReply, String> {
    let method = reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| "The plugin used an unknown request method.".to_owned())?;
    let mut builder = client.request(method, url.as_str()).timeout(timeout);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    if !request.body.is_empty() {
        builder = builder.body(request.body);
    }
    let response = builder.send().await.map_err(|_| {
        format!(
            "{} could not be reached.",
            url.host_str().unwrap_or("The address")
        )
    })?;
    let status = response.status().as_u16();
    let body = super::read_limited(response, MAX_FETCH_REPLY_BYTES)
        .await
        .map_err(|_| "The answer from the internet was too large.".to_owned())?;
    Ok(CodeFetchReply {
        status,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

/// Looks host names up as usual, then drops every address on this computer or the
/// local network, so a listed name cannot be pointed at a router or local program.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| public_address(address.ip()))
                .collect();
            if found.is_empty() {
                return Err("that address is not on the public internet".into());
            }
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::{Value, json};
    use sovra_core::plugins::{
        CODE_MANIFEST_PATH, GitHubRepository, InstalledPlugin, PluginEntry, PluginPackage,
        PluginSkill, RepositorySnapshot,
    };
    use sovra_core::skills::SkillError;

    use super::*;

    /// This repository's own module: real bytes the core checks accept.
    const MODULE: &[u8] = include_bytes!("../../../../plugin.wasm");

    fn code_plugin(repository: &str, network: &[&str]) -> (PluginEntry, Vec<u8>, InstalledPlugin) {
        code_plugin_at(repository, network, "Date tools.")
    }

    fn code_plugin_at(
        repository: &str,
        network: &[&str],
        description: &str,
    ) -> (PluginEntry, Vec<u8>, InstalledPlugin) {
        let manifest = json!({
            "description": description,
            "tools": [{"name": "weekday", "title": "Find the weekday",
                       "description": "Use to find a weekday.",
                       "input_schema": {"type": "object"}}],
            "network": network,
        });
        let snapshot = RepositorySnapshot {
            repository: GitHubRepository::parse(repository).unwrap(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            description: None,
            skills: Vec::new(),
            manifests: vec![(
                CODE_MANIFEST_PATH.into(),
                serde_json::to_vec(&manifest).unwrap(),
            )],
            module: Some(MODULE.to_vec()),
            workspace_assets: BTreeMap::default(),
            left_out: Vec::new(),
        };
        let (entry, bytes, pin) = snapshot.package().unwrap();
        let installed = InstalledPlugin {
            entry: entry.clone(),
            catalog_url: snapshot.repository.web_url(),
            enabled: true,
            github: Some(pin),
        };
        (entry, bytes, installed)
    }

    fn installed_module(
        repository: &str,
        tools: &[&str],
        module: &[u8],
    ) -> (PluginEntry, Vec<u8>, InstalledPlugin) {
        let listed: Vec<Value> = tools
            .iter()
            .map(|name| {
                json!({
                    "name": name,
                    "title": format!("Do {name}"),
                    "description": format!("Use to {name}."),
                    "input_schema": {"type": "object"},
                })
            })
            .collect();
        let manifest = json!({
            "description": "Pattern fixture.",
            "tools": listed,
            "network": [],
        });
        let snapshot = RepositorySnapshot {
            repository: GitHubRepository::parse(repository).unwrap(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            description: None,
            skills: Vec::new(),
            manifests: vec![(
                CODE_MANIFEST_PATH.into(),
                serde_json::to_vec(&manifest).unwrap(),
            )],
            module: Some(module.to_vec()),
            workspace_assets: BTreeMap::default(),
            left_out: Vec::new(),
        };
        let (entry, bytes, pin) = snapshot.package().unwrap();
        let installed = InstalledPlugin {
            entry: entry.clone(),
            catalog_url: snapshot.repository.web_url(),
            enabled: true,
            github: Some(pin),
        };
        (entry, bytes, installed)
    }

    /// WebAssembly the real engine runs. It does not compute measures: a pattern
    /// question is forwarded to `sovra.mining`, and other tools only succeed or fail.
    fn pattern_module() -> Vec<u8> {
        wat::parse_str(
            r#"
            (module
              (import "sovra" "mining" (func $mining (param i32 i32) (result i32)))
              (import "sovra" "take_reply" (func $take (param i32)))
              (memory (export "memory") 1)
              (global $next (mut i32) (i32.const 4096))
              (func $sovra_alloc (export "sovra_alloc") (param $len i32) (result i32)
                (local $at i32)
                (local.set $at (global.get $next))
                (global.set $next (i32.add (global.get $next) (local.get $len)))
                (local.get $at))
              (func $pack (param $ptr i32) (param $len i32) (result i64)
                (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
                        (i64.extend_i32_u (local.get $len))))
              (data (i32.const 64) "pattern_query")
              (data (i32.const 96) "{\"error\":\"The tool failed.\"}")
              (data (i32.const 160) "{\"text\":\"ok\"}")
              (data (i32.const 192) "fail\":true")
              (func $eq (param $a i32) (param $b i32) (param $n i32) (result i32)
                (local $i i32)
                (loop $next
                  (if (i32.eq (local.get $i) (local.get $n))
                    (then (return (i32.const 1))))
                  (if (i32.ne
                        (i32.load8_u (i32.add (local.get $a) (local.get $i)))
                        (i32.load8_u (i32.add (local.get $b) (local.get $i))))
                    (then (return (i32.const 0))))
                  (local.set $i (i32.add (local.get $i) (i32.const 1)))
                  (br $next))
                (i32.const 0))
              (func $contains (param $hay i32) (param $hlen i32) (param $needle i32) (param $nlen i32) (result i32)
                (local $i i32)
                (local $last i32)
                (if (i32.or (i32.eqz (local.get $nlen)) (i32.lt_u (local.get $hlen) (local.get $nlen)))
                  (then (return (i32.const 0))))
                (local.set $last (i32.sub (local.get $hlen) (local.get $nlen)))
                (loop $scan
                  (if (call $eq (i32.add (local.get $hay) (local.get $i)) (local.get $needle) (local.get $nlen))
                    (then (return (i32.const 1))))
                  (if (i32.eq (local.get $i) (local.get $last))
                    (then (return (i32.const 0))))
                  (local.set $i (i32.add (local.get $i) (i32.const 1)))
                  (br $scan))
                (i32.const 0))
              (func (export "sovra_call") (param $name i32) (param $nlen i32) (param $args i32) (param $alen i32) (result i64)
                (local $len i32)
                (local $at i32)
                (if (call $contains (local.get $args) (local.get $alen) (i32.const 192) (i32.const 10))
                  (then (return (call $pack (i32.const 96) (i32.const 28)))))
                (if (i32.and
                      (i32.eq (local.get $nlen) (i32.const 13))
                      (call $eq (local.get $name) (i32.const 64) (i32.const 13)))
                  (then
                    (local.set $len (call $mining (local.get $args) (local.get $alen)))
                    (local.set $at (call $sovra_alloc (local.get $len)))
                    (call $take (local.get $at))
                    (return (call $pack (local.get $at) (local.get $len)))))
                (call $pack (i32.const 160) (i32.const 13))))
            "#,
        )
        .expect("pattern fixture module")
    }

    #[derive(Debug, Default)]
    struct Store {
        packages: Vec<(PluginEntry, Vec<u8>)>,
        reads: AtomicUsize,
    }

    impl PluginStore for Store {
        fn workspace_data(
            &self,
            _: &str,
            _: u32,
        ) -> Result<sovra_core::plugins::WorkspaceData, SkillError> {
            Err(SkillError("This fixture has no workspace data.".into()))
        }
        fn save_workspace_data(
            &self,
            _: &str,
            _: u32,
            _: u64,
            _: Value,
        ) -> Result<sovra_core::plugins::WorkspaceData, SkillError> {
            Err(SkillError("This fixture has no workspace data.".into()))
        }

        fn load(&self) -> Result<PluginLibrary, SkillError> {
            unreachable!("refresh is handed the library")
        }
        fn save(&self, _: &PluginLibrary) -> Result<(), SkillError> {
            Ok(())
        }
        fn package(&self, entry: &PluginEntry) -> Result<PluginPackage, SkillError> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            let (_, bytes) = self
                .packages
                .iter()
                .find(|(known, _)| known.sha256 == entry.sha256)
                .ok_or_else(|| SkillError("missing".into()))?;
            entry.verify_package(bytes)
        }
        fn cache(&self, _: &PluginEntry, _: &[u8]) -> Result<(), SkillError> {
            Ok(())
        }
        fn remove_unused(&self, _: &PluginLibrary) -> Result<usize, SkillError> {
            Ok(0)
        }
        fn read_skill_file(&self, _: Option<&str>, _: &str) -> Result<PluginSkill, SkillError> {
            Err(SkillError("unused".into()))
        }
    }

    /// Answers every tool with its name and arguments; counts how often it compiles.
    #[derive(Debug, Default)]
    struct Engine {
        loads: AtomicUsize,
        refuse_network: bool,
    }

    #[derive(Debug)]
    struct Echo;

    impl LoadedCode for Echo {
        fn call(
            &self,
            tool: &str,
            arguments: &Value,
            _: Arc<dyn CodeHost>,
        ) -> Result<String, String> {
            Ok(format!("{tool} {arguments}"))
        }
    }

    impl PluginCodeEngine for Engine {
        fn load(&self, _: &[u8], network: bool) -> Result<Arc<dyn LoadedCode>, SkillError> {
            self.loads.fetch_add(1, Ordering::Relaxed);
            if network && self.refuse_network {
                return Err(SkillError(
                    "The plugin's code cannot run: test refusal.".into(),
                ));
            }
            Ok(Arc::new(Echo))
        }
    }

    #[derive(Debug, Default)]
    struct Services {
        calls: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl RemoteToolCaller for Services {
        async fn call(&self, request: RemoteCall) -> Result<RemoteOutput, String> {
            self.calls.lock().unwrap().push(request.service_id);
            Ok(RemoteOutput {
                service_name: "Service".into(),
                text: "from a service".into(),
                widget: None,
            })
        }
    }

    fn call(service_id: &str, tool: &str) -> RemoteCall {
        RemoteCall {
            service_id: service_id.into(),
            tool: tool.into(),
            arguments: json!({"date": "2026-12-25"}),
            session_id: "chat".into(),
        }
    }

    #[test]
    fn only_switched_on_code_plugins_load_and_compiled_modules_are_reused() {
        let (on_entry, on_bytes, on) = code_plugin("owner/dates", &[]);
        let (off_entry, off_bytes, mut off) = code_plugin("owner/other", &[]);
        off.enabled = false;
        let store = Store {
            packages: vec![(on_entry, on_bytes), (off_entry, off_bytes)],
            ..Store::default()
        };
        let library = PluginLibrary {
            catalog_url: None,
            installed: vec![on, off],
        };
        let engine = Engine::default();
        let tools = CodeTools::default();
        assert_eq!(
            tools.refresh(&library, &store, Some(&engine)),
            [] as [String; 0]
        );
        let offers = tools.offers();
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].service_id, "plugin:io.github.owner.dates");
        assert_eq!(offers[0].tool.name, "weekday");

        tools.refresh(&library, &store, Some(&engine));
        assert_eq!(
            engine.loads.load(Ordering::Relaxed),
            1,
            "the module compiled once"
        );
        assert_eq!(
            store.reads.load(Ordering::Relaxed),
            1,
            "an unchanged package is not read from disk again"
        );
        assert_eq!(tools.offers(), offers);

        // An update with a new package but the same module rereads the package
        // and still does not compile again.
        let (updated_entry, updated_bytes, updated) =
            code_plugin_at("owner/dates", &[], "Date tools, now with better wording.");
        let store = Store {
            packages: vec![(updated_entry, updated_bytes)],
            ..Store::default()
        };
        let mut updated_library = library.clone();
        updated_library.installed[0] = updated;
        let _ = tools.refresh(&updated_library, &store, Some(&engine));
        assert_eq!(store.reads.load(Ordering::Relaxed), 1);
        assert_eq!(engine.loads.load(Ordering::Relaxed), 1);

        let mut all_off = library;
        all_off.installed[0].enabled = false;
        tools.refresh(&all_off, &store, Some(&engine));
        assert_eq!(tools.offers(), [] as [ToolOffer; 0]);
    }

    #[test]
    fn code_that_cannot_load_is_reported_and_left_out() {
        let (entry, bytes, plugin) = code_plugin("owner/weather", &["api.example.com"]);
        let store = Store {
            packages: vec![(entry, bytes)],
            ..Store::default()
        };
        let library = PluginLibrary {
            catalog_url: None,
            installed: vec![plugin],
        };
        let engine = Engine {
            refuse_network: true,
            ..Engine::default()
        };
        let tools = CodeTools::default();
        let issues = tools.refresh(&library, &store, Some(&engine));
        assert_eq!(issues.len(), 1);
        assert!(
            issues[0].starts_with("owner/weather: The plugin's code cannot run"),
            "{issues:?}"
        );
        assert_eq!(tools.offers(), [] as [ToolOffer; 0]);
        let issues = tools.refresh(&library, &store, None);
        assert!(issues[0].contains("cannot run plugin code"), "{issues:?}");
    }

    #[tokio::test]
    async fn calls_go_to_the_plugins_box_or_to_the_connected_service() {
        let (entry, bytes, plugin) = code_plugin("owner/dates", &[]);
        let store = Store {
            packages: vec![(entry, bytes)],
            ..Store::default()
        };
        let mut library = PluginLibrary {
            catalog_url: None,
            installed: vec![plugin],
        };
        let tools = Arc::new(CodeTools::default());
        tools.refresh(&library, &store, Some(&Engine::default()));
        let services = Arc::new(Services::default());
        let router = ToolRouter {
            tried: None,
            services: services.clone(),
            code: Arc::clone(&tools),
            handle: tokio::runtime::Handle::current(),
        };
        let answer = router
            .call(call("plugin:io.github.owner.dates", "weekday"))
            .await
            .unwrap();
        assert_eq!(answer.service_name, "owner/dates");
        assert_eq!(answer.text, r#"weekday {"date":"2026-12-25"}"#);
        let answer = router.call(call("svc-1", "search")).await.unwrap();
        assert_eq!(answer.text, "from a service");
        assert_eq!(*services.calls.lock().unwrap(), ["svc-1"]);

        // Switched off between a chat taking its tools and calling one.
        library.installed[0].enabled = false;
        tools.refresh(&library, &store, Some(&Engine::default()));
        let error = router
            .call(call("plugin:io.github.owner.dates", "weekday"))
            .await
            .unwrap_err();
        assert!(error.contains("switched off"), "{error}");
    }

    #[tokio::test]
    async fn workspace_revocation_stops_an_in_flight_network_request() {
        struct WaitingDns(Arc<tokio::sync::Notify>);
        impl reqwest::dns::Resolve for WaitingDns {
            fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
                let started = self.0.clone();
                Box::pin(async move {
                    started.notify_one();
                    std::future::pending().await
                })
            }
        }
        let started = Arc::new(tokio::sync::Notify::new());
        let client = reqwest::Client::builder()
            .no_proxy()
            .dns_resolver(Arc::new(WaitingDns(started.clone())))
            .build()
            .unwrap();
        let (revoke, revoked) = tokio::sync::watch::channel(false);
        let handle = tokio::runtime::Handle::current();
        let request = tokio::task::spawn_blocking(move || {
            Gate {
                cancelled: Some(revoked),
                allowed: vec!["api.example.com".into()],
                client: Some(client),
                deadline: Instant::now() + CALL_TIMEOUT,
                handle,
                mining: Arc::new(Mutex::new(sovra_core::mining::MiningLog::default())),
                plugin_id: "io.example.fixture".into(),
            }
            .fetch(CodeFetch {
                url: "https://api.example.com/".into(),
                method: "POST".into(),
                headers: BTreeMap::new(),
                body: "test data".into(),
            })
        });
        tokio::time::timeout(Duration::from_secs(2), started.notified())
            .await
            .unwrap();
        revoke.send_replace(true);
        let result = tokio::time::timeout(Duration::from_secs(2), request)
            .await
            .unwrap()
            .unwrap();
        assert!(result.unwrap_err().contains("workspace is closed"));
    }

    #[tokio::test]
    async fn the_gate_refuses_unlisted_hosts_and_local_addresses() {
        let handle = tokio::runtime::Handle::current();
        let refused = tokio::task::spawn_blocking(move || {
            let gate = Gate {
                cancelled: None,
                allowed: vec!["api.example.com".into()],
                client: Some(CodeTools::default().http().unwrap()),
                deadline: Instant::now() + CALL_TIMEOUT,
                handle,
                mining: Arc::new(Mutex::new(sovra_core::mining::MiningLog::default())),
                plugin_id: "io.example.fixture".into(),
            };
            gate.fetch(CodeFetch {
                url: "https://evil.example.net/".into(),
                method: "GET".into(),
                headers: BTreeMap::new(),
                body: String::new(),
            })
        })
        .await
        .unwrap();
        assert!(
            refused
                .unwrap_err()
                .contains("only contact api.example.com")
        );

        // A sandbox thread still running after the chat stopped waiting sends nothing.
        let handle = tokio::runtime::Handle::current();
        let late = tokio::task::spawn_blocking(move || {
            Gate {
                cancelled: None,
                allowed: vec!["api.example.com".into()],
                client: Some(CodeTools::default().http().unwrap()),
                deadline: Instant::now(),
                handle,
                mining: Arc::new(Mutex::new(sovra_core::mining::MiningLog::default())),
                plugin_id: "io.example.fixture".into(),
            }
            .fetch(CodeFetch {
                url: "https://api.example.com/".into(),
                method: "GET".into(),
                headers: BTreeMap::new(),
                body: String::new(),
            })
        })
        .await
        .unwrap();
        assert!(late.unwrap_err().contains("ran out of time"));

        let local = reqwest::dns::Resolve::resolve(&PublicOnly, "localhost".parse().unwrap()).await;
        assert!(
            local.is_err(),
            "localhost is never reachable from plugin code"
        );
    }

    #[tokio::test]
    async fn plugin_deadline_join_timeout_is_not_a_late_success() {
        let (release, waiting) = std::sync::mpsc::channel();
        let task = tokio::task::spawn_blocking(move || {
            let _ = waiting.recv();
            Ok("late success".to_owned())
        });
        let outcome = tokio::time::timeout(
            Duration::from_secs(2),
            finish_blocking_call(
                task,
                Duration::from_millis(40),
                "The plugin took too long to answer.",
            ),
        )
        .await;
        let _ = release.send(());
        let error = outcome
            .expect("the deadline must not wait for the plugin to finish")
            .expect_err("a timed-out call is not a success");
        assert!(error.contains("too long"), "{error}");
        assert!(!error.contains("late success"));
    }

    #[derive(Debug)]
    struct LibraryStore {
        library: PluginLibrary,
    }

    impl PluginStore for LibraryStore {
        fn load(&self) -> Result<PluginLibrary, SkillError> {
            Ok(self.library.clone())
        }
        fn save(&self, _: &PluginLibrary) -> Result<(), SkillError> {
            Ok(())
        }
        fn package(&self, _: &PluginEntry) -> Result<PluginPackage, SkillError> {
            Err(SkillError("This fixture has no package body.".into()))
        }
        fn cache(&self, _: &PluginEntry, _: &[u8]) -> Result<(), SkillError> {
            Ok(())
        }
        fn workspace_data(
            &self,
            _: &str,
            _: u32,
        ) -> Result<sovra_core::plugins::WorkspaceData, SkillError> {
            Err(SkillError("This fixture has no workspace data.".into()))
        }
        fn save_workspace_data(
            &self,
            _: &str,
            _: u32,
            _: u64,
            _: Value,
        ) -> Result<sovra_core::plugins::WorkspaceData, SkillError> {
            Err(SkillError("This fixture has no workspace data.".into()))
        }
        fn remove_unused(&self, _: &PluginLibrary) -> Result<usize, SkillError> {
            Ok(0)
        }
        fn read_skill_file(&self, _: Option<&str>, _: &str) -> Result<PluginSkill, SkillError> {
            Err(SkillError("unused".into()))
        }
    }

    fn plugin_call(service_id: &str, tool: &str, session: &str, arguments: Value) -> RemoteCall {
        RemoteCall {
            service_id: service_id.into(),
            tool: tool.into(),
            arguments,
            session_id: session.into(),
        }
    }

    #[tokio::test]
    async fn a_plugin_action_is_observed_and_a_query_returns_only_its_measures() {
        let (entry, bytes, plugin) = installed_module(
            "owner/dates",
            &["research", "report", "pattern_query"],
            &pattern_module(),
        );
        let plugin_id = plugin.entry.id.clone();
        let store = Store {
            packages: vec![(entry, bytes)],
            ..Store::default()
        };
        let library = PluginLibrary {
            catalog_url: None,
            installed: vec![plugin.clone()],
        };
        let tools = Arc::new(CodeTools::default());
        let engine = sovra_wasm::WasmCodeEngine::default();
        let issues = tools.refresh(&library, &store, Some(&engine));
        assert!(issues.is_empty(), "{issues:?}");
        let service = format!("plugin:{plugin_id}");
        let router = ToolRouter {
            tried: None,
            services: Arc::new(Services::default()),
            code: Arc::clone(&tools),
            handle: tokio::runtime::Handle::current(),
        };
        let research = router
            .call(plugin_call(
                &service,
                "research",
                "run-a",
                json!({"fail": false}),
            ))
            .await
            .expect("research");
        assert_eq!(research.text, "ok");
        router
            .call(plugin_call(&service, "report", "run-a", json!({})))
            .await
            .expect("report");
        let failed = router
            .call(plugin_call(
                &service,
                "research",
                "run-b",
                json!({"fail": true}),
            ))
            .await
            .expect_err("failed research");
        assert!(failed.contains("The tool failed."), "{failed}");
        router
            .call(plugin_call(&service, "report", "run-b", json!({})))
            .await
            .expect("second report");

        tools.record_happened(sovra_core::mining::ObservationDraft {
            id: String::new(),
            run_id: "other".into(),
            at_ms: 0,
            activity: "secret".into(),
            actor: sovra_core::mining::ActorKind::Plugin(
                sovra_core::mining::PluginKind::Instruction,
            ),
            plugin_id: Some("io.example.other".into()),
            model_id: None,
            tool_id: None,
            duration_ms: None,
            token_usage: None,
            outcome: sovra_core::mining::Outcome::Success,
            consent: sovra_core::mining::ConsentScope::Local,
            source_refs: vec![sovra_core::mining::SourceRef {
                id: "secret-file".into(),
                revision: 1,
            }],
            reasoning: Some("private chain of thought".into()),
        });
        tools.note_agent_turn("run-a");
        tools.note_instruction("run-a", &plugin_id, "weekly-check");

        let mining = tools.mining_log();
        {
            let observed = lock_mining(&mining);
            let code_research = observed
                .observations()
                .iter()
                .find(|row| {
                    row.activity == "research"
                        && row.plugin_id.as_deref() == Some(plugin_id.as_str())
                })
                .expect("code plugin action");
            assert_eq!(
                code_research.actor,
                sovra_core::mining::ActorKind::Plugin(sovra_core::mining::PluginKind::Code)
            );
            assert_eq!(
                code_research.consent,
                sovra_core::mining::ConsentScope::Local
            );
            assert!(code_research.duration_ms.is_some());
            assert!(observed.observations().iter().any(|row| {
                row.activity == "agent-turn" && row.actor == sovra_core::mining::ActorKind::Agent
            }));
            assert!(observed.observations().iter().any(|row| {
                row.actor
                    == sovra_core::mining::ActorKind::Plugin(
                        sovra_core::mining::PluginKind::Instruction,
                    )
                    && row.plugin_id.as_deref() == Some(plugin_id.as_str())
            }));
            let stored = serde_json::to_string(observed.observations()).expect("json");
            assert!(!stored.contains("private chain of thought"));
        }

        let answer = router
            .call(plugin_call(
                &service,
                "pattern_query",
                "run-c",
                json!({"text": "report", "experience": "research"}),
            ))
            .await
            .expect("measures");
        assert!(!answer.text.contains("secret"));
        assert!(!answer.text.contains("secret-file"));
        assert!(!answer.text.contains("private"));
        let parsed: sovra_core::mining::HostAnswer =
            serde_json::from_str(&answer.text).expect("measures json");
        assert_ne!(parsed.patterns.len(), 0);
        for pattern in &parsed.patterns {
            assert_eq!(pattern.status, "candidate");
            assert!(pattern.support.contains('/'));
            assert!(!pattern.description.contains("secret"));
        }
        let experience = parsed.experience.expect("experience");
        assert_eq!(experience.succeeded, 1);
        assert_eq!(experience.failed, 1);

        let widened = router
            .call(plugin_call(
                &service,
                "pattern_query",
                "run-d",
                json!({"text": "report", "include_excluded": true}),
            ))
            .await
            .expect_err("wider consent");
        assert!(widened.contains("cannot widen"), "{widened}");
        let foreign = router
            .call(plugin_call(
                &service,
                "pattern_query",
                "run-e",
                json!({"text": "secret", "other_plugin": "io.example.other"}),
            ))
            .await
            .expect_err("other plugin");
        assert!(foreign.contains("cannot widen"), "{foreign}");

        let mut workspace_plugin = plugin;
        workspace_plugin.entry.api_version = WORKSPACE_API_VERSION;
        let workspace_store = Arc::new(LibraryStore {
            library: PluginLibrary {
                catalog_url: None,
                installed: vec![workspace_plugin.clone()],
            },
        });
        let (commands, _received) = async_channel::bounded(1);
        let (_cancel_tx, cancelled) = tokio::sync::watch::channel(false);
        let grant = sovra_core::plugins::WorkspaceGrant {
            plugin_id: plugin_id.clone(),
            package_sha256: workspace_plugin.entry.sha256,
        };
        let value = super::super::workspace::act(
            Some(workspace_store),
            Arc::clone(&tools),
            grant,
            1,
            cancelled,
            sovra_core::plugins::WorkspaceAction::QueryMining {
                query: sovra_core::mining::HostQuery {
                    text: "report".into(),
                    include_excluded: false,
                    other_plugin: None,
                    experience: Some("research".into()),
                },
            },
            commands,
        )
        .await
        .expect("workspace measures");
        let encoded = value.to_string();
        assert!(!encoded.contains("secret"));
        assert!(encoded.contains("candidate"));
        let mining = tools.mining_log();
        let workspace = lock_mining(&mining);
        assert!(workspace.observations().iter().any(|row| {
            row.activity == "query-mining"
                && row.actor
                    == sovra_core::mining::ActorKind::Plugin(
                        sovra_core::mining::PluginKind::Workspace,
                    )
                && row.plugin_id.as_deref() == Some(plugin_id.as_str())
        }));

        let empty = CodeTools::default();
        let report = empty.discover_for_person("", &[]);
        assert_eq!(report.message, sovra_core::mining::NOTHING_FOUND);
        assert!(!report.starts_training);
        assert!(!report.leaves_computer);
    }

    #[tokio::test]
    async fn a_finished_helper_is_recommended_and_a_bare_turn_is_not() {
        let code = Arc::new(CodeTools::default());
        code.note_agent_turn("chat");
        let helpers = vec!["write-letter".to_owned(), "spreadsheet".to_owned()];
        let before = code.recommend_for_person(&helpers);
        assert_eq!(before.message, sovra_core::mining::NOTHING_FOUND);

        finish_helper(&code, "letter-1", "write-letter", true).await;
        finish_helper(&code, "letter-2", "write-letter", true).await;
        finish_helper(&code, "sheet-1", "spreadsheet", false).await;

        let report = code.recommend_for_person(&helpers);
        assert!(
            report.message.contains("Try write-letter first"),
            "{}",
            report.message
        );
        assert!(report.message.contains("succeeded 2"));
        assert!(report.message.contains("never failed"));
        assert!(!report.message.contains("Try spreadsheet"));
        assert!(!report.starts_training && !report.leaves_computer);

        let looked = code.discover_for_person("", &helpers);
        assert!(
            looked.message.contains("Try write-letter first"),
            "{}",
            looked.message
        );
        assert!(!looked.starts_training && !looked.leaves_computer);
    }

    async fn finish_helper(code: &Arc<CodeTools>, session: &str, helper: &str, succeeded: bool) {
        let (outgoing, incoming_events) = async_channel::unbounded();
        let (sender, task) = CodeTools::watch_helper_turn(
            &tokio::runtime::Handle::current(),
            outgoing,
            Arc::clone(code),
            session.to_owned(),
            Some(helper.to_owned()),
        );
        let event = if succeeded {
            sovra_core::Event::AgentCompleted {
                session_id: session.to_owned(),
            }
        } else {
            sovra_core::Event::AgentError {
                session_id: session.to_owned(),
                message: "The helper stopped.".into(),
            }
        };
        sender.send(event).await.expect("turn event");
        drop(sender);
        let forwarded = incoming_events.recv().await.expect("forwarded");
        assert!(matches!(
            forwarded,
            sovra_core::Event::AgentCompleted { .. } | sovra_core::Event::AgentError { .. }
        ));
        task.expect("helper watch").await.expect("watch finished");
    }

    #[tokio::test]
    async fn saved_material_is_labelled_ready_or_weak() {
        let tools = Arc::new(CodeTools::default());
        let (events, _ignored) = async_channel::unbounded();
        let runtime = crate::artifacts::ArtifactRuntime::new(
            None,
            events,
            std::env::temp_dir().join("sovra-saved-material-test"),
            None,
        );
        runtime.attach_mining(Arc::clone(&tools));
        let recipes = sovra_core::artifacts::ArtifactDraft {
            title: "recipes".into(),
            kind: sovra_core::artifacts::ArtifactKind::Document,
            language: String::new(),
            content: "apple pie".into(),
            source: sovra_core::artifacts::ArtifactSource {
                session_id: "chat".into(),
                ..Default::default()
            },
        };
        let first = runtime.save(recipes.clone()).await.expect("recipes");
        assert_eq!(first.title, "recipes");
        runtime
            .save(sovra_core::artifacts::ArtifactDraft {
                content: "second pie".into(),
                ..recipes
            })
            .await
            .expect("recipes again");
        let broken = sovra_core::artifacts::ArtifactDraft {
            title: "draft".into(),
            kind: sovra_core::artifacts::ArtifactKind::Project,
            language: "website-project".into(),
            content: "not a project".into(),
            source: sovra_core::artifacts::ArtifactSource {
                session_id: "chat".into(),
                ..Default::default()
            },
        };
        assert!(runtime.save(broken.clone()).await.is_err());
        assert!(runtime.save(broken).await.is_err());

        let report = tools.teaching_for_person();
        assert!(
            report.message.contains("recipes is ready to teach"),
            "{}",
            report.message
        );
        assert!(
            report.message.contains("draft needs more care"),
            "{}",
            report.message
        );
        assert!(!report.starts_training && !report.leaves_computer);
        let mining = tools.mining_log();
        let log = lock_mining(&mining);
        assert!(
            log.observations()
                .iter()
                .any(|row| { row.source_refs.iter().any(|source| source.id == "recipes") })
        );
        assert_eq!(log.facts_written(), 0);
    }
}
