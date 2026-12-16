//! Owned plugin workspace sessions. Browser messages carry no authority: the
//! runtime binds every operation to an opened package and checks it again at IO.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_channel::Sender;
use serde_json::Value;
use sovra_core::{
    Event,
    plugins::{
        MAX_WORKSPACE_MESSAGE_BYTES, PluginCommand, PluginEvent, PluginStore, WorkspaceAction,
        WorkspaceCommand, WorkspaceEvent, WorkspaceGrant, WorkspaceOutcome, WorkspaceReply,
        WorkspaceRequest,
    },
};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::watch;

mod phone;
pub(crate) use phone::{PhoneWorkspace, WorkspaceHost};

const MAX_SESSIONS: usize = 4;

type Leases = Arc<Mutex<BTreeMap<u64, (String, watch::Sender<bool>)>>>;
type Changes = Arc<Mutex<BTreeMap<String, usize>>>;

pub(crate) struct ChangeGuard {
    id: String,
    changes: Changes,
}

impl Drop for ChangeGuard {
    fn drop(&mut self) {
        let mut changes = self
            .changes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = changes.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                changes.remove(&self.id);
            }
        }
    }
}

pub(crate) struct Workspaces {
    pub(crate) host: WorkspaceHost,
    commands: Sender<WorkspaceCommand>,
    events: Sender<Event>,
    leases: Leases,
    changes: Changes,
    task: tokio::task::JoinHandle<()>,
}

struct Session {
    grant: WorkspaceGrant,
    state_version: u32,
    cancelled: watch::Receiver<bool>,
    last_request: u32,
    busy: bool,
}

fn event(event: WorkspaceEvent) -> Event {
    Event::Plugins(PluginEvent::Workspace(event))
}

