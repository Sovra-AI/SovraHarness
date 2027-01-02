//! Connections for a paired phone: observed from runtime events so it works
//! even while Sovra's window is closed, and strictly bounded to safe actions.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_channel::Sender;
use serde_json::Value;
use sovra_core::auth::AuthProvider;
use sovra_core::connection_catalogue::{CatalogueKind, CatalogueSources, catalogue_from};
use sovra_core::connections::{
    ChannelKind, ConnectionCommand, ConnectionsState, TelegramSettings, TelegramStatus,
    WhatsAppSettings, WhatsAppStatus,
};
use sovra_core::github::GitHubConnection;
use sovra_core::google::{GoogleCommand, GoogleConnection, GoogleState};
use sovra_core::mcp::{McpCommand, McpPhase, McpState};
use sovra_core::microsoft::{MicrosoftCommand, MicrosoftConnection, MicrosoftState};
use sovra_core::models::{CatalogState, ModelConnection, ModelEvent};
use sovra_core::notebooklm::{NotebookLmCommand, NotebookLmConnection, NotebookLmState};
use sovra_core::remote_control::connections::{
    self as pages, ConnectionDetailSources, PhoneConnectionChange, parse_channel,
    parse_google_service, parse_kind, parse_microsoft_service,
};
use sovra_core::remote_control::{DataQuery, ErrorCode, RemoteResponse};
use sovra_core::storage::{StorageBook, StorageCommand};
use sovra_core::workflow_desk::HelperAnswer;
use sovra_core::workflows::connected_tool;
use sovra_core::{AuthState, Command, Event};

use super::refusal;
use crate::workflow_desk::DeskReader;

/// Said when a change request times out before answering.
pub(super) const CHANGE_UNKNOWN: &str =
    "Sovra could not confirm this change. Refresh Connections before you try again.";

type Answer = Result<Value, Box<RemoteResponse>>;

#[derive(Default)]
struct LiveConnections {
    auth: AuthState,
    model_connections: Vec<ModelConnection>,
    catalogs: BTreeMap<String, CatalogState>,
    channels: ConnectionsState,
    google: GoogleConnection,
    github: GitHubConnection,
    microsoft: MicrosoftConnection,
    notebooklm: NotebookLmConnection,
    storage: StorageBook,
    mcp: McpState,
}

impl LiveConnections {
    fn observe(&mut self, event: &Event) {
        match event {
            Event::Auth(event) => {
                self.auth.apply(event);
                self.google.sign_in_email = self
                    .auth
                    .session()
                    .filter(|session| session.provider == AuthProvider::Google)
                    .map(|session| session.email.clone());
            }
            Event::Models(event) => match event {
                ModelEvent::Loaded { connections, .. } => {
                    self.model_connections.clone_from(connections);
                }
                ModelEvent::CatalogLoading { connection_id } => {
                    let entry = self.catalogs.entry(connection_id.clone()).or_default();
                    entry.loading = true;
                    entry.error = None;
                }
                ModelEvent::CatalogLoaded {
                    connection_id,
                    snapshot,
                    cached,
                } => {
                    self.catalogs.insert(
                        connection_id.clone(),
                        CatalogState {
                            snapshot: snapshot.clone(),
                            loading: false,
                            error: None,
                            cached: *cached,
                        },
                    );
                }
                ModelEvent::CatalogFailed {
                    connection_id,
                    message,
                } => {
                    let entry = self.catalogs.entry(connection_id.clone()).or_default();
                    entry.loading = false;
                    entry.error = Some(message.clone());
                }
                ModelEvent::ConnectionDeleted { id } => {
                    self.model_connections.retain(|item| &item.id != id);
                    self.catalogs.remove(id);
                }
                ModelEvent::ConnectionSaved { .. }
                | ModelEvent::DetailsLoaded { .. }
                | ModelEvent::PreferencesChanged(_)
                | ModelEvent::OperationStarted
                | ModelEvent::Notice(_)
                | ModelEvent::Error(_)
                | ModelEvent::PullProgress(_)
                | ModelEvent::ActiveModelStatus { .. }
                | ModelEvent::LayaStatus(_)
                | ModelEvent::TierTested { .. }
                | ModelEvent::HardwareLoaded(_)
                | ModelEvent::OllamaLibraryLoading
                | ModelEvent::OllamaLibraryLoaded { .. }
                | ModelEvent::OllamaLibraryFailed(_) => {}
            },
            Event::Connections(event) => self.channels.apply(event),
            Event::Google(event) => self.google.apply(event),
            Event::GitHub(event) => self.github.apply(event),
            Event::Microsoft(event) => self.microsoft.apply(event),
            Event::NotebookLm(event) => self.notebooklm.apply(event),
            Event::Storage(event) => self.storage.apply(event),
            Event::Mcp(event) => self.mcp.apply(event),
            _ => {}
        }
    }

