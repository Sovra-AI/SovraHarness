//! A paired phone owns one sandbox lease. Disconnecting, revoking phone access,
//! or changing the plugin cancels it through the same lease as a desktop view.

use super::{Changes, Leases, MAX_SESSIONS, act, next_id, open};
use serde_json::{Value, json};
use sovra_core::{
    plugins::{PluginStore, WorkspaceGrant, WorkspaceOutcome, WorkspaceReply, WorkspaceRequest},
    remote_control::{ErrorCode, WorkspaceOperation},
};
use std::sync::{Arc, Mutex, atomic::AtomicU64};
use tokio::sync::watch;

type Result<T> = std::result::Result<T, (ErrorCode, String)>;

#[derive(Clone)]
pub(crate) struct WorkspaceHost {
    host_commands: async_channel::Sender<sovra_core::Command>,
    store: Option<Arc<dyn PluginStore>>,
    code: Arc<super::super::code::CodeTools>,
    leases: Leases,
    changes: Changes,
    next: Arc<AtomicU64>,
}

impl WorkspaceHost {
    pub(super) fn new(
        store: Option<Arc<dyn PluginStore>>,
        code: Arc<super::super::code::CodeTools>,
        leases: Leases,
        changes: Changes,
        next: Arc<AtomicU64>,
        host_commands: async_channel::Sender<sovra_core::Command>,
    ) -> Self {
        Self {
            host_commands,
            store,
            code,
            leases,
            changes,
            next,
        }
    }

    pub(crate) fn phone(&self) -> PhoneWorkspace {
        let (closed, _) = watch::channel(false);
        PhoneWorkspace {
            host: self.clone(),
            session: Arc::new(tokio::sync::Mutex::new(None)),
            active: Arc::new(Mutex::new(None)),
            closed,
        }
    }
}

struct Lease {
    id: u64,
    leases: Leases,
    cancelled: watch::Receiver<bool>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some((_, cancel)) = self
            .leases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id)
        {
            cancel.send_replace(true);
        }
    }
}

struct Session {
    lease: Lease,
    grant: WorkspaceGrant,
    state_version: u32,
    last_request: u32,
    observation: u64,
    revision: Option<String>,
}

#[derive(Clone)]
pub(crate) struct PhoneWorkspace {
    host: WorkspaceHost,
    session: Arc<tokio::sync::Mutex<Option<Session>>>,
    active: Arc<Mutex<Option<u64>>>,
    closed: watch::Sender<bool>,
}

fn failure(message: &str) -> (ErrorCode, String) {
    (ErrorCode::InvalidRequest, message.into())
}