impl Workspaces {
    pub(crate) fn start(
        store: Option<Arc<dyn PluginStore>>,
        code: Arc<super::code::CodeTools>,
        events: Sender<Event>,
        host_commands: Sender<sovra_core::Command>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (commands, receiver) = async_channel::bounded(32);
        let leases: Leases = Arc::default();
        let task_leases = Arc::clone(&leases);
        let changes: Changes = Arc::default();
        let changing = Arc::clone(&changes);
        let output = events.clone();
        let next_session = Arc::new(AtomicU64::new(0));
        let host = WorkspaceHost::new(
            store.clone(),
            Arc::clone(&code),
            Arc::clone(&leases),
            Arc::clone(&changes),
            Arc::clone(&next_session),
            host_commands.clone(),
        );
        let task = handle.spawn(async move {
            let mut sessions = BTreeMap::<u64, Session>::new();
            let mut jobs = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    completed = jobs.join_next(), if !jobs.is_empty() => {
                        if let Some(Ok((session, request_id, result))) = completed
                            && let Some(current) = sessions.get_mut(&session) {
                                current.busy = false;
                                if !*current.cancelled.borrow() {
                                    let outcome = match result {
                                        Ok(value) => WorkspaceOutcome::Ok { value },
                                        Err(message) => WorkspaceOutcome::Error { message },
                                    };
                                    let _ = output.send(event(WorkspaceEvent::Replied { session, reply: WorkspaceReply { version: 1, request_id, outcome } })).await;
                                }
                        }
                    }
                    command = receiver.recv() => {
                        let Ok(command) = command else { break };
                        sessions.retain(|_, session| !*session.cancelled.borrow());
                        task_leases.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|_, (_, cancel)| !*cancel.borrow());
                        match command {
                            WorkspaceCommand::Open { plugin_id, request_id: opening } => {
                                let Some(id) = next_id(&next_session) else { break };
                                let (cancel, cancelled) = watch::channel(false);
                                let admitted = {
                                    let changes = changing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                                    if changes.contains_key(&plugin_id) || task_leases.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len() >= MAX_SESSIONS { false } else {
                                        task_leases.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id, (plugin_id.clone(), cancel));
                                        true
                                    }
                                };
                                if !admitted {
                                    let _ = output.send(event(WorkspaceEvent::Error { request_id: opening, plugin_id, message: "This plugin is being changed. Wait for that to finish, then reopen its workspace.".into() })).await;
                                    continue;
                                }
                                let opened = open(store.clone(), &plugin_id, sessions.len()).await;
                                if *cancelled.borrow() {
                                    task_leases.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
                                    let _ = output.send(event(WorkspaceEvent::Error { request_id: opening, plugin_id, message: "The plugin changed while its workspace was opening. Reopen it after the change finishes.".into() })).await;
                                    continue;
                                }
                                match opened {
                                    Ok((grant, workspace)) => {
                                        sessions.insert(id, Session { state_version: workspace.manifest.state_version, grant: grant.clone(), cancelled, last_request: 0, busy: false });
                                        let _ = output.send(event(WorkspaceEvent::Opened { request_id: opening, session: id, plugin_id, package_sha256: grant.package_sha256, workspace: Arc::new(workspace) })).await;
                                    }
                                    Err(message) => {
                                        task_leases.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
                                        let _ = output.send(event(WorkspaceEvent::Error { request_id: opening, plugin_id, message })).await;
                                    }
                                }
                            }
                            WorkspaceCommand::Close { session } => { sessions.remove(&session); }
                            WorkspaceCommand::Request { session, message } => {
                                let Some(current) = sessions.get_mut(&session) else { continue };
                                let request = match WorkspaceRequest::parse(message.as_bytes()) {
                                    Ok(request) => request,
                                    Err(error) => {
                                        if let Some((_, cancel)) = task_leases.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&session) { cancel.send_replace(true); }
                                        let _ = output.send(event(WorkspaceEvent::Closed { session, reason: error.to_string() })).await;
                                        continue;
                                    }
                                };
                                let request_id = request.request_id;
                                if current.busy || request_id <= current.last_request {
                                    let _ = output.send(event(WorkspaceEvent::Replied { session, reply: WorkspaceReply { version: 1, request_id, outcome: WorkspaceOutcome::Error { message: "Wait for the current workspace action to finish before trying again.".into() } } })).await;
                                    continue;
                                }
                                current.last_request = request_id;
                                current.busy = true;
                                let store = store.clone();
                                let grant = current.grant.clone();
                                let version = current.state_version;
                                let cancelled = current.cancelled.clone();
                                let code = Arc::clone(&code);
                                let host_commands = host_commands.clone();
                                jobs.spawn(async move {
                                    let result = act(store, code, grant, version, cancelled, request.action, host_commands).await;
                                    (session, request_id, result)
                                });
                            }
                        }
                    }
                }
            }
        });
        Self {
            host,
            commands,
            events,
            leases,
            changes,
            task,
        }
    }

    pub(crate) fn send(&self, command: WorkspaceCommand) {
        if let WorkspaceCommand::Close { session } = &command {
            self.cancel(*session, "Workspace closed. Saved data is kept.");
        }
        if let WorkspaceCommand::Request { session, message } = &command
            && message.len() > MAX_WORKSPACE_MESSAGE_BYTES
        {
            self.cancel(
                *session,
                "The workspace sent too much data. Reopen it to try again.",
            );
            return;
        }
        if let Err(error) = self.commands.try_send(command) {
            match error.into_inner() {
                WorkspaceCommand::Open { plugin_id, request_id: opening } => {
                    let _ = self.events.try_send(event(WorkspaceEvent::Error { request_id: opening, plugin_id, message: "Too many workspace actions are waiting. Try again shortly.".into() }));
                }
                WorkspaceCommand::Request { session, .. } | WorkspaceCommand::Close { session } => self.cancel(session, "Too many workspace actions are waiting. Reopen the workspace to try again."),
            }
        }
    }

    /// Revokes synchronously before a library mutation is queued, so an in-flight
    /// download or busy skills worker cannot delay removal of browser authority.
    pub(crate) fn before_plugin_change(&self, command: &PluginCommand) -> Option<ChangeGuard> {
        let id = match command {
            PluginCommand::SetEnabled { id, enabled: false }
            | PluginCommand::Remove { id }
            | PluginCommand::ApplyUpdate { id } => Some(id),
            PluginCommand::InstallExample(_)
            | PluginCommand::Workspace(_)
            | PluginCommand::Browse { .. }
            | PluginCommand::Install { .. }
            | PluginCommand::NextPage
            | PluginCommand::PreviousPage
            | PluginCommand::Inspect { .. }
            | PluginCommand::SetEnabled { enabled: true, .. }
            | PluginCommand::AllowCode { .. }
            | PluginCommand::AddFromGitHub { .. }
            | PluginCommand::AddFromFolder { .. }
            | PluginCommand::CheckForUpdate { .. }
            | PluginCommand::InstallOfficial { .. } => None,
        };
        if let Some(id) = id {
            *self
                .changes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(id.clone())
                .or_default() += 1;
            let sessions: Vec<_> = self
                .leases
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter(|(_, (plugin, _))| plugin == id)
                .map(|(session, _)| *session)
                .collect();
            for session in sessions {
                self.cancel(
                    session,
                    "This plugin was switched off, removed or updated. Saved data is kept.",
                );
            }
            return Some(ChangeGuard {
                id: id.clone(),
                changes: Arc::clone(&self.changes),
            });
        }
        None
    }

    fn cancel(&self, session: u64, reason: &str) {
        if let Some((_, cancel)) = self
            .leases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&session)
        {
            cancel.send_replace(true);
        }
        let _ = self.events.try_send(event(WorkspaceEvent::Closed {
            session,
            reason: reason.into(),
        }));
    }
}