    fn catalogue(&self) -> sovra_core::connection_catalogue::ConnectionCatalogue {
        let mut catalogue = catalogue_from(&CatalogueSources {
            connections: &self.model_connections,
            catalogs: &self.catalogs,
            whatsapp: &self.channels.whatsapp,
            telegram: &self.channels.telegram,
            google: &self.google.state,
            github: &self.github.state,
            microsoft: &self.microsoft.state,
            notebooklm: &self.notebooklm.state,
            storage: &self.storage,
            services: &self.mcp.services,
            probed: &self.channels.probed,
        });
        catalogue.apply_google_sign_in(&self.google);
        catalogue
    }

    fn detail(
        &self,
        kind: CatalogueKind,
        active_workflows: &BTreeMap<String, Vec<String>>,
    ) -> Value {
        let catalogue = self.catalogue();
        let sources = ConnectionDetailSources {
            catalogue: &catalogue,
            connections: &self.model_connections,
            catalogs: &self.catalogs,
            whatsapp: &self.channels.whatsapp,
            whatsapp_settings: self.channels.settings,
            telegram: &self.channels.telegram,
            telegram_settings: self.channels.telegram_settings,
            waiting_for_reconnect: &self.channels.waiting_for_reconnect,
            channel_notice: self.channels.notice.as_deref(),
            google: &self.google,
            github: &self.github.state,
            github_notice: self.github.notice.as_deref(),
            microsoft: &self.microsoft.state,
            microsoft_notice: self.microsoft.notice.as_deref(),
            notebooklm: &self.notebooklm,
            storage: &self.storage,
            services: &self.mcp.services,
            services_notice: self.mcp.notice.as_deref(),
            active_workflows,
        };
        pages::connection_detail(kind, &sources)
    }
}

/// Observes live connection state and serves paired-phone Connections requests.
#[derive(Clone)]
pub(crate) struct PhoneConnections {
    state: Arc<Mutex<LiveConnections>>,
    desk: Option<DeskReader>,
    commands: Sender<Command>,
}

impl PhoneConnections {
    pub(crate) fn new(desk: Option<DeskReader>, commands: Sender<Command>) -> Self {
        Self {
            state: Arc::new(Mutex::new(LiveConnections::default())),
            desk,
            commands,
        }
    }

    pub(crate) fn attach_desk(&mut self, desk: DeskReader) {
        self.desk = Some(desk);
    }

    /// Observe outgoing runtime events before they reach the window.
    pub(crate) fn observe_events(
        &self,
        downstream: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Sender<Event> {
        let (tx, rx) = async_channel::bounded::<Event>(256);
        let observer = self.clone();
        handle.spawn(async move {
            while let Ok(event) = rx.recv().await {
                observer.observe_event(&event);
                if downstream.send(event).await.is_err() {
                    break;
                }
            }
        });
        tx
    }

    pub(crate) fn observe_event(&self, event: &Event) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(event);
    }