impl PhoneWorkspace {
    /// Revocation cannot wait behind IO or a tool. A running action sees its
    /// cancellation flag even if its request future has already been dropped.
    pub(crate) fn close(&self) {
        self.closed.send_replace(true);
        if let Some(id) = *self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            && let Some((_, cancel)) = self
                .host
                .leases
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&id)
        {
            cancel.send_replace(true);
        }
    }

    pub(crate) async fn call(&self, request: WorkspaceOperation) -> Result<Value> {
        request
            .validate()
            .map_err(|_| failure("This workspace request is invalid."))?;
        let mut closed = self.closed.subscribe();
        if *closed.borrow() {
            return Err((
                ErrorCode::StaleSession,
                "Reconnect before opening a workspace.".into(),
            ));
        }
        tokio::select! {
            biased;
            _ = closed.changed() => Err((ErrorCode::StaleSession, "The phone connection closed. Saved workspace data is kept.".into())),
            result = self.perform(request) => result,
        }
    }

    async fn perform(&self, request: WorkspaceOperation) -> Result<Value> {
        let mut current = self.session.lock().await;
        if let WorkspaceOperation::Open { plugin_id } = request {
            // Native phone UI confirms before replacing a live view, preserving
            // its unsaved form until the person chooses to leave it.
            current.take();
            let (cancel, cancelled) = watch::channel(false);
            let id = next_id(&self.host.next)
                .ok_or_else(|| failure("Restart Sovra to open another workspace."))?;
            {
                let changes = self
                    .host
                    .changes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut leases = self
                    .host
                    .leases
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if changes.contains_key(&plugin_id) || leases.len() >= MAX_SESSIONS {
                    return Err((ErrorCode::Busy, "A plugin is changing or four workspaces are open. Try again after closing one.".into()));
                }
                leases.insert(id, (plugin_id.clone(), cancel));
            }
            let lease = Lease {
                id,
                leases: Arc::clone(&self.host.leases),
                cancelled,
            };
            *self
                .active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(id);
            let (grant, workspace) = open(self.host.store.clone(), &plugin_id, 0)
                .await
                .map_err(|message| (ErrorCode::InvalidRequest, message))?;
            if *lease.cancelled.borrow() || *self.closed.borrow() {
                return Err(failure(
                    "This workspace changed while opening. Open it again after reviewing the plugin.",
                ));
            }
            let value = json!({"workspace": id, "plugin_id": plugin_id, "package_sha256": grant.package_sha256, "package": workspace, "bridge": sovra_core::plugins::WORKSPACE_BRIDGE});
            if serde_json::to_vec(&value).map_or(true, |bytes| {
                bytes.len() + 64 > sovra_core::remote_control::MAX_RESPONSE_BYTES
            }) {
                return Err(failure(
                    "This workspace is too large to send to a phone. Its installed copy and saved data are kept.",
                ));
            }
            *current = Some(Session {
                lease,
                grant,
                state_version: workspace.manifest.state_version,
                last_request: 0,
                observation: 0,
                revision: None,
            });
            return Ok(value);
        }
        let id = match &request {
            WorkspaceOperation::Open { .. } => unreachable!("opening returned above"),
            WorkspaceOperation::Inspect { workspace }
            | WorkspaceOperation::Message { workspace, .. }
            | WorkspaceOperation::Close { workspace } => *workspace,
        };
        let session = current
            .as_mut()
            .filter(|session| session.lease.id == id && !*session.lease.cancelled.borrow())
            .ok_or_else(|| {
                failure(
                    "This workspace is closed or its plugin changed. Open it again from Skills.",
                )
            })?;
        match request {
            WorkspaceOperation::Open { .. } => unreachable!("opening returned above"),
            WorkspaceOperation::Close { .. } => {
                current.take();
                *self
                    .active
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                Ok(json!({"closed": true}))
            }
            WorkspaceOperation::Inspect { .. } => {
                session.observation = session
                    .observation
                    .checked_add(1)
                    .ok_or_else(|| failure("Reopen this workspace to continue."))?;
                let revision = format!("{:x}-{:x}", id, session.observation);
                session.revision = Some(revision.clone());
                Ok(
                    json!({"workspace": id, "revision": revision, "package_sha256": session.grant.package_sha256}),
                )
            }
            WorkspaceOperation::Message {
                revision, message, ..
            } => {
                if session.revision.take().as_deref() != Some(&revision) {
                    return Err((
                        ErrorCode::StaleObservation,
                        "Inspect this workspace before sending another action.".into(),
                    ));
                }
                let request = WorkspaceRequest::parse(message.as_bytes())
                    .map_err(|error| failure(&error.to_string()))?;
                if request.request_id <= session.last_request {
                    return Err(failure(
                        "This workspace action was already sent. Reopen if its result is unknown.",
                    ));
                }
                session.last_request = request.request_id;
                let outcome = match act(
                    self.host.store.clone(),
                    Arc::clone(&self.host.code),
                    session.grant.clone(),
                    session.state_version,
                    session.lease.cancelled.clone(),
                    request.action,
                    self.host.host_commands.clone(),
                )
                .await
                {
                    Ok(value) => WorkspaceOutcome::Ok { value },
                    Err(message) => WorkspaceOutcome::Error { message },
                };
                serde_json::to_value(WorkspaceReply {
                    version: 1,
                    request_id: request.request_id,
                    outcome,
                })
                .map_err(|_| failure("The workspace reply could not be read."))
            }
        }
    }
}