fn next_id(next: &AtomicU64) -> Option<u64> {
    // JSON numbers must remain exactly representable in the browser bridge.
    next.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| {
        (id < 9_007_199_254_740_990).then_some(id + 1)
    })
    .ok()
    .map(|id| id + 1)
}

impl Drop for Workspaces {
    fn drop(&mut self) {
        for (_, cancel) in self
            .leases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
        {
            cancel.send_replace(true);
        }
        self.task.abort();
    }
}

async fn open(
    store: Option<Arc<dyn PluginStore>>,
    id: &str,
    count: usize,
) -> Result<(WorkspaceGrant, sovra_core::plugins::PluginWorkspace), String> {
    if count >= MAX_SESSIONS {
        return Err("Four workspaces are already open. Close one before opening another.".into());
    }
    let store = store.ok_or("Plugin storage is unavailable in this session.")?;
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || {
        let library = store.load().map_err(|error| error.to_string())?;
        let installed = library
            .installed
            .iter()
            .find(|plugin| plugin.entry.id == id)
            .ok_or("This plugin is no longer installed.")?;
        let grant = WorkspaceGrant {
            plugin_id: id,
            package_sha256: installed.entry.sha256.clone(),
        };
        grant.check(&library).map_err(|error| error.to_string())?;
        super::dependencies::require_enabled(&grant.plugin_id, &library, store.as_ref())
            .map_err(|error| error.to_string())?;
        let package = store
            .package(&installed.entry)
            .map_err(|error| error.to_string())?;
        let workspace = package
            .workspace
            .ok_or("This plugin has no interactive workspace.")?;
        Ok((grant, workspace))
    })
    .await
    .map_err(|_| "The workspace could not be opened. Try again.".to_owned())?
}