    pub(super) async fn answer(&self, query: &DataQuery) -> Option<RemoteResponse> {
        let answer = match query {
            DataQuery::Connections {} => {
                let catalogue = self
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .catalogue();
                Ok(pages::connections_home(&catalogue))
            }
            DataQuery::ConnectionsSearch { query } => {
                let catalogue = self
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .catalogue();
                Ok(pages::connections_search(&catalogue, query))
            }
            DataQuery::ConnectionDetail { connection } => {
                let Some(kind) = parse_kind(connection) else {
                    return Some(*refusal(
                        ErrorCode::InvalidRequest,
                        "Unknown connection type.",
                    ));
                };
                let active_workflows = if kind == CatalogueKind::WebAddress {
                    self.active_workflows().await
                } else {
                    BTreeMap::new()
                };
                let value = self
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .detail(kind, &active_workflows);
                Ok(value)
            }
            DataQuery::ConnectionChange { change } => self.change(change).await,
            _ => return None,
        };
        Some(match answer {
            Ok(value) => RemoteResponse::Result { value },
            Err(response) => *response,
        })
    }

    async fn active_workflows(&self) -> BTreeMap<String, Vec<String>> {
        let Some(desk) = &self.desk else {
            return BTreeMap::new();
        };
        let HelperAnswer::Listed { workflows } = desk.list().await else {
            return BTreeMap::new();
        };
        let mut uses: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in workflows.into_iter().filter(|row| row.on).take(40) {
            if let HelperAnswer::Opened { view } = desk.read(&row.id).await {
                let mut seen = std::collections::BTreeSet::new();
                for action in view.definition.actions() {
                    if let Some((service_id, _)) = connected_tool(action)
                        && seen.insert(service_id.to_owned())
                    {
                        uses.entry(service_id.to_owned())
                            .or_default()
                            .push(row.shown_as.clone());
                    }
                }
            }
        }
        uses
    }

    async fn change(&self, change: &PhoneConnectionChange) -> Answer {
        let (command, message) = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            plan_change(&state, change)?
        };
        self.commands.send(command).await.map_err(|_| {
            refusal(
                ErrorCode::StorageUnavailable,
                "Sovra is not ready right now.",
            )
        })?;
        Ok(pages::changed(message))
    }
}

fn plan_change(
    state: &LiveConnections,
    change: &PhoneConnectionChange,
) -> Result<(Command, &'static str), Box<RemoteResponse>> {
    match change {
        PhoneConnectionChange::CheckLinks {} => Ok((
            Command::Connections(ConnectionCommand::Refresh),
            "Checking your links…",
        )),
        PhoneConnectionChange::ReconnectChannel { channel } => {
            let channel = parse_channel(channel)
                .ok_or_else(|| refusal(ErrorCode::InvalidRequest, "Unknown messaging channel."))?;
            let linked = match channel {
                ChannelKind::WhatsApp => {
                    matches!(state.channels.whatsapp, WhatsAppStatus::Connected { .. })
                }
                ChannelKind::Telegram => {
                    matches!(state.channels.telegram, TelegramStatus::Connected { .. })
                }
            };
            if !linked {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Link this account on your computer first.",
                ));
            }
            Ok((
                Command::Connections(ConnectionCommand::Reconnect { channel }),
                "Reconnecting…",
            ))
        }
        PhoneConnectionChange::SetWhatsAppSetting { setting, on } => {
            if !matches!(state.channels.whatsapp, WhatsAppStatus::Connected { .. }) {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Link WhatsApp on your computer first.",
                ));
            }
            let current = state.channels.settings;
            let settings = match setting.as_str() {
                "only_self_chat" => WhatsAppSettings {
                    only_self_chat: *on,
                    ..current
                },
                "auto_reply_enabled" => WhatsAppSettings {
                    auto_reply_enabled: *on,
                    ..current
                },
                _ => {
                    return Err(refusal(
                        ErrorCode::InvalidRequest,
                        "Unknown WhatsApp setting.",
                    ));
                }
            };
            Ok((
                Command::Connections(ConnectionCommand::UpdateWhatsAppSettings { settings }),
                "Updated WhatsApp settings.",
            ))
        }
        PhoneConnectionChange::SetTelegramSetting { setting, on } => {
            if !matches!(state.channels.telegram, TelegramStatus::Connected { .. }) {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Link Telegram on your computer first.",
                ));
            }
            let current = state.channels.telegram_settings;
            let settings = match setting.as_str() {
                "only_owner" => TelegramSettings {
                    only_owner: *on,
                    ..current
                },
                "auto_reply_enabled" => TelegramSettings {
                    auto_reply_enabled: *on,
                    ..current
                },
                _ => {
                    return Err(refusal(
                        ErrorCode::InvalidRequest,
                        "Unknown Telegram setting.",
                    ));
                }
            };
            Ok((
                Command::Connections(ConnectionCommand::UpdateTelegramSettings { settings }),
                "Updated Telegram settings.",
            ))
        }
        PhoneConnectionChange::SetGoogleService { service, on } => {
            let service = parse_google_service(service)
                .ok_or_else(|| refusal(ErrorCode::InvalidRequest, "Unknown Google service."))?;
            let GoogleState::Connected(account) = &state.google.state else {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Connect Google on your computer first.",
                ));
            };
            // Never trigger browser OAuth consent from a paired phone.
            if !account.granted.contains(&service) {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Allow this Google service on your computer first.",
                ));
            }
            Ok((
                Command::Google(GoogleCommand::SetService { service, on: *on }),
                "Updated Google service.",
            ))
        }
        PhoneConnectionChange::SetMicrosoftService { service, on } => {
            let service = parse_microsoft_service(service)
                .ok_or_else(|| refusal(ErrorCode::InvalidRequest, "Unknown Microsoft service."))?;
            let MicrosoftState::Connected(account) = &state.microsoft.state else {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Connect Microsoft 365 on your computer first.",
                ));
            };
            // Never trigger browser OAuth consent from a paired phone.
            if !account.granted.contains(&service) {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Allow this Microsoft service on your computer first.",
                ));
            }
            Ok((
                Command::Microsoft(MicrosoftCommand::SetService { service, on: *on }),
                "Updated Microsoft service.",
            ))
        }
        PhoneConnectionChange::SetNotebookLmPaused { paused } => {
            if !matches!(state.notebooklm.state, NotebookLmState::Connected(_)) {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Connect NotebookLM on your computer first.",
                ));
            }
            Ok((
                Command::NotebookLm(NotebookLmCommand::SetPaused(*paused)),
                if *paused {
                    "Paused NotebookLM."
                } else {
                    "Resumed NotebookLM."
                },
            ))
        }
        PhoneConnectionChange::CheckStoragePlace { id } => {
            let Some(place) = state.storage.place(id) else {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "This storage place is no longer linked.",
                ));
            };
            if !place.has_secret {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Enter the sign-in for this storage place on your computer first.",
                ));
            }
            Ok((
                Command::Storage(StorageCommand::Check { id: id.clone() }),
                "Checking storage place…",
            ))
        }
        PhoneConnectionChange::SetMcpEnabled { id, enabled } => {
            let Some(service) = state.mcp.service(id) else {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "This app is no longer connected.",
                ));
            };
            // Never approve or start an unapproved local program from a phone.
            if service.phase == McpPhase::NeedsApproval {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Review and approve this program on your computer first.",
                ));
            }
            Ok((
                Command::Mcp(McpCommand::SetEnabled {
                    id: id.clone(),
                    enabled: *enabled,
                }),
                if *enabled { "Turned on." } else { "Paused." },
            ))
        }
        PhoneConnectionChange::ReconnectMcp { id } => {
            let Some(service) = state.mcp.service(id) else {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "This app is no longer connected.",
                ));
            };
            if !service.enabled
                || !matches!(
                    service.phase,
                    McpPhase::Connected | McpPhase::Failed | McpPhase::Saved
                )
            {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Finish setting up this app on your computer first.",
                ));
            }
            Ok((
                Command::Mcp(McpCommand::Reconnect { id: id.clone() }),
                "Reconnecting…",
            ))
        }
        PhoneConnectionChange::SetMcpToolEnabled { id, tool, enabled } => {
            let Some(service) = state.mcp.service(id) else {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "This app is no longer connected.",
                ));
            };
            if service.phase == McpPhase::NeedsApproval {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "Review and approve this program on your computer first.",
                ));
            }
            if !service.tools.iter().any(|info| info.name == *tool) {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "This tool is no longer available.",
                ));
            }
            Ok((
                Command::Mcp(McpCommand::SetToolEnabled {
                    id: id.clone(),
                    tool: tool.clone(),
                    enabled: *enabled,
                }),
                "Updated tool.",
            ))
        }
    }
}