pub(crate) async fn act(
    store: Option<Arc<dyn PluginStore>>,
    code: Arc<super::code::CodeTools>,
    grant: WorkspaceGrant,
    version: u32,
    cancelled: watch::Receiver<bool>,
    action: WorkspaceAction,
    host_commands: Sender<sovra_core::Command>,
) -> Result<Value, String> {
    let store = store.ok_or("Plugin storage is unavailable in this session.")?;
    let checked_grant = grant.clone();
    let checked_cancel = cancelled.clone();
    let code_for_action = Arc::clone(&code);
    let tool = tokio::task::spawn_blocking(move || {
        checked_grant
            .check(&store.load().map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        if *checked_cancel.borrow() {
            return Err("This workspace is closed.".to_owned());
        }
        match action {
            WorkspaceAction::PrepareStats { stats } => {
                stats.validate()?;
                let library = store.load().map_err(|error| error.to_string())?;
                let installed = library.installed.iter().find(|plugin| plugin.entry.id == checked_grant.plugin_id)
                    .ok_or("This plugin is no longer installed.")?;
                let package = store.package(&installed.entry).map_err(|error| error.to_string())?;
                let workspace = package.workspace.as_ref().ok_or("This plugin has no workspace.")?;
                host_commands.try_send(sovra_core::Command::Auth(sovra_core::AuthCommand::Server(
                    sovra_core::server::ServerCommand::PrepareStats {
                        address: workspace.manifest.stats_server.clone(),
                        source: package.title.clone(), stats,
                    }
                ))).map_err(|_| "The stats preview could not be opened. Try again.".to_owned())?;
                note_workspace(&code_for_action, &checked_grant.plugin_id, "prepare-stats", sovra_core::mining::Outcome::Success);
                Ok(Ok(serde_json::json!({"queued":true,"message":"Review the stats in Sovra Settings. Nothing has been sent."})))
            }

            WorkspaceAction::ReadState {} => {
                let data = store
                    .workspace_data(&checked_grant.plugin_id, version)
                    .map_err(|error| error.to_string())?;
                note_workspace(&code_for_action, &checked_grant.plugin_id, "read-state", sovra_core::mining::Outcome::Success);
                serde_json::to_value(data)
                    .map(Ok)
                    .map_err(|_| "Workspace data could not be read.".into())
            }
            WorkspaceAction::SaveState {
                expected_revision,
                value,
            } => {
                let data = store
                    .save_workspace_data(
                        &checked_grant.plugin_id,
                        version,
                        expected_revision,
                        value,
                    )
                    .map_err(|error| error.to_string())?;
                note_workspace(&code_for_action, &checked_grant.plugin_id, "save-state", sovra_core::mining::Outcome::Success);
                serde_json::to_value(data)
                    .map(Ok)
                    .map_err(|_| "Workspace data could not be returned.".into())
            }
            WorkspaceAction::CallTool { name, arguments } => {
                let library = store.load().map_err(|error| error.to_string())?;
                super::dependencies::require_enabled(
                    &checked_grant.plugin_id,
                    &library,
                    store.as_ref(),
                )
                .map_err(|error| error.to_string())?;
                let mut target = checked_grant.clone();
                let mut tool = name.clone();
                if let Some((alias, requested)) = name.split_once('.') {
                    let parent = library
                        .installed
                        .iter()
                        .find(|plugin| plugin.entry.id == checked_grant.plugin_id)
                        .ok_or("The workspace is no longer installed.")?;
                    let package = store
                        .package(&parent.entry)
                        .map_err(|error| error.to_string())?;
                    let dependency = package
                        .dependencies
                        .iter()
                        .flat_map(|manifest| &manifest.dependencies)
                        .find(|dependency| {
                            dependency.name == alias
                                && dependency.tools.iter().any(|tool| tool == requested)
                        })
                        .ok_or("This workspace cannot call that dependency tool.")?;
                    let id = dependency.repository.plugin_id();
                    let child = library
                        .installed
                        .iter()
                        .find(|plugin| plugin.enabled && plugin.entry.id == id)
                        .ok_or("The required plugin is not enabled.")?;
                    target = WorkspaceGrant {
                        plugin_id: id,
                        package_sha256: child.entry.sha256.clone(),
                    };
                    tool = requested.into();
                }
                Ok(Err((target, tool, arguments)))
            }
            WorkspaceAction::QueryMining { query } => {
                match code_for_action.answer_plugin(&checked_grant.plugin_id, &query) {
                    Ok(answer) => {
                        note_workspace(
                            &code_for_action,
                            &checked_grant.plugin_id,
                            "query-mining",
                            sovra_core::mining::Outcome::Success,
                        );
                        serde_json::to_value(answer)
                            .map(Ok)
                            .map_err(|_| "The pattern answer could not be prepared.".into())
                    }
                    Err(error) => {
                        note_workspace(
                            &code_for_action,
                            &checked_grant.plugin_id,
                            "query-mining",
                            sovra_core::mining::Outcome::Failure,
                        );
                        Err(error)
                    }
                }
            }
        }
    })
    .await
    .map_err(|_| {
        "The workspace action stopped unexpectedly. Your saved data is kept.".to_owned()
    })??;
    match tool {
        Ok(value) => Ok(value),
        Err((target, name, arguments)) => {
            let started = std::time::Instant::now();
            let result = code
                .call_workspace(&target, name.clone(), arguments, cancelled)
                .await;
            let outcome = if result.is_ok() {
                sovra_core::mining::Outcome::Success
            } else {
                sovra_core::mining::Outcome::Failure
            };
            code.record_happened(sovra_core::mining::ObservationDraft {
                id: String::new(),
                run_id: format!("ws-{}", target.plugin_id),
                at_ms: 0,
                activity: name.clone(),
                actor: sovra_core::mining::ActorKind::Plugin(
                    sovra_core::mining::PluginKind::Workspace,
                ),
                plugin_id: Some(target.plugin_id),
                model_id: None,
                tool_id: Some(name),
                duration_ms: Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
                token_usage: None,
                outcome,
                consent: sovra_core::mining::ConsentScope::Local,
                source_refs: Vec::new(),
                reasoning: None,
            });
            result.map(Value::String)
        }
    }
}

fn note_workspace(
    code: &super::code::CodeTools,
    plugin_id: &str,
    activity: &str,
    outcome: sovra_core::mining::Outcome,
) {
    code.record_happened(sovra_core::mining::ObservationDraft {
        id: String::new(),
        run_id: format!("ws-{plugin_id}"),
        at_ms: 0,
        activity: activity.to_owned(),
        actor: sovra_core::mining::ActorKind::Plugin(sovra_core::mining::PluginKind::Workspace),
        plugin_id: Some(plugin_id.to_owned()),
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
