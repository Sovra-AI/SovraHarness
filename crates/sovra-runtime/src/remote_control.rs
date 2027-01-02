//! Phone control actor: persistence, owned connection tasks and bounded UI dispatch.
pub(crate) mod connections;
pub(crate) mod connectors;
mod folders;
pub(crate) mod knowledge;
mod storage;
mod worker;
pub(crate) mod workflows;

use async_channel::{Receiver, Sender};
use sovra_core::{
    Event, MemoryStore,
    group::{DeviceId, PeerAddress},
    remote_control::{
        AccessError, DataQuery, ErrorCode, InvitationSecret, MAX_PAGE, MAX_REQUEST_BYTES,
        MAX_RESPONSE_BYTES, PAIRING_LIFETIME_MS, PROTOCOL_VERSION, PairingTicket, Press,
        RemoteAccess, RemoteCommand, RemoteConnection, RemoteEndpoint, RemoteEvent,
        RemoteOperation, RemoteRequest, RemoteResponse, RemoteState, SessionGuard,
        WORKFLOWS_FEATURE, WorkflowOperation, data,
    },
    skills::SkillCatalog,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    sync::oneshot,
    task::{JoinHandle, JoinSet},
};

pub type RemoteEndpointFuture =
    Pin<Box<dyn Future<Output = Result<Arc<dyn RemoteEndpoint>, String>> + Send>>;
/// Builds a phone listener.
///
/// `None` is a first open: the transport may pick a new direct port. `Some(address)`
/// is an address a phone already saved, and the new listener must still accept that
/// device key, that relay and those direct addresses. A fresh port the phone has
/// never been told is not a way back in.
pub type RemoteEndpointFactory =
    Arc<dyn Fn(Option<PeerAddress>) -> RemoteEndpointFuture + Send + Sync>;

/// The two clocks the sleep check reads. Production uses the operating system.
/// Tests advance these without waiting out a real sleep.
pub(crate) trait RemoteClock: Send + Sync {
    fn monotonic(&self) -> Instant;
    fn wall(&self) -> SystemTime;
}

struct SystemClock;

impl RemoteClock for SystemClock {
    fn monotonic(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

fn clock_of(config: Option<&RemoteConfig>) -> Arc<dyn RemoteClock> {
    #[cfg(test)]
    if let Some(clock) = config.and_then(|config| config.clock.clone()) {
        return clock;
    }
    let _ = config;
    Arc::new(SystemClock)
}

fn tick_every(config: Option<&RemoteConfig>) -> Duration {
    #[cfg(test)]
    if let Some(every) = config.and_then(|config| config.tick_every) {
        return every;
    }
    let _ = config;
    Duration::from_secs(1)
}

pub struct RemoteConfig {
    pub directory: PathBuf,
    pub transport: RemoteEndpointFactory,
    pub qr: crate::QrEncoder,
    /// Test-only clock. Production reads the operating system clocks.
    #[cfg(test)]
    pub(crate) clock: Option<Arc<dyn RemoteClock>>,
    /// Test-only gap between clock checks. Production checks once a second.
    #[cfg(test)]
    pub tick_every: Option<Duration>,
}

impl std::fmt::Debug for RemoteConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteConfig")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

pub(super) const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Binding endpoints waits for keychain access, preserved-port retries and initial
/// relay probing (`RELAY_WAIT`), which can exceed `IO_TIMEOUT`.
const BIND_TIMEOUT: Duration = Duration::from_secs(15);
/// The QUIC sender learns when the entire reply was acknowledged, not how much
/// reached the phone in between. Allow about 10 KiB/s and a short interruption,
/// but bound the time a stalled reader can hold a connection.
pub(super) fn reply_deadline(response: &RemoteResponse) -> Duration {
    if matches!(response, RemoteResponse::Error { .. }) {
        return IO_TIMEOUT;
    }
    let bytes = serde_json::to_vec(response).map_or(0, |bytes| bytes.len());
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    let extra_ms = bytes.saturating_mul(100_000) / (1024 * 1024);
    (Duration::from_secs(15) + Duration::from_millis(extra_ms)).min(Duration::from_mins(3))
}
/// How long an incoming connection may stay silent before its first request succeeds.
pub(super) const PRE_HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a connected phone may stay silent before its place is given up. Long
/// enough for a pause in use; the transport's keep-alives hold the path through
/// carrier NATs meanwhile, so coming back needs no new relay handshake.
pub(super) const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
/// Phone connections served at once.
const MAX_CONNECTIONS: usize = 32;
const UI_TIMEOUT: Duration = Duration::from_secs(3);
/// Record reads a phone may have open at once, and how long one may take: a store
/// read on a busy disk, not the UI thread, so it gets a little longer.
const MAX_QUERIES: usize = 8;
const DATA_TIMEOUT: Duration = Duration::from_secs(10);
const WORKSPACE_TIMEOUT: Duration = Duration::from_secs(65);

/// An admitted agent request: what to do, the folder it needs, and where it goes.
type AgentRequest = (
    sovra_core::code::CodeCommand,
    Option<(String, Option<String>)>,
    Sender<sovra_core::code::CodeCommand>,
);

/// An admitted request about workflows: who does it, for which phone, and what.
type WorkflowRequest = (workflows::PhoneWorkflows, String, Press, WorkflowOperation);

/// Reads the current schedule book, the person's zone and the web search switch
/// from the schedules runtime.
pub(crate) type ScheduleReader = Arc<
    dyn Fn() -> Pin<
            Box<dyn Future<Output = Result<crate::schedules::ScheduleReading, String>> + Send>,
        > + Send
        + Sync,
>;

/// The conversation the window shows, as the UI last reported it; `None` before any.
pub(crate) type OpenChat = Arc<std::sync::Mutex<Option<String>>>;

/// This computer's records a paired phone may read without the window: wired once in
/// the composition root. Missing pieces answer with empty lists, not errors.
#[derive(Clone)]
pub(crate) struct RemoteData {
    pub(crate) meetings: Option<crate::projects::Meetings>,
    pub(crate) groups: Option<tokio::sync::watch::Receiver<String>>,
    pub(crate) groups_runtime: Option<crate::groups::GroupRuntime>,
    pub(crate) files: Option<Arc<dyn sovra_core::files::FileStore>>,
    pub(crate) artifacts: Option<crate::artifacts::ArtifactRuntime>,
    pub(crate) memory: Option<Arc<dyn MemoryStore>>,
    pub(crate) skills: Arc<tokio::sync::RwLock<Arc<SkillCatalog>>>,
    pub(crate) schedules: Option<ScheduleReader>,
    pub(crate) notifications:
        Option<tokio::sync::watch::Receiver<sovra_core::notifications::Inbox>>,
    /// Every coding agent as of now, and the way to them.
    pub(crate) agents: Option<(
        tokio::sync::watch::Receiver<sovra_core::code::board::AgentBoard>,
        Sender<sovra_core::code::CodeCommand>,
    )>,
    pub(crate) updates: Option<tokio::sync::watch::Receiver<sovra_core::updates::UpdateState>>,
    pub(crate) open_chat: OpenChat,
    pub(crate) workspaces: Option<crate::plugins::workspace::WorkspaceHost>,
    /// The person's own folder, where choosing a project's folder begins.
    pub(crate) home: Option<PathBuf>,
    pub(crate) messaging: Option<crate::connections::ConnectionsRuntime>,
    /// Waiting terminal cards. `None` when this session has no terminal.
    pub(crate) approvals: Option<crate::terminal::PhoneBridge>,
    pub(crate) connectors: Option<connectors::ConnectorHub>,
    /// Workflows, their runs and their questions. While this is there a phone is told
    /// so when it says Hello.
    pub(crate) workflows: Option<workflows::PhoneWorkflows>,
    /// What Sovra knows: saved details, folders, people, and how they connect.
    pub(crate) knowledge: Option<knowledge::PhoneKnowledge>,
    /// Main runtime command sender used for phone deep-research review actions.
    pub(crate) research: Option<Sender<sovra_core::Command>>,
    /// Connections observed from runtime events, for paired phones even when closed.
    pub(crate) connections: Option<connections::PhoneConnections>,
    /// Shared local-encryption cipher protecting `phones.json`.
    pub(crate) vault: sovra_core::SharedVaultCipher,
    /// Set to `true` whenever local encryption is locked or the user is signed out.
    pub(crate) workspace_locked_or_signed_out: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) live_attachments: crate::chat_media::LiveChatAttachments,
    pub(crate) playback: Option<Arc<dyn sovra_core::media_playback::AudioPlaybackDevice>>,
}

impl RemoteData {
    /// No store, no schedules, the built-in skills: what a session without records has.
    #[cfg(test)]
    pub(crate) fn none() -> Self {
        Self {
            meetings: None,
            groups: None,
            groups_runtime: None,
            memory: None,
            files: None,
            artifacts: None,
            skills: Arc::new(tokio::sync::RwLock::new(Arc::new(SkillCatalog::default()))),
            schedules: None,
            notifications: None,
            agents: None,
            updates: None,
            open_chat: Arc::default(),
            workspaces: None,
            home: None,
            approvals: None,
            messaging: None,
            connectors: None,
            workflows: None,
            knowledge: None,
            research: None,
            connections: None,
            vault: sovra_core::SharedVaultCipher::plaintext(),
            workspace_locked_or_signed_out: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            live_attachments: crate::chat_media::LiveChatAttachments::default(),
            playback: None,
        }
    }

    async fn answer(self, query: DataQuery) -> RemoteResponse {
        if let Some(workflows) = &self.workflows
            && let Some(answered) = workflows.read(&query).await
        {
            return answered;
        }
        if let Some(knowledge) = &self.knowledge
            && let Some(answered) = knowledge.answer(&query).await
        {
            return answered;
        }
        if let Some(connections) = &self.connections
            && let Some(answered) = connections.answer(&query).await
        {
            return answered;
        }
        let memory = self.memory.as_ref();
        let value = match query {
            DataQuery::ProjectChats { project } => {
                let Some(service) = self.meetings else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Projects on the computer first.",
                    );
                };
                let open = self
                    .open_chat
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                service.chats(&project, open.as_deref()).await
            }
            DataQuery::Library {
                project,
                filter,
                query,
                offset,
            } => {
                let (Some(service), Some(artifacts)) = (self.meetings, self.artifacts) else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Artifacts on the computer first.",
                    );
                };
                service
                    .library(
                        &artifacts,
                        data::library::Page {
                            project: project.as_deref(),
                            filter: filter.as_deref(),
                            query: query.as_deref().unwrap_or_default(),
                            offset,
                        },
                    )
                    .await
            }
            DataQuery::LibraryItem {
                project,
                item_kind,
                id,
                updated_at_ms,
                offset,
            } => {
                let (Some(service), Some(artifacts)) = (self.meetings, self.artifacts) else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Artifacts on the computer first.",
                    );
                };
                service
                    .library_item(
                        &artifacts,
                        project.as_deref(),
                        &item_kind,
                        &id,
                        updated_at_ms,
                        offset,
                    )
                    .await
            }
            DataQuery::LibraryLink {
                project,
                id,
                revision,
                updated_at_ms,
                linked,
            } => {
                let (Some(service), Some(artifacts)) = (self.meetings, self.artifacts) else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Artifacts on the computer first.",
                    );
                };
                let link = crate::projects::phone::Link {
                    artifacts,
                    id: id.clone(),
                    revision,
                    updated_at_ms,
                    linked,
                };
                service.link(project.clone(),link).await.map(|revision|serde_json::json!({"project":project,"id":id,"linked":linked,"revision":revision}))
            }
            DataQuery::MeetingProjects {} => {
                let Some(service) = self.meetings else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Projects on your computer to get started.",
                    );
                };
                service
                    .book()
                    .await
                    .map(|book| data::meeting_projects(&book))
            }
            DataQuery::Meetings { ref project } | DataQuery::Meeting { ref project, .. } => {
                let Some(service) = self.meetings else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Projects on your computer to get started.",
                    );
                };
                service.book().await.and_then(|book| {
                    let p = book
                        .get(project)
                        .filter(|p| p.is_active())
                        .ok_or("Open Projects and choose a current project.")?;
                    if let DataQuery::Meeting { ref id, .. } = query {
                        data::meeting(p, id, 0)
                            .ok_or_else(|| "This meeting is no longer available.".to_owned())
                    } else {
                        Ok(data::meetings(p))
                    }
                })
            }
            DataQuery::SaveMeeting {
                project,
                id,
                revision,
                title,
                notes,
                add_actions,
                board_id,
            } => {
                let Some(service) = self.meetings else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Projects on your computer to get started.",
                    );
                };
                let draft = sovra_core::projects::MeetingDraft {
                    id: id.clone(),
                    revision,
                    title,
                    notes,
                    add_actions,
                    board_id,
                };
                match service.save(project, draft).await {
                    Ok((p, added)) => data::meeting(&p, &id, added)
                        .ok_or_else(|| "Open the saved meeting again.".to_owned()),
                    Err(message) if message == sovra_core::projects::STALE_MEETING => {
                        return failure(ErrorCode::StaleObservation, &message);
                    }
                    Err(message) => Err(message),
                }
            }
            DataQuery::ProjectBoards { ref project } => {
                let Some(service) = self.meetings else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Projects on your computer to get started.",
                    );
                };
                service.book().await.and_then(|book| {
                    let p = book
                        .get(project)
                        .filter(|p| p.is_active())
                        .ok_or("Open Projects and choose a current project.")?;
                    Ok(data::project_boards(p))
                })
            }
            DataQuery::ProjectBoardMutate { project, action } => {
                let Some(service) = self.meetings else {
                    return failure(
                        ErrorCode::StorageUnavailable,
                        "Open Projects on your computer to get started.",
                    );
                };
                match service.mutate_board(project, action).await {
                    Ok(p) => Ok(data::project_boards(&p)),
                    Err(message) if message.starts_with("The board changed.") => {
                        return failure(ErrorCode::StaleObservation, &message);
                    }
                    Err(message) => Err(message),
                }
            }
            DataQuery::Chats { limit } => {
                let open = self
                    .open_chat
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                let book = match self.meetings {
                    Some(service) => match service.book().await {
                        Ok(book) => Some(book),
                        Err(message) => return failure(ErrorCode::StorageUnavailable, &message),
                    },
                    None => None,
                };
                let chats = match memory {
                    Some(store) => store.chat_summaries(MAX_PAGE).await,
                    None => Ok(Arc::default()),
                };
                chats.map_err(|error| error.to_string()).map(|chats| {
                    let mut value = data::chat_list(&chats, limit, open.as_deref());
                    if let (Some(book), Some(rows)) = (book, value["chats"].as_array_mut()) {
                        for row in rows {
                            if let Some(project) = row["id"]
                                .as_str()
                                .and_then(|id| book.of_chat(id))
                                .filter(|p| p.is_active())
                            {
                                row["project"] = project.id.clone().into();
                            }
                        }
                    }
                    value
                })
            }
            DataQuery::Messages {
                chat,
                before,
                limit,
            } => {
                // An open project chat can predate the phone's recent list.
                // Fetch only its current, non-deleted thread by exact ID.
                let found = match memory {
                    Some(store) => store.shared_chat_thread(&chat).await,
                    None => Ok(None),
                };
                match found {
                    Ok(Some(thread)) => {
                        let calls = self
                            .approvals
                            .as_ref()
                            .map(crate::terminal::PhoneBridge::waiting)
                            .unwrap_or_default();
                        let mut page = data::messages(&thread, before, limit, &calls);
                        if let Some(workflows) = &self.workflows {
                            workflows.add_plans(&mut page, &thread);
                        }
                        if let Some(messaging) = self.messaging
                            && let Some(cards) = page["approvals"].as_array_mut()
                        {
                            cards.extend(messaging.phone_reviews(chat).await);
                        }
                        Ok(page)
                    }
                    Ok(None) => {
                        return failure(
                            ErrorCode::InvalidRequest,
                            "No chat with that id on this computer. Ask for the chats again.",
                        );
                    }
                    Err(error) => Err(error.to_string()),
                }
            }
            DataQuery::Outputs { chat } => match &self.artifacts {
                Some(library) => library.phone_outputs(&chat).await,
                None => Ok(data::outputs([], &chat)),
            },
            DataQuery::Output {
                chat,
                id,
                updated_at_ms,
                offset,
            } => {
                let result = match &self.artifacts {
                    Some(library) => {
                        library
                            .phone_output(&chat, &id, updated_at_ms, offset)
                            .await
                    }
                    None => Ok(None),
                };
                match result {
                    Ok(Some(value)) => Ok(value),
                    Ok(None) => {
                        return failure(
                            ErrorCode::InvalidRequest,
                            "This result changed or is unavailable. Open it again.",
                        );
                    }
                    Err(error) => Err(error),
                }
            }
            DataQuery::Attachment {
                chat,
                id,
                offset,
                thumbnail,
            } => {
                use base64::Engine as _;
                let unavailable = || {
                    failure(
                        ErrorCode::InvalidRequest,
                        "This file is unavailable in this chat. Reopen the conversation and try again.",
                    )
                };
                let Some(memory) = memory else {
                    return unavailable();
                };
                let thread = match memory.shared_chat_thread(&chat).await {
                    Ok(Some(thread)) => thread,
                    Ok(None) => return unavailable(),
                    Err(error) => {
                        return failure(ErrorCode::StorageUnavailable, &error.to_string());
                    }
                };
                let Some(file) = thread
                    .messages
                    .iter()
                    .flat_map(|m| &m.attachments)
                    .find(|f| f.id == id)
                else {
                    return unavailable();
                };
                let chunk = if thumbnail {
                    if file.thumbnail.is_empty()
                        || file.thumbnail.len() > 256 * 1024
                        || offset > file.thumbnail.len()
                    {
                        return unavailable();
                    }
                    let end = (offset + 48 * 1024).min(file.thumbnail.len());
                    Ok((
                        "preview.png".to_owned(),
                        file.thumbnail[offset..end].to_vec(),
                        end < file.thumbnail.len(),
                    ))
                } else {
                    let Some(store) = self.files else {
                        return unavailable();
                    };
                    let key = id.clone();
                    tokio::task::spawn_blocking(move || store.attachment_chunk(&key, offset))
                        .await
                        .map_err(|_| "The file could not be read.".to_owned())
                        .and_then(|result| result.map_err(|e| e.to_string()))
                };
                chunk.map(|(name, bytes, more)| serde_json::json!({"id":id,"name":name,"offset":offset,
                    "next":more.then_some(offset + bytes.len()),"data":base64::engine::general_purpose::STANDARD.encode(bytes)}))
            }
            DataQuery::Media {
                source_kind,
                scope_id,
                id,
                version_ms,
                offset,
                thumbnail,
            } => {
                match answer_media_query(
                    &source_kind,
                    scope_id.as_deref(),
                    &id,
                    version_ms,
                    offset,
                    thumbnail,
                    self.meetings.as_ref(),
                    self.artifacts.as_ref(),
                    memory,
                    self.files.as_ref(),
                    Some(&self.live_attachments),
                    self.playback.as_ref(),
                )
                .await
                {
                    Ok(value) => Ok(value),
                    Err((code, msg)) => return failure(code, &msg),
                }
            }
            DataQuery::Schedules {} => match &self.schedules {
                Some(reader) => reader().await.map(|read| {
                    data::schedules(&read.book, crate::schedules::now(), &read.zone, read.web)
                }),
                None => Err("Schedules are not running in this session.".to_owned()),
            },
            DataQuery::Approval { chat, id, choice } => {
                let applied = if id.starts_with("send:") || id.starts_with("renew:") {
                    match self.messaging {
                        Some(messaging) => messaging.phone_decision(chat, id, choice).await,
                        None => false,
                    }
                } else {
                    self.approvals
                        .as_ref()
                        .is_some_and(|approvals| approvals.decide(&chat, &id, &choice))
                };
                Ok(serde_json::json!({ "applied": applied }))
            }
            DataQuery::Groups {} => match &self.groups {
                Some(summary) => Ok(serde_json::json!({ "summary": &*summary.borrow() })),
                None => Err("Groups are unavailable on this computer.".into()),
            },
            DataQuery::Skills {} => {
                let catalog = self.skills.read().await;
                let connectors = self
                    .connectors
                    .as_ref()
                    .map(connectors::ConnectorHub::all)
                    .unwrap_or_default();
                Ok(data::skills_with_connectors(catalog.skills(), &connectors))
            }
            DataQuery::ConnectorStatus { connector, skill } => {
                let Some(id) = sovra_core::skills::ConnectorId::from_slug(&connector) else {
                    return failure(ErrorCode::InvalidRequest, "Unknown connector.");
                };
                let catalog = self.skills.read().await;
                let Some(found) = catalog.find(&skill).filter(|entry| entry.enabled) else {
                    return failure(ErrorCode::InvalidRequest, "That skill is not available.");
                };
                if found.required_connector() != Some(id) {
                    return failure(
                        ErrorCode::InvalidRequest,
                        "That skill does not use this connector.",
                    );
                }
                let canonical = found.name.clone();
                drop(catalog);
                let setup = self.connectors.as_ref().map_or_else(
                    || sovra_core::skills::ConnectorSetup::default_for(id, &canonical),
                    |hub| hub.status(id, &canonical),
                );
                Ok(serde_json::json!({ "connector": setup }))
            }
            DataQuery::InstallConnector { connector, skill } => {
                let Some(id) = sovra_core::skills::ConnectorId::from_slug(&connector) else {
                    return failure(ErrorCode::InvalidRequest, "Unknown connector.");
                };
                let catalog = self.skills.read().await;
                let Some(found) = catalog.find(&skill).filter(|entry| entry.enabled) else {
                    return failure(ErrorCode::InvalidRequest, "That skill is not available.");
                };
                if found.required_connector() != Some(id) {
                    return failure(
                        ErrorCode::InvalidRequest,
                        "That skill does not use this connector.",
                    );
                }
                let canonical = found.name.clone();
                drop(catalog);
                match self.connectors.as_ref() {
                    Some(hub) => hub
                        .start_install(id, &canonical)
                        .map(|setup| serde_json::json!({ "connector": setup })),
                    None => {
                        Err("Connector installation is unavailable on this computer.".to_owned())
                    }
                }
            }
            DataQuery::GroupsOverview {} => match &self.groups_runtime {
                Some(groups) => groups.overview().await,
                None => Err("Groups are unavailable on this computer.".into()),
            },
            DataQuery::GroupDetail {
                group,
                filter,
                limit,
                before,
            } => match &self.groups_runtime {
                Some(groups) => match sovra_core::group::GroupId::from_hex(&group) {
                    Ok(group) => groups.detail(group, filter.as_deref(), limit, before).await,
                    Err(_) => Err("Invalid group id.".to_owned()),
                },
                None => Err("Groups are unavailable on this computer.".into()),
            },
            DataQuery::GroupMutate { action } => match &self.groups_runtime {
                Some(groups) => groups.mutate(action).await,
                None => Err("Groups are unavailable on this computer.".into()),
            },
            DataQuery::GroupFileChunk { group, op, offset } => match &self.groups_runtime {
                Some(groups) => match (
                    sovra_core::group::GroupId::from_hex(&group),
                    sovra_core::group::OpHash::from_hex(&op),
                ) {
                    (Ok(group), Ok(op)) => groups.file_chunk(group, op, offset).await,
                    (Err(_), _) => Err("Invalid group id.".to_owned()),
                    (_, Err(_)) => Err("Invalid file id.".to_owned()),
                },
                None => Err("Groups are unavailable on this computer.".into()),
            },
            DataQuery::Agents { limit } => match &self.agents {
                Some((board, commands)) => {
                    let board = board.borrow();
                    if !board.loaded {
                        // Saved agents are read when the Code page first opens; a phone
                        // asking for them is a reason to read them too.
                        let _ = commands.try_send(sovra_core::code::CodeCommand::Load);
                    }
                    Ok(data::agents(&board, limit))
                }
                None => Err("Coding sessions are unavailable on this connection.".to_owned()),
            },
            DataQuery::Folders { path } => {
                let projects = self
                    .agents
                    .as_ref()
                    .map(|(board, _)| board.borrow().projects())
                    .unwrap_or_default();
                // `invalid_request` to the first read means an older Sovra to a phone.
                let refused = if path.is_some() {
                    ErrorCode::InvalidRequest
                } else {
                    ErrorCode::StorageUnavailable
                };
                return match folders::read(path, self.home, projects).await {
                    Ok(value) => RemoteResponse::Result { value },
                    Err(error) => failure(refused, &error),
                };
            }
            DataQuery::Notifications { limit } => {
                let inbox = self
                    .notifications
                    .as_ref()
                    .map(|reader| reader.borrow().clone())
                    .unwrap_or_default();
                let updates = self.updates.as_ref().map(|reader| reader.borrow().clone());
                Ok(data::notifications(&inbox, updates.as_ref(), limit))
            }
            // Answered above wherever there is Knowledge to read.
            DataQuery::Knowledge {}
            | DataQuery::KnowledgeList { .. }
            | DataQuery::KnowledgeItem { .. }
            | DataQuery::KnowledgeSearch { .. }
            | DataQuery::KnowledgeChange { .. } => {
                return failure(
                    ErrorCode::StorageUnavailable,
                    "Knowledge is unavailable on this connection.",
                );
            }
            // Answered above wherever Connections are observed.
            DataQuery::Connections {}
            | DataQuery::ConnectionsSearch { .. }
            | DataQuery::ConnectionDetail { .. }
            | DataQuery::ConnectionChange { .. } => {
                return failure(
                    ErrorCode::StorageUnavailable,
                    "Connections are unavailable on this connection.",
                );
            }
            // Answered above wherever there are workflows to read.
            DataQuery::Workflows { .. }
            | DataQuery::Workflow { .. }
            | DataQuery::WorkflowRuns { .. }
            | DataQuery::WorkflowRun { .. }
            | DataQuery::WorkflowQuestions { .. }
            | DataQuery::WorkflowQuestion { .. } => {
                return failure(
                    ErrorCode::StorageUnavailable,
                    "Workflows are unavailable on this connection.",
                );
            }
        };
        match value {
            Ok(value) => RemoteResponse::Result { value },
            Err(error)
                if error == crate::projects::phone::STALE
                    || error == crate::projects::reader::CHANGED =>
            {
                failure(ErrorCode::StaleObservation, &error)
            }
            Err(error) if error == crate::projects::phone::OUTCOME_UNKNOWN => {
                failure(ErrorCode::OutcomeUnknown, &error)
            }
            Err(error) => failure(ErrorCode::StorageUnavailable, &error),
        }
    }
}
/// A computer that should be reachable tries again after a failed start (no
/// network yet, a locked keychain): first soon, then more slowly.
const FIRST_RETRY: Duration = Duration::from_secs(5);
const MAX_RETRY: Duration = Duration::from_secs(60);
/// A gap this long between two one-second ticks means the computer was asleep.
/// An ordinary tick is one second, and setting the clock back is not sleep.
const SLEEP_GAP: Duration = Duration::from_secs(30);

/// Whether the computer slept between two ticks. macOS and Linux stop the
/// monotonic clock during sleep, so only the wall clock runs ahead. Windows may
/// advance both. A clock moved backwards does not count.
fn slept(monotonic: Duration, wall: Duration) -> bool {
    monotonic > SLEEP_GAP || wall.saturating_sub(monotonic) > SLEEP_GAP
}

/// How often to check whether local network interfaces changed.
const NETWORK_CHECK_EVERY: Duration = Duration::from_secs(3);
/// Non-disruptive `notify_network_change` probe before tearing down endpoints.
const NETWORK_CHANGE_NOTIFY_AT: Duration = Duration::from_secs(15);
/// How long phone access may be cut off from every relay before it is opened afresh.
/// Longer than a relay reconnecting by itself after a blip; short enough that a phone
/// is not kept out for long.
const FIRST_CUT_OFF_RESTART: Duration = Duration::from_secs(45);
/// How long the primary relay may stay offline while another relay is connected
/// and no connection had recent activity before endpoints are reopened.
const PARTIAL_CUT_OFF_RESTART: Duration = Duration::from_secs(90);
/// Connections silent longer than this do not hold back cut-off recovery.
const RECENT_ACTIVITY_WINDOW: Duration = Duration::from_secs(30);
/// With no Internet at all a restart cannot help, so they thin out to this.
const MAX_CUT_OFF_RESTART: Duration = Duration::from_mins(2);
/// Follow-up relay probes after waking from sleep, giving Wi-Fi/DHCP/DNS time to settle.
const WAKE_FOLLOW_UPS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(15)];

enum ControlMessage {
    Command(RemoteCommand),
    PauseForLock,
    Unlocked,
}

pub(crate) struct RemoteRuntime {
    commands: Sender<ControlMessage>,
    events: Sender<Event>,
    task: JoinHandle<()>,
}

impl RemoteRuntime {
    pub(crate) fn start(
        config: Option<RemoteConfig>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
        data: RemoteData,
    ) -> Self {
        let (commands, incoming) = async_channel::bounded(32);
        let output = events.clone();
        let task = handle.spawn(async move {
            Actor::new(config, output, data).await.run(incoming).await;
        });
        Self {
            commands,
            events,
            task,
        }
    }

    pub(crate) fn send(&self, command: RemoteCommand) {
        if self
            .commands
            .try_send(ControlMessage::Command(command))
            .is_err()
        {
            let _ = self
                .events
                .try_send(Event::RemoteControl(Box::new(RemoteEvent::Error(
                    "Phone control is busy. Wait briefly and try again.".into(),
                ))));
        }
    }

    pub(crate) fn clone_lock_notifier(&self) -> Arc<dyn Fn() + Send + Sync> {
        let commands = self.commands.clone();
        Arc::new(move || {
            let _ = commands.try_send(ControlMessage::PauseForLock);
        })
    }

    /// For when Sovra is unlocked: reads the paired phones if they could not be read
    /// before, and listens for them as at a start.
    pub(crate) fn unlocked(&self) -> impl Fn() + Send + Sync + 'static {
        let commands = self.commands.downgrade();
        move || {
            if let Some(commands) = commands.upgrade() {
                let _ = commands.try_send(ControlMessage::Unlocked);
            }
        }
    }

    pub(crate) async fn stop(self) {
        self.commands.close();
        let _ = self.task.await;
    }
}

pub(super) enum WorkerMessage {
    Connected {
        generation: DeviceId,
        id: u64,
        connection: Arc<dyn RemoteConnection>,
    },
    Request {
        generation: DeviceId,
        id: u64,
        peer: DeviceId,
        request: Box<RemoteRequest>,
        reply: oneshot::Sender<RemoteResponse>,
    },
}

struct Controller {
    connection: u64,
    phone: DeviceId,
    session: DeviceId,
    guard: SessionGuard,
    workspace: Option<crate::plugins::workspace::PhoneWorkspace>,
}

struct Pending {
    phone: DeviceId,
    session: DeviceId,
    deadline: Instant,
    reply: oneshot::Sender<RemoteResponse>,
}

struct Actor {
    config: Option<RemoteConfig>,
    storage_lock: Option<std::fs::File>,
    storage_error: Option<String>,
    events: Sender<Event>,
    policy: RemoteAccess,
    state: RemoteState,
    origin: Instant,
    endpoint: Option<Arc<dyn RemoteEndpoint>>,
    tasks: JoinSet<u64>,
    connections: BTreeMap<u64, Arc<dyn RemoteConnection>>,
    live_connections: BTreeSet<u64>,
    last_activity: BTreeMap<u64, Instant>,
    controller: Option<Controller>,
    pending: BTreeMap<u64, Pending>,
    request_id: u64,
    /// When to try starting again, while access should be on but is not.
    retry_at: Option<Instant>,
    retry_delay: Duration,
    /// Both clocks at the last tick, to notice that the computer slept.
    clock: Arc<dyn RemoteClock>,
    last_tick: (Instant, SystemTime),
    /// Last observed interface fingerprint and when it was checked.
    last_network_fingerprint: Option<u64>,
    last_network_check: Option<Instant>,
    /// Since when no relay has been connected, while access is on.
    cut_off_since: Option<Instant>,
    notified_cut_off: bool,
    /// Since when at least one relay (or the primary) was down while another stayed up.
    partial_cut_off_since: Option<Instant>,
    notified_partial: bool,
    /// How long to stay cut off before the next restart; it grows while restarts do not help.
    cut_off_wait: Duration,
    /// Scheduled `notify_network_change` follow-ups after waking from sleep.
    wake_follow_ups: Vec<Instant>,
    /// Address a phone already saved. The next listen must keep it dialable.
    preserve_address: Option<PeerAddress>,
    data: RemoteData,
    /// Record reads in progress, each owned here so stopping access cancels them.
    queries: JoinSet<()>,
}

/// What is kept of phone access on this computer.
struct Kept {
    lock: Option<std::fs::File>,
    policy: RemoteAccess,
    state: RemoteState,
}

impl Kept {
    async fn read(config: Option<&RemoteConfig>, vault: &sovra_core::SharedVaultCipher) -> Self {
        let loaded = match config {
            Some(config) => storage::open(&config.directory, vault)
                .await
                .map(|(lock, policy)| (Some(lock), policy)),
            None => Ok((None, RemoteAccess::default())),
        };
        let (lock, policy, error) = match loaded {
            Ok((lock, policy)) => (lock, policy, None),
            Err(error) => (None, RemoteAccess::default(), Some(error)),
        };
        // A damaged label must never change which phones are allowed to connect.
        let (computer_name, name_error) = match config.filter(|_| lock.is_some()) {
            Some(config) => match storage::computer_name(&config.directory).await {
                Ok(name) => (name, None),
                Err(error) => (None, Some(error)),
            },
            None => (None, None),
        };
        let state = RemoteState {
            computer_name,
            name_error,
            phones: policy.phones().to_vec(),
            error,
            ..RemoteState::default()
        };
        Self {
            lock,
            policy,
            state,
        }
    }
}

impl Actor {
    async fn new(config: Option<RemoteConfig>, events: Sender<Event>, data: RemoteData) -> Self {
        let Kept {
            lock,
            policy,
            state,
        } = Kept::read(config.as_ref(), &data.vault).await;
        let clock = clock_of(config.as_ref());
        let last_tick = (clock.monotonic(), clock.wall());
        Self {
            config,
            storage_lock: lock,
            storage_error: state.error.clone(),
            events,
            policy,
            state,
            origin: Instant::now(),
            endpoint: None,
            tasks: JoinSet::new(),
            connections: BTreeMap::new(),
            live_connections: BTreeSet::new(),
            last_activity: BTreeMap::new(),
            controller: None,
            pending: BTreeMap::new(),
            request_id: 0,
            retry_at: None,
            retry_delay: FIRST_RETRY,
            clock,
            last_tick,
            last_network_fingerprint: None,
            last_network_check: None,
            preserve_address: None,
            cut_off_since: None,
            notified_cut_off: false,
            partial_cut_off_since: None,
            notified_partial: false,
            cut_off_wait: FIRST_CUT_OFF_RESTART,
            wake_follow_ups: Vec::new(),
            data,
            queries: JoinSet::new(),
        }
    }

    fn workspace_blocked(&self) -> bool {
        self.data
            .workspace_locked_or_signed_out
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Listens where the phones last reached this computer, if that is still free.
    async fn start_as_before(&mut self) {
        if let Some(config) = &self.config {
            self.preserve_address = storage::restart_hint(&config.directory).await;
        }
        self.command(RemoteCommand::Start).await;
        // A port may now belong to another program. The normal retry
        // must be free to bind a new one if the first attempt failed.
        self.preserve_address = None;
    }

    /// Sovra was unlocked. The paired phones cannot be read before. Whether somebody is
    /// signed in may not be known yet: until then every request is refused, as it is
    /// when they sign out while phones are connected.
    async fn unlocked(&mut self) {
        if self.config.is_none() || self.storage_lock.is_some() {
            return;
        }
        let Kept {
            lock,
            policy,
            state,
        } = Kept::read(self.config.as_ref(), &self.data.vault).await;
        self.storage_lock = lock;
        self.storage_error.clone_from(&state.error);
        self.policy = policy;
        self.state = state;
        if self.policy.starts_at_launch() {
            self.start_as_before().await;
        } else {
            self.publish().await;
        }
    }

    async fn run(mut self, commands: Receiver<ControlMessage>) {
        if self.config.is_some() {
            // A paired computer that was not stopped listens from launch, so a phone
            // away from home reaches it without anyone at the keyboard. This runs on
            // the runtime, after the window is up, so a slow keychain delays only
            // phone access. Do not auto-start while local encryption is locked.
            if self.policy.starts_at_launch() && !self.workspace_blocked() {
                self.start_as_before().await;
            } else {
                self.publish().await;
            }
        }
        let (messages, inbox) = async_channel::bounded(32);
        let mut tick = tokio::time::interval(tick_every(self.config.as_ref()));
        // One check after a stall, not a burst of restarts for the ticks that were missed.
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut admissions = 0;
        let mut requests = 0;
        let mut stranger_requests = 0;
        let mut connection_id = 0_u64;
        loop {
            tokio::select! {
                biased;
                message = commands.recv() => {
                    let Ok(message) = message else { break };
                    match message {
                        ControlMessage::Command(command) => self.command(command).await,
                        ControlMessage::Unlocked => self.unlocked().await,
                        ControlMessage::PauseForLock => {
                            self.clear_invitation();
                            self.clear_controller();
                            self.queries.abort_all();
                            self.publish().await;
                        }
                    }
                }
                _ = tick.tick() => {
                    admissions = 0;
                    requests = 0;
                    stranger_requests = 0;
                    let now = Instant::now();
                    self.notice_sleep().await;
                    self.run_wake_follow_ups(now).await;
                    self.check_network_change(now).await;
                    self.make_room();
                    self.restart_when_cut_off(now).await;
                    self.expire().await;
                    self.retry().await;
                }
                finished = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    if let Some(Ok(id)) = finished {
                        self.live_connections.remove(&id);
                        self.connections.remove(&id);
                        self.last_activity.remove(&id);
                        if self.controller.as_ref().is_some_and(|owner| owner.connection == id) {
                            self.clear_controller();
                            self.publish().await;
                        }
                    } else if finished.is_some() {
                        self.disable().await;
                        self.state.error = Some("Phone connection worker stopped. Start remote control again.".into());
                        self.schedule_retry();
                        self.publish().await;
                    }
                }
                // A finished record read has already sent its reply; this only frees its place.
                _ = self.queries.join_next(), if !self.queries.is_empty() => {}
                message = inbox.recv() => {
                    if let Ok(message) = message {
                        match message {
                            WorkerMessage::Connected { generation, id, connection } => {
                                self.record_connection(generation, id, connection);
                            }
                            WorkerMessage::Request { generation, id, peer, request, reply } => {
                                // Paired phones and everyone else are counted apart, so a
                                // flood from a phone that is not paired (a forgotten one
                                // still knows the address) cannot use up the paired
                                // phone's requests.
                                let paired = self.policy.phones().iter().any(|phone| phone.device == peer);
                                let over = if paired {
                                    requests += 1;
                                    requests > 32
                                } else {
                                    stranger_requests += 1;
                                    stranger_requests > 8
                                };
                                if self.state.generation != Some(generation) || !self.live_connections.contains(&id) {
                                    let _ = reply.send(self.generation_stopped_failure(
                                        self.state.generation != Some(generation),
                                    ));
                                } else if over {
                                    let _ = reply.send(failure(ErrorCode::Busy, "Too many requests. Wait briefly."));
                                } else {
                                    if paired {
                                        self.last_activity.insert(id, Instant::now());
                                    }
                                    self.incoming(id, peer, *request, reply).await;
                                }
                            }
                        }
                    }
                }
                accepted = accept(self.endpoint.as_ref()), if self.endpoint.is_some() && self.tasks.len() < MAX_CONNECTIONS && admissions < 16 => {
                    admissions += 1;
                    if let Ok(handshake) = accepted {
                        let Some(id) = connection_id.checked_add(1) else { break };
                        connection_id = id;
                        self.live_connections.insert(id);
                        self.last_activity.insert(id, Instant::now());
                        let generation = self.state.generation.expect("active endpoint has an activation");
                        let messages = messages.clone();
                        self.tasks.spawn(worker::serve(id, generation, handshake, messages));
                    } else {
                        self.disable().await;
                        self.state.error = Some("Phone connection stopped. Start remote control again.".into());
                        self.schedule_retry();
                        self.publish().await;
                    }
                }
            }
        }
        self.disable().await;
    }

    /// Only while access should be on: an explicit Stop never comes back by itself.
    fn schedule_retry(&mut self) {
        if self.policy.starts_at_launch() {
            self.retry_at = Some(Instant::now() + self.retry_delay);
            self.retry_delay = (self.retry_delay * 2).min(MAX_RETRY);
            if let Some(error) = &mut self.state.error {
                error.push_str(" Sovra will try again shortly.");
            }
        }
    }

    async fn retry(&mut self) {
        if self.endpoint.is_some() || self.retry_at.is_none_or(|at| at > Instant::now()) {
            return;
        }
        self.retry_at = None;
        match self.enable().await {
            Ok(()) => {
                self.retry_delay = FIRST_RETRY;
                tracing::info!("phone access came back on");
            }
            Err(error) => {
                self.state.error = Some(error);
                self.schedule_retry();
            }
        }
        self.publish().await;
    }

    /// Report `StaleSession` during automatic restarts so phones reconnect quietly
    /// instead of displaying "phone control is off".
    fn generation_stopped_failure(&self, generation_changed: bool) -> RemoteResponse {
        if generation_changed && self.policy.starts_at_launch() {
            failure(
                ErrorCode::StaleSession,
                "Refreshing the connection. Reconnecting…",
            )
        } else {
            failure(ErrorCode::Disabled, "Remote control stopped.")
        }
    }

    async fn check_network_change(&mut self, now: Instant) {
        let Some(endpoint) = self.endpoint.clone() else {
            return;
        };
        if self
            .last_network_check
            .is_some_and(|at| now.saturating_duration_since(at) < NETWORK_CHECK_EVERY)
        {
            return;
        }
        self.last_network_check = Some(now);
        let Some(fingerprint) = network_fingerprint(&endpoint).await else {
            return;
        };
        if let Some(previous) = self.last_network_fingerprint {
            if previous != fingerprint {
                tracing::info!("network interfaces changed; probing phone relays");
                self.last_network_fingerprint = Some(fingerprint);
                self.cut_off_wait = FIRST_CUT_OFF_RESTART;
                self.cut_off_since = None;
                self.notified_cut_off = false;
                self.partial_cut_off_since = None;
                self.notified_partial = false;
                let _ = tokio::time::timeout(IO_TIMEOUT, endpoint.notify_network_change()).await;
            }
        } else {
            self.last_network_fingerprint = Some(fingerprint);
        }
    }

    async fn run_wake_follow_ups(&mut self, now: Instant) {
        if !self.wake_follow_ups.iter().any(|at| *at <= now) {
            return;
        }
        self.wake_follow_ups.retain(|at| *at > now);
        let Some(endpoint) = self.endpoint.clone() else {
            return;
        };
        if endpoint
            .relay_health()
            .is_some_and(|health| health.connected < health.total)
        {
            let _ = tokio::time::timeout(IO_TIMEOUT, endpoint.notify_network_change()).await;
        } else {
            self.wake_follow_ups.clear();
        }
    }

    /// Two-stage cut-off recovery: first probe interfaces/relays non-disruptively
    /// at 15 s when any relay is down; then reopen endpoints at 45 s when every relay
    /// is down (or 90 s when the primary publisher is down and no connection has been
    /// active in the last 30 s). Paired phones stay paired and pairing codes stay open.
    async fn restart_when_cut_off(&mut self, now: Instant) {
        let Some(endpoint) = self.endpoint.clone() else {
            self.cut_off_since = None;
            self.notified_cut_off = false;
            self.partial_cut_off_since = None;
            self.notified_partial = false;
            return;
        };
        let Some(health) = endpoint.relay_health() else {
            self.cut_off_since = None;
            self.notified_cut_off = false;
            self.partial_cut_off_since = None;
            self.notified_partial = false;
            return;
        };
        if health.connected == health.total && health.primary_connected {
            self.cut_off_since = None;
            self.notified_cut_off = false;
            self.partial_cut_off_since = None;
            self.notified_partial = false;
            self.cut_off_wait = FIRST_CUT_OFF_RESTART;
            return;
        }
        let has_recent_activity = self.last_activity.iter().any(|(id, at)| {
            self.live_connections.contains(id)
                && now.saturating_duration_since(*at) < RECENT_ACTIVITY_WINDOW
        });
        if health.connected > 0 {
            self.cut_off_since = None;
            self.notified_cut_off = false;
            let since = *self.partial_cut_off_since.get_or_insert(now);
            let elapsed = now.saturating_duration_since(since);
            if !self.notified_partial && elapsed >= NETWORK_CHANGE_NOTIFY_AT {
                self.notified_partial = true;
                let _ = tokio::time::timeout(IO_TIMEOUT, endpoint.notify_network_change()).await;
            }
            if health.primary_connected
                || has_recent_activity
                || self.state.invitation.is_some()
                || elapsed < PARTIAL_CUT_OFF_RESTART
            {
                return;
            }
            tracing::info!(
                waited_s = PARTIAL_CUT_OFF_RESTART.as_secs(),
                connected = health.connected,
                total = health.total,
                "primary phone relay stayed offline; restarting phone access"
            );
            self.reopen_for_cut_off(&endpoint).await;
            return;
        }
        self.partial_cut_off_since = None;
        self.notified_partial = false;
        let since = *self.cut_off_since.get_or_insert(now);
        let elapsed = now.saturating_duration_since(since);
        if !self.notified_cut_off && elapsed >= NETWORK_CHANGE_NOTIFY_AT {
            self.notified_cut_off = true;
            let _ = tokio::time::timeout(IO_TIMEOUT, endpoint.notify_network_change()).await;
        }
        if self.state.invitation.is_some() {
            self.cut_off_since = Some(now);
            return;
        }
        if has_recent_activity || elapsed < self.cut_off_wait {
            return;
        }
        tracing::info!(
            waited_s = self.cut_off_wait.as_secs(),
            "phone access is cut off from every relay; restarting it"
        );
        self.reopen_for_cut_off(&endpoint).await;
    }

    async fn reopen_for_cut_off(&mut self, endpoint: &Arc<dyn RemoteEndpoint>) {
        self.cut_off_since = None;
        self.notified_cut_off = false;
        self.partial_cut_off_since = None;
        self.notified_partial = false;
        self.cut_off_wait = (self.cut_off_wait * 2).min(MAX_CUT_OFF_RESTART);
        // Keep the address phones saved, as after sleep, so they reconnect by themselves.
        self.preserve_address = Some(Self::current_address(endpoint.as_ref()));
        self.disable().await;
        self.retry_delay = FIRST_RETRY;
        self.retry_at = Some(Instant::now());
        self.retry().await;
    }

    /// Where a phone can reach this computer right now, bounded like a pairing code.
    fn current_address(endpoint: &dyn RemoteEndpoint) -> PeerAddress {
        let mut address = endpoint.address();
        PairingTicket::fit_addresses(&mut address.addrs);
        address
    }

    /// When every connection place is taken, hang up on the longest-connected
    /// unpaired phone first; if all remaining places are idle paired connections,
    /// evict the oldest idle non-controller connection so a paired phone can get in.
    fn make_room(&mut self) {
        if self.tasks.len() < MAX_CONNECTIONS {
            return;
        }
        let phones = self.policy.phones();
        let oldest_unpaired = self
            .connections
            .iter()
            .find(|(_, connection)| {
                let peer = connection.peer();
                !phones.iter().any(|phone| phone.device == peer)
            })
            .map(|(_, connection)| connection.clone());
        if let Some(connection) = oldest_unpaired {
            // Its worker sees the closed connection and gives the place back.
            connection.close();
            return;
        }
        let controller_id = self.controller.as_ref().map(|owner| owner.connection);
        let oldest_non_controller = self
            .connections
            .iter()
            .filter(|(id, _)| Some(**id) != controller_id)
            .min_by_key(|(id, _)| (self.last_activity.get(id).copied(), **id))
            .map(|(_, connection)| connection.clone());
        if let Some(connection) = oldest_non_controller {
            connection.close();
        }
    }

    fn record_connection(
        &mut self,
        generation: DeviceId,
        id: u64,
        connection: Arc<dyn RemoteConnection>,
    ) {
        if self.state.generation == Some(generation) && self.live_connections.contains(&id) {
            self.connections.insert(id, connection);
            self.last_activity.insert(id, Instant::now());
        } else {
            connection.close();
        }
    }

    async fn save_computer_name(&mut self, name: &str) -> Result<(), String> {
        let label = sovra_core::remote_control::computer_label(name)
            .map_err(|_| "Choose a shorter name on one line, like Home or Work.".to_owned())?;
        if let Some(error) = &self.storage_error {
            return Err(error.clone());
        }
        let config = self
            .config
            .as_ref()
            .ok_or("Computer names are unavailable in this session.")?;
        crate::private_storage::write_private(&config.directory, storage::NAME_FILE, &label)
            .await
            .map_err(|error| format!("Couldn’t save the name. Try again. {error}"))?;
        self.state.computer_name = Some(label.to_owned());
        Ok(())
    }

    async fn command(&mut self, command: RemoteCommand) {
        if let RemoteCommand::NamedPairing(name) | RemoteCommand::SaveComputerName(name) = &command
        {
            self.state.name_error = self.save_computer_name(name).await.err();
            if self.state.name_error.is_some() {
                self.publish().await;
                return;
            }
        }
        let command = match command {
            RemoteCommand::NamedPairing(_) if self.endpoint.is_some() => RemoteCommand::PairAnother,
            other => other,
        };
        match command {
            RemoteCommand::Start | RemoteCommand::NamedPairing(_) => {
                self.retry_at = None;
                self.retry_delay = FIRST_RETRY;
                self.policy.set_keep_on(true);
                if self.endpoint.is_none() {
                    match self.enable().await {
                        Ok(()) => {
                            // On now either way; only the coming-back-after-restart part
                            // is lost, and the person is told so.
                            if let Err(error) = self.save_keep_on().await {
                                self.state.error = Some(format!(
                                    "Phone access is on, but won't come back on its own after a restart: {error}"
                                ));
                            }
                        }
                        Err(error) => {
                            self.state.error = Some(error);
                            self.schedule_retry();
                        }
                    }
                }
                self.publish().await;
            }
            RemoteCommand::Stop => {
                self.retry_at = None;
                self.preserve_address = None;
                self.wake_follow_ups.clear();
                self.policy.set_keep_on(false);
                self.disable().await;
                // A stop that can't be saved would come back at the next launch: say so
                // rather than let the person believe the computer is unreachable.
                self.state.error = self.save_keep_on().await.err().map(|error| {
                    format!("Phone access stopped, but may come back after a restart: {error}")
                });
                self.publish().await;
            }
            RemoteCommand::SaveComputerName(_) => {
                // Refresh only an already visible code. A rename must never start
                // listening, create an invitation or interrupt a paired session.
                if self.state.invitation.is_some() {
                    self.clear_invitation();
                    if let Err(error) = self.invite() {
                        self.state.error = Some(error);
                    }
                }
                self.publish().await;
            }
            RemoteCommand::CancelPairing => {
                self.clear_invitation();
                self.publish().await;
            }
            RemoteCommand::PairAnother => {
                if let Err(error) = self.invite() {
                    self.state.error = Some(error);
                }
                self.publish().await;
            }
            RemoteCommand::Forget { device } => {
                self.disconnect_phone(device).await;
            }
            RemoteCommand::UiReply {
                generation,
                request_id,
                result,
            } => {
                if let Some(pending) = self.pending.remove(&request_id) {
                    if pending.deadline > Instant::now()
                        && self
                            .state
                            .accepts(generation, pending.phone, pending.session)
                        && self
                            .policy
                            .authorize(PROTOCOL_VERSION, pending.phone, &generation.0)
                            .is_ok()
                    {
                        let response = match result {
                            Ok(value) => RemoteResponse::Result { value },
                            Err(error) => RemoteResponse::Error {
                                code: error.code,
                                message: error.message,
                                detail: error.detail,
                            },
                        };
                        let _ = pending.reply.send(response);
                    } else {
                        let _ = pending.reply.send(failure(
                            ErrorCode::OutcomeUnknown,
                            "Request expired or access changed. Inspect before retrying.",
                        ));
                    }
                }
            }
        }
    }

    async fn enable(&mut self) -> Result<(), String> {
        if let Some(error) = &self.storage_error {
            return Err(error.clone());
        }
        let config = self
            .config
            .as_ref()
            .ok_or("Phone control is unavailable in this session.")?;
        let generation = nonce()?;
        // Keep a phone's saved address across this bind attempt; clear it before
        // awaiting so a failed preserved bind lets the next retry pick fresh ports.
        let preserve = self.preserve_address.take();
        let endpoint = tokio::time::timeout(BIND_TIMEOUT, (config.transport)(preserve))
            .await
            .map_err(|_| "Phone connection setup timed out.")??;
        storage::remember_ports(&config.directory, endpoint.as_ref()).await;
        self.policy.enable(generation.0);
        self.state.generation = Some(generation);
        self.state.error = None;
        self.last_network_fingerprint = network_fingerprint(&endpoint).await;
        self.last_network_check = Some(Instant::now());
        self.endpoint = Some(endpoint);
        if self.policy.phones().is_empty()
            && let Err(error) = self.invite()
        {
            self.disable().await;
            return Err(error);
        }
        Ok(())
    }

    /// Sleep can leave the path to phones dead without an error to react to: iroh
    /// cannot see a wake on macOS, because the clock it watches stops. Listen again
    /// on the address a phone already saved. Paired phones stay paired. A stopped
    /// computer stays stopped, and an open pairing code is dropped with the old listener.
    async fn notice_sleep(&mut self) {
        let now = self.clock.monotonic();
        let wall = self.clock.wall();
        let (last, last_wall) = std::mem::replace(&mut self.last_tick, (now, wall));
        let monotonic = now.saturating_duration_since(last);
        let wall_gap = wall.duration_since(last_wall).unwrap_or_default();
        if !slept(monotonic, wall_gap) {
            return;
        }
        if let Some(endpoint) = &self.endpoint {
            self.preserve_address = Some(Self::current_address(endpoint.as_ref()));
        }
        if self.endpoint.is_some() {
            tracing::info!(
                monotonic_ms = u64::try_from(monotonic.as_millis()).unwrap_or(u64::MAX),
                wall_ms = u64::try_from(wall_gap.as_millis()).unwrap_or(u64::MAX),
                "computer woke from sleep; restarting phone access"
            );
            self.disable().await;
        } else if self.retry_at.is_none() {
            return;
        }
        self.retry_delay = FIRST_RETRY;
        self.retry_at = Some(Instant::now());
        self.retry().await;
        let wake_now = Instant::now();
        self.wake_follow_ups = WAKE_FOLLOW_UPS
            .into_iter()
            .map(|delay| wake_now + delay)
            .collect();
    }

    fn invite(&mut self) -> Result<(), String> {
        let endpoint = self
            .endpoint
            .as_ref()
            .ok_or("Start remote control first.")?;
        let secret = InvitationSecret(nonce()?.0);
        let mut address = endpoint.address();
        // A computer with many network cards or containers reports more
        // addresses than a pairing code holds; keep the ones a phone can reach.
        PairingTicket::fit_addresses(&mut address.addrs);
        let ticket = PairingTicket {
            computer_name: self.state.computer_name.clone().unwrap_or_default(),
            version: PROTOCOL_VERSION,
            address,
            secret,
        };
        // Not the "invalid invitation" wording: nothing was scanned yet.
        let link = ticket.encode().map_err(|_| {
            "Couldn't make a pairing code for this computer's network. Check its network connection and try again."
                .to_owned()
        })?;
        let config = self
            .config
            .as_ref()
            .ok_or("Phone control is unavailable.")?;
        let qr = (config.qr)(&link);
        self.policy
            .invite(&ticket.secret, self.now_ms())
            .map_err(|error| error.to_string())?;
        self.state.qr = qr;
        self.state.invitation = Some(ticket);
        self.state.invitation_expires_at =
            Some(Instant::now() + Duration::from_millis(PAIRING_LIFETIME_MS));
        self.state.error = None;
        Ok(())
    }

    async fn disconnect_phone(&mut self, device: DeviceId) {
        if !self
            .policy
            .phones()
            .iter()
            .any(|phone| phone.device == device)
        {
            return;
        }
        let mut candidate = self.policy.clone();
        candidate.forget(device);
        if let Err(error) = self.save(&candidate).await {
            self.retry_at = None;
            self.disable().await;
            self.state.error = Some(format!(
                "Phone could not be disconnected permanently. Access stopped. Retry Disconnect before restarting. {error}"
            ));
        } else {
            self.policy = candidate;
            self.state.error = None;
            // Send the authenticated close before ordinary shutdown can mask it.
            for connection in self.connections.values().filter(|c| c.peer() == device) {
                connection.revoke();
            }
            if self.policy.phones().is_empty() {
                self.retry_at = None;
                self.preserve_address = None;
                self.disable().await;
            } else if self
                .controller
                .as_ref()
                .is_some_and(|owner| owner.phone == device)
            {
                self.clear_controller();
            }
        }
        self.publish().await;
    }

    async fn disable(&mut self) {
        self.policy.disable();
        self.state.generation = None;
        self.clear_invitation();
        self.clear_controller();
        for connection in self.connections.values() {
            connection.close();
        }
        self.connections.clear();
        self.live_connections.clear();
        self.last_activity.clear();
        self.last_network_fingerprint = None;
        self.last_network_check = None;
        self.cut_off_since = None;
        self.notified_cut_off = false;
        self.partial_cut_off_since = None;
        self.notified_partial = false;
        self.tasks.abort_all();
        self.queries.abort_all();
        while self.tasks.join_next().await.is_some() {}
        if let Some(endpoint) = self.endpoint.take() {
            let _ = tokio::time::timeout(IO_TIMEOUT, endpoint.close()).await;
        }
    }

    fn clear_invitation(&mut self) {
        self.policy.cancel_invitation();
        self.state.invitation = None;
        self.state.invitation_expires_at = None;
        self.state.qr.clear();
    }

    fn clear_controller(&mut self) {
        if let Some(workspace) = self
            .controller
            .as_ref()
            .and_then(|owner| owner.workspace.as_ref())
        {
            workspace.close();
        }
        self.controller = None;
        self.state.connected_phone = None;
        self.state.session = None;
        self.pending.clear();
    }

    async fn publish(&mut self) {
        self.state.phones = self.policy.phones().to_vec();
        self.state.coming_back = self.endpoint.is_none() && self.retry_at.is_some();
        let _ = self
            .events
            .send(Event::RemoteControl(Box::new(RemoteEvent::State(
                self.state.clone(),
            ))))
            .await;
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    async fn save(&self, candidate: &RemoteAccess) -> Result<(), String> {
        if let Some(error) = &self.storage_error {
            return Err(error.clone());
        }
        let config = self
            .config
            .as_ref()
            .ok_or("Phone control is unavailable.")?;
        let phones_bytes = serde_json::to_vec(&candidate.phones())
            .map_err(|_| "Could not encode paired phones.".to_owned())?;
        crate::private_storage::write_private_vault(
            &config.directory,
            "phones.json",
            crate::vault::DOMAIN_REMOTE_CONTROL,
            &self.data.vault,
            phones_bytes,
        )
        .await?;
        crate::private_storage::write_private(
            &config.directory,
            storage::KEEP_ON_FILE,
            &candidate.keep_on(),
        )
        .await
    }

    /// Start and Stop change only whether access comes back at launch. The phone list
    /// is not rewritten, so a damaged list fails pairing and forgetting, not these.
    async fn save_keep_on(&self) -> Result<(), String> {
        if let Some(error) = &self.storage_error {
            return Err(error.clone());
        }
        let config = self
            .config
            .as_ref()
            .ok_or("Phone control is unavailable.")?;
        crate::private_storage::write_private(
            &config.directory,
            storage::KEEP_ON_FILE,
            &self.policy.keep_on(),
        )
        .await
    }

    async fn expire(&mut self) {
        let now = Instant::now();
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, pending)| pending.deadline <= now || pending.reply.is_closed())
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            if let Some(pending) = self.pending.remove(&id) {
                let _ = pending.reply.send(failure(
                    ErrorCode::OutcomeUnknown,
                    "The request expired. Inspect before retrying.",
                ));
            }
        }
        if self
            .state
            .invitation_expires_at
            .is_some_and(|expiry| expiry <= now)
        {
            self.clear_invitation();
            self.publish().await;
        }
    }

    async fn incoming(
        &mut self,
        id: u64,
        peer: DeviceId,
        request: RemoteRequest,
        reply: oneshot::Sender<RemoteResponse>,
    ) {
        if reply.is_closed() {
            return;
        }
        if request.version != PROTOCOL_VERSION {
            let _ = reply.send(failure(
                ErrorCode::UnsupportedVersion,
                "Update Sovra and the phone app to compatible versions.",
            ));
            return;
        }
        if self.workspace_blocked() && !matches!(request.operation, RemoteOperation::Disconnect {})
        {
            let _ = reply.send(failure(
                ErrorCode::Disabled,
                "Sovra is locked on this computer.",
            ));
            return;
        }
        let response = match &request.operation {
            RemoteOperation::Pair { secret, name } => {
                let mut candidate = self.policy.clone();
                match candidate.pair(request.version, peer, name, secret, self.now_ms()) {
                    Err(error) => access_failure(error),
                    Ok(()) => {
                        if let Err(error) = self.save(&candidate).await {
                            failure(ErrorCode::StorageUnavailable, &error)
                        } else {
                            self.policy = candidate;
                            self.clear_invitation();
                            self.publish().await;
                            RemoteResponse::Paired {}
                        }
                    }
                }
            }
            RemoteOperation::Disconnect {} => {
                if self
                    .policy
                    .phones()
                    .iter()
                    .any(|phone| phone.device == peer)
                {
                    self.disconnect_phone(peer).await;
                    return;
                }
                access_failure(AccessError::NotPaired)
            }
            RemoteOperation::Hello {} => self.hello(id, peer).await,
            RemoteOperation::Control { .. } => {
                self.control(id, peer, &request, reply).await;
                return;
            }
            RemoteOperation::Data { .. } => {
                self.data(id, peer, &request, reply);
                return;
            }
            RemoteOperation::Agent { .. } => {
                self.agent(id, peer, &request, reply);
                return;
            }
            RemoteOperation::Workspace { .. } => {
                self.workspace(id, peer, &request, reply);
                return;
            }
            RemoteOperation::Workflow { .. } => {
                self.workflow(id, peer, &request, reply);
                return;
            }
            RemoteOperation::Research { .. } => {
                self.research(id, peer, &request, reply);
                return;
            }
        };
        let _ = reply.send(response);
    }

    /// One thing for one coding agent: the same phone, session and sequence checks as
    /// a control, then handed to the Code runtime, whose own rules still apply. The
    /// reply says it was taken; what came of it shows in the next `agents` read. A
    /// folder the phone chose is checked, or made, first.
    fn agent(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
        reply: oneshot::Sender<RemoteResponse>,
    ) {
        let (command, folder, commands) = match self.agent_command(id, peer, envelope) {
            Ok(ready) => ready,
            Err(refused) => {
                let _ = reply.send(*refused);
                return;
            }
        };
        let events = self.events.clone();
        let hand_over = move || {
            use sovra_core::code::{CodeCommand, CodeEvent};
            // The window hears first that a phone asked: a session opened there comes
            // in front, and work asked for there brings up no page by itself.
            let told = match &command {
                CodeCommand::Seen { .. } => None,
                CodeCommand::Resume { session_id } => Some(CodeEvent::OpenedByPhone {
                    session_id: session_id.clone(),
                }),
                _ => Some(CodeEvent::AskedByPhone),
            };
            if let Some(event) = told {
                let _ = events.try_send(Event::Code(event));
            }
            if commands.try_send(command).is_err() {
                return failure(ErrorCode::StorageUnavailable, "Sovra is closing.");
            }
            RemoteResponse::Result {
                value: serde_json::json!({ "accepted": true }),
            }
        };
        let Some((folder, new_folder)) = folder else {
            let _ = reply.send(hand_over());
            return;
        };
        if self.queries.len() >= MAX_QUERIES {
            let _ = reply.send(failure(
                ErrorCode::Busy,
                "Sovra is busy reading. Ask again shortly.",
            ));
            return;
        }
        self.queries.spawn(async move {
            let response = match tokio::time::timeout(
                DATA_TIMEOUT,
                folders::prepare(folder, new_folder),
            )
            .await
            {
                Ok(Ok(())) => hand_over(),
                Ok(Err(message)) => failure(ErrorCode::InvalidRequest, &message),
                Err(_) => failure(
                    ErrorCode::OutcomeUnknown,
                    "That folder is taking too long to answer. Look again before retrying.",
                ),
            };
            let _ = reply.send(response);
        });
    }

    fn agent_command(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
    ) -> Result<AgentRequest, Box<RemoteResponse>> {
        let RemoteOperation::Agent { generation, .. } = &envelope.operation else {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "Not a coding session request.",
            ));
        };
        self.policy
            .authorize(envelope.version, peer, &generation.0)
            .map_err(|error| Box::new(access_failure(error)))?;
        let owner = self
            .controller
            .as_mut()
            .filter(|owner| owner.connection == id && owner.phone == peer)
            .ok_or_else(|| {
                refusal(
                    ErrorCode::StaleSession,
                    "Connect with Hello before opening a coding session.",
                )
            })?;
        let request = owner
            .guard
            .admit_agent(envelope)
            .map_err(|code| refusal(code, "Refresh the sessions list, then retry."))?;
        if self.state.invitation.is_some() {
            return Err(refusal(
                ErrorCode::Busy,
                "Wait for phone pairing to finish.",
            ));
        }
        let (board, commands) = self.data.agents.as_ref().ok_or_else(|| {
            refusal(
                ErrorCode::StorageUnavailable,
                "Coding sessions are unavailable on this connection.",
            )
        })?;
        let command = request
            .command(&board.borrow())
            .map_err(|message| refusal(ErrorCode::StaleObservation, message))?;
        let folder = request
            .folder()
            .map(|(folder, name)| (folder.to_owned(), name.map(str::to_owned)));
        Ok((command, folder, commands.clone()))
    }

    fn workspace(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
        reply: oneshot::Sender<RemoteResponse>,
    ) {
        let RemoteOperation::Workspace { generation, .. } = &envelope.operation else {
            return;
        };
        if let Err(error) = self.policy.authorize(envelope.version, peer, &generation.0) {
            let _ = reply.send(access_failure(error));
            return;
        }
        let Some(owner) = self
            .controller
            .as_mut()
            .filter(|owner| owner.connection == id && owner.phone == peer)
        else {
            let _ = reply.send(failure(
                ErrorCode::StaleSession,
                "Reconnect before opening a workspace.",
            ));
            return;
        };
        let request = match owner.guard.admit_workspace(envelope) {
            Ok(request) => request.clone(),
            Err(code) => {
                let _ = reply.send(failure(
                    code,
                    "Inspect the workspace before sending another action.",
                ));
                return;
            }
        };
        if self.state.invitation.is_some() || self.queries.len() >= MAX_QUERIES {
            let _ = reply.send(failure(
                ErrorCode::Busy,
                "Phone workspaces pause while pairing or while Sovra is busy.",
            ));
            return;
        }
        let Some(workspace) = owner.workspace.clone() else {
            let _ = reply.send(failure(
                ErrorCode::StorageUnavailable,
                "Plugin workspaces are unavailable in this session.",
            ));
            return;
        };
        self.queries.spawn(async move {
            let response = match tokio::time::timeout(WORKSPACE_TIMEOUT, workspace.call(request)).await {
                Ok(Ok(value)) => RemoteResponse::Result { value },
                Ok(Err((code, message))) => failure(code, &message),
                Err(_) => {
                    workspace.close();
                    failure(ErrorCode::OutcomeUnknown, "This workspace action did not finish. Reconnect and reopen before changing anything; your draft is still on the phone.")
                }
            };
            let _ = reply.send(response);
        });
    }

    /// A record read: the same phone, session and sequence checks as a control, then
    /// answered from this computer's records on an owned task, never through the window.
    /// Reads carry on while a new phone is being paired; nothing on screen is involved.
    fn data(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
        reply: oneshot::Sender<RemoteResponse>,
    ) {
        let RemoteOperation::Data { generation, .. } = &envelope.operation else {
            return;
        };
        if let Err(error) = self.policy.authorize(envelope.version, peer, &generation.0) {
            let _ = reply.send(access_failure(error));
            return;
        }
        let Some(owner) = self
            .controller
            .as_mut()
            .filter(|owner| owner.connection == id && owner.phone == peer)
        else {
            let _ = reply.send(failure(
                ErrorCode::StaleSession,
                "Connect with Hello before reading from Sovra.",
            ));
            return;
        };
        let query = match owner.guard.admit_data(envelope) {
            Ok(query) => query.clone(),
            Err(code) => {
                let _ = reply.send(failure(code, "Refresh the connection before asking again."));
                return;
            }
        };
        if self.queries.len() >= MAX_QUERIES {
            let _ = reply.send(failure(
                ErrorCode::Busy,
                "Sovra is busy reading. Ask again shortly.",
            ));
            return;
        }
        let sources = self.data.clone();
        // A change goes on by itself when its answer comes too late.
        let too_late = if matches!(query, DataQuery::KnowledgeChange { .. }) {
            knowledge::CHANGE_UNKNOWN
        } else if matches!(query, DataQuery::ConnectionChange { .. }) {
            connections::CHANGE_UNKNOWN
        } else {
            "Reading took too long. Ask again."
        };
        self.queries.spawn(async move {
            let response = match tokio::time::timeout(DATA_TIMEOUT, sources.answer(query)).await {
                Ok(response) => response,
                Err(_) => failure(ErrorCode::OutcomeUnknown, too_late),
            };
            let _ = reply.send(response);
        });
    }

    async fn hello(&mut self, id: u64, peer: DeviceId) -> RemoteResponse {
        let (Some(generation), Some(endpoint)) = (self.state.generation, self.endpoint.clone())
        else {
            return self.generation_stopped_failure(true);
        };
        if let Err(error) = self.policy.authorize(PROTOCOL_VERSION, peer, &generation.0) {
            return access_failure(error);
        }
        if let Some(owner) = &self.controller
            && owner.phone != peer
        {
            return failure(ErrorCode::Busy, "Another phone is controlling Sovra.");
        }
        // Close every other open connection from this phone (e.g. parallel multi-relay
        // dials that won't be used) so slots are reclaimed immediately.
        let duplicates: Vec<Arc<dyn RemoteConnection>> = self
            .connections
            .iter()
            .filter(|(conn_id, conn)| **conn_id != id && conn.peer() == peer)
            .map(|(_, conn)| conn.clone())
            .collect();
        for previous in duplicates {
            previous.close();
        }
        let session = match nonce() {
            Ok(session) => session,
            Err(error) => return failure(ErrorCode::StorageUnavailable, &error),
        };
        self.clear_controller();
        self.controller = Some(Controller {
            connection: id,
            phone: peer,
            session,
            guard: SessionGuard::new(generation, session),
            workspace: self
                .data
                .workspaces
                .as_ref()
                .map(crate::plugins::workspace::WorkspaceHost::phone),
        });
        self.state.connected_phone = Some(peer);
        self.state.session = Some(session);
        self.publish().await;
        RemoteResponse::Ready {
            computer_name: self.state.computer_name.clone(),
            version: PROTOCOL_VERSION,
            generation,
            session,
            max_request_bytes: MAX_REQUEST_BYTES,
            max_response_bytes: MAX_RESPONSE_BYTES,
            address: Self::current_address(endpoint.as_ref()),
            features: {
                let mut features: Vec<String> = self
                    .data
                    .workflows
                    .iter()
                    .map(|_| WORKFLOWS_FEATURE.to_owned())
                    .collect();
                if self.data.research.is_some() {
                    features.push(sovra_core::remote_control::RESEARCH_FEATURE.to_owned());
                }
                features
            },
        }
    }

    /// Deep research plan review controls from a paired phone (pause countdown,
    /// start with custom team/helpers, regenerate plan, cancel).
    fn research(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
        reply: oneshot::Sender<RemoteResponse>,
    ) {
        let RemoteOperation::Research { generation, .. } = &envelope.operation else {
            let _ = reply.send(failure(
                ErrorCode::InvalidRequest,
                "Not a deep-research request.",
            ));
            return;
        };
        if let Err(error) = self.policy.authorize(envelope.version, peer, &generation.0) {
            let _ = reply.send(access_failure(error));
            return;
        }
        let Some(owner) = self
            .controller
            .as_mut()
            .filter(|owner| owner.connection == id && owner.phone == peer)
        else {
            let _ = reply.send(failure(
                ErrorCode::StaleSession,
                "Connect with Hello before updating deep research.",
            ));
            return;
        };
        let request = match owner.guard.admit_research(envelope) {
            Ok(request) => request.clone(),
            Err(code) => {
                let _ = reply.send(failure(code, "Refresh the chat, then try again."));
                return;
            }
        };
        let Some(commands) = self.data.research.clone() else {
            let _ = reply.send(failure(
                ErrorCode::StorageUnavailable,
                "Deep research controls are unavailable on this connection.",
            ));
            return;
        };
        let command = sovra_core::Command::Research(request.into_command());
        let response = match commands.try_send(command) {
            Ok(()) => RemoteResponse::Result {
                value: serde_json::json!({ "accepted": true }),
            },
            Err(_) => failure(
                ErrorCode::Busy,
                "The computer is busy. Try again in a moment.",
            ),
        };
        let _ = reply.send(response);
    }

    /// Something a phone does with workflows: the same phone, session and sequence
    /// checks as a control, then handed to the workflows' own service, which does each
    /// press once. It needs no window, but it waits while a new phone is being paired.
    fn workflow(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
        reply: oneshot::Sender<RemoteResponse>,
    ) {
        let (workflows, name, press, asked) = match self.admit_workflow(id, peer, envelope) {
            Ok(admitted) => admitted,
            Err(refused) => {
                let _ = reply.send(*refused);
                return;
            }
        };
        self.queries.spawn(async move {
            let _ = reply.send(workflows.act(peer, name, press, asked).await);
        });
    }

    fn admit_workflow(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
    ) -> Result<WorkflowRequest, Box<RemoteResponse>> {
        let RemoteOperation::Workflow { generation, .. } = &envelope.operation else {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "Not a request about workflows.",
            ));
        };
        self.policy
            .authorize(envelope.version, peer, &generation.0)
            .map_err(|error| Box::new(access_failure(error)))?;
        let owner = self
            .controller
            .as_mut()
            .filter(|owner| owner.connection == id && owner.phone == peer)
            .ok_or_else(|| {
                refusal(
                    ErrorCode::StaleSession,
                    "Connect with Hello before opening a workflow.",
                )
            })?;
        let (press, asked) = owner
            .guard
            .admit_workflow(envelope)
            .map_err(|code| refusal(code, "Refresh your workflows, then retry."))?;
        if self.state.invitation.is_some() || self.queries.len() >= MAX_QUERIES {
            return Err(refusal(
                ErrorCode::Busy,
                "Sovra is busy. Nothing was done. Try again shortly.",
            ));
        }
        let workflows = self.data.workflows.clone().ok_or_else(|| {
            refusal(
                ErrorCode::StorageUnavailable,
                "Workflows are unavailable on this connection.",
            )
        })?;
        // The name the person gave this phone, never one it claims.
        let name = self
            .policy
            .phones()
            .iter()
            .find(|phone| phone.device == peer)
            .map(|phone| phone.name.clone())
            .unwrap_or_default();
        Ok((workflows, name, press.clone(), asked.clone()))
    }

    async fn control(
        &mut self,
        id: u64,
        peer: DeviceId,
        envelope: &RemoteRequest,
        reply: oneshot::Sender<RemoteResponse>,
    ) {
        let RemoteOperation::Control {
            generation,
            revision,
            ..
        } = &envelope.operation
        else {
            return;
        };
        if let Err(error) = self.policy.authorize(envelope.version, peer, &generation.0) {
            let _ = reply.send(access_failure(error));
            return;
        }
        let Some(owner) = self
            .controller
            .as_mut()
            .filter(|owner| owner.connection == id && owner.phone == peer)
        else {
            let _ = reply.send(failure(
                ErrorCode::StaleSession,
                "Connect with Hello before controlling Sovra.",
            ));
            return;
        };
        let request = match owner.guard.admit(envelope) {
            Ok(request) => request.clone(),
            Err(code) => {
                let _ = reply.send(failure(
                    code,
                    "Refresh the connection and inspect before retrying.",
                ));
                return;
            }
        };
        if self.state.invitation.is_some() {
            let _ = reply.send(failure(
                ErrorCode::Busy,
                "Phone control pauses while a new phone is being paired.",
            ));
            return;
        }
        if self.pending.len() >= 8 {
            let _ = reply.send(failure(
                ErrorCode::Busy,
                "Sovra is busy. Inspect again shortly.",
            ));
            return;
        }
        let Some(request_id) = self.request_id.checked_add(1) else {
            let _ = reply.send(failure(ErrorCode::StaleSession, "Restart remote control."));
            return;
        };
        self.request_id = request_id;
        let deadline = Instant::now() + UI_TIMEOUT;
        self.pending.insert(
            request_id,
            Pending {
                phone: peer,
                session: owner.session,
                deadline,
                reply,
            },
        );
        let _ = self
            .events
            .send(Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
                generation: *generation,
                phone: peer,
                session: owner.session,
                request_id,
                revision: revision.clone(),
                request,
                deadline,
            })))
            .await;
    }
}

// Listing OS network interfaces is a synchronous system call. Keep it off
// the runtime workers that deliver phone requests and handle disconnects.
async fn network_fingerprint(endpoint: &Arc<dyn RemoteEndpoint>) -> Option<u64> {
    let endpoint = Arc::clone(endpoint);
    tokio::task::spawn_blocking(move || endpoint.network_fingerprint())
        .await
        .ok()
        .flatten()
}

async fn accept(
    endpoint: Option<&Arc<dyn RemoteEndpoint>>,
) -> Result<Box<dyn sovra_core::remote_control::RemoteHandshake>, sovra_core::group::TransportError>
{
    match endpoint {
        Some(endpoint) => endpoint.accept().await,
        None => std::future::pending().await,
    }
}

/// [`failure`] as a small error, for checks that stop at the first one.
fn refusal(code: ErrorCode, message: &str) -> Box<RemoteResponse> {
    Box::new(failure(code, message))
}

pub(super) fn failure(code: ErrorCode, message: &str) -> RemoteResponse {
    RemoteResponse::Error {
        code,
        message: message.into(),
        detail: None,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "centralized handler receives the optional runtime adapters directly"
)]
pub(crate) async fn answer_media_query(
    source_kind: &str,
    scope_id: Option<&str>,
    id: &str,
    version_ms: Option<i64>,
    offset: usize,
    thumbnail: bool,
    meetings: Option<&crate::projects::Meetings>,
    artifacts: Option<&crate::artifacts::ArtifactRuntime>,
    memory: Option<&Arc<dyn MemoryStore>>,
    files: Option<&Arc<dyn sovra_core::files::FileStore>>,
    live_attachments: Option<&crate::chat_media::LiveChatAttachments>,
    playback: Option<&Arc<dyn sovra_core::media_playback::AudioPlaybackDevice>>,
) -> Result<serde_json::Value, (ErrorCode, String)> {
    use base64::Engine as _;
    use sovra_core::artifacts::ArtifactKind;
    use sovra_core::chat_media::ChatMediaKind;
    use sovra_core::projects::{RecordingSource, SavedRecording, SourceKind};
    use sovra_core::remote_control::data::MEDIA_CHUNK_BYTES;
    use sovra_core::remote_control::data::library as phone_library;

    let response = |file_name: String,
                    mime: String,
                    media_kind: ChatMediaKind,
                    total_bytes: u64,
                    duration_ms: Option<u64>,
                    bytes: Vec<u8>,
                    next: Option<usize>| {
        let mut obj = serde_json::json!({
            "source_kind": source_kind,
            "id": id,
            "file_name": file_name,
            "mime": mime,
            "media_kind": media_kind.as_wire(),
            "total_bytes": total_bytes,
            "offset": offset,
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
            "next": next,
        });
        if let Some(ms) = duration_ms {
            obj["duration_ms"] = serde_json::json!(ms);
        }
        obj
    };

    match source_kind {
        "recording" => {
            let project_id = scope_id.ok_or_else(|| {
                (
                    ErrorCode::InvalidRequest,
                    "A project is required to read this recording.".to_owned(),
                )
            })?;
            let meetings = meetings.ok_or_else(|| {
                (
                    ErrorCode::StorageUnavailable,
                    "Recordings are unavailable on this computer.".to_owned(),
                )
            })?;
            let book = meetings
                .book()
                .await
                .map_err(|e| (ErrorCode::StorageUnavailable, e))?;
            if !book
                .get(project_id)
                .is_some_and(sovra_core::projects::Project::is_active)
            {
                return Err((
                    ErrorCode::InvalidRequest,
                    "This project is no longer available.".to_owned(),
                ));
            }
            let (rec_source, recorded_at) = SavedRecording::parse_name(id).ok_or_else(|| {
                (
                    ErrorCode::InvalidRequest,
                    "This recording reference is invalid.".to_owned(),
                )
            })?;
            if let Some(expected) = version_ms
                && expected != recorded_at.0
            {
                return Err((
                    ErrorCode::StaleObservation,
                    "This recording changed. Refresh and try again.".to_owned(),
                ));
            }
            let meetings_bg = meetings.clone();
            let pid = project_id.to_owned();
            let name = id.to_owned();
            let playback_bg = playback.cloned();
            let (total_bytes, duration_ms, bytes, next) = tokio::task::spawn_blocking(move || {
                let (mut file, src, total_len, path) = meetings_bg.open_recording(&pid, &name)?;
                let duration = (src != RecordingSource::Screen)
                    .then(|| {
                        crate::chat_media::wav_duration_ms(playback_bg.as_ref(), &path, &mut file)
                    })
                    .flatten();
                let (chunk, next) = crate::chat_media::read_file_chunk(
                    &mut file,
                    total_len,
                    offset,
                    MEDIA_CHUNK_BYTES,
                )?;
                Ok::<_, String>((total_len, duration, chunk, next))
            })
            .await
            .map_err(|_| {
                (
                    ErrorCode::StorageUnavailable,
                    "Could not read this recording.".to_owned(),
                )
            })?
            .map_err(|e| (ErrorCode::InvalidRequest, e))?;
            // Re-check project is still active after reading bytes.
            if !meetings
                .book()
                .await
                .map_err(|e| (ErrorCode::StorageUnavailable, e))?
                .get(project_id)
                .is_some_and(sovra_core::projects::Project::is_active)
            {
                return Err((
                    ErrorCode::StaleObservation,
                    "This project changed. Refresh and try again.".to_owned(),
                ));
            }
            Ok(response(
                id.to_owned(),
                rec_source.mime_type().to_owned(),
                rec_source.media_kind(),
                total_bytes,
                duration_ms,
                bytes,
                next,
            ))
        }
        "artifact" => {
            let artifacts = artifacts.ok_or_else(|| {
                (
                    ErrorCode::StorageUnavailable,
                    "Artifacts are unavailable on this computer.".to_owned(),
                )
            })?;
            let item = artifacts.get(id).await.ok_or_else(|| {
                (
                    ErrorCode::InvalidRequest,
                    "This artifact is no longer available.".to_owned(),
                )
            })?;
            if let Some(expected) = version_ms
                && expected != item.updated_at.0
            {
                return Err((
                    ErrorCode::StaleObservation,
                    "This artifact changed. Refresh and try again.".to_owned(),
                ));
            }
            if let Some(meetings) = meetings {
                let book = meetings
                    .book()
                    .await
                    .map_err(|e| (ErrorCode::StorageUnavailable, e))?;
                if !crate::chat_media::may_read_artifact_for_scope(&book, scope_id, &item) {
                    return Err((
                        ErrorCode::InvalidRequest,
                        "This artifact is not available in this scope.".to_owned(),
                    ));
                }
            }
            let (file_name, mime, media_kind, payload) =
                if let Some(png) = crate::chat_media::decode_preview_png(&item) {
                    (
                        "preview.png".to_owned(),
                        "image/png".to_owned(),
                        ChatMediaKind::Image,
                        png,
                    )
                } else {
                    match item.kind {
                        ArtifactKind::Screen => (
                            "screen.md".to_owned(),
                            "text/markdown".to_owned(),
                            ChatMediaKind::Screen,
                            sovra_core::screens::summary_of(&item.content).into_bytes(),
                        ),
                        ArtifactKind::Table => (
                            item.file_name(),
                            "text/csv".to_owned(),
                            ChatMediaKind::Table,
                            item.export_text().into_bytes(),
                        ),
                        _ => (
                            item.file_name(),
                            item.kind.info().mime.to_owned(),
                            ChatMediaKind::from_artifact_kind(item.kind),
                            item.content.into_bytes(),
                        ),
                    }
                };
            if offset > payload.len() {
                return Err((
                    ErrorCode::InvalidRequest,
                    "Requested offset is out of range.".to_owned(),
                ));
            }
            let end = offset.saturating_add(MEDIA_CHUNK_BYTES).min(payload.len());
            let next = (end < payload.len()).then_some(end);
            Ok(response(
                file_name,
                mime,
                media_kind,
                payload.len() as u64,
                None,
                payload[offset..end].to_vec(),
                next,
            ))
        }
        "project_source" => {
            let project_id = scope_id.ok_or_else(|| {
                (
                    ErrorCode::InvalidRequest,
                    "A project is required to read this file.".to_owned(),
                )
            })?;
            let meetings = meetings.ok_or_else(|| {
                (
                    ErrorCode::StorageUnavailable,
                    "Projects are unavailable on this computer.".to_owned(),
                )
            })?;
            let book = meetings
                .book()
                .await
                .map_err(|e| (ErrorCode::StorageUnavailable, e))?;
            let project = book
                .get(project_id)
                .filter(|p| p.is_active())
                .ok_or_else(|| {
                    (
                        ErrorCode::StaleObservation,
                        "This project is no longer available.".to_owned(),
                    )
                })?;
            if version_ms != Some(project.updated_at.0) {
                return Err((
                    ErrorCode::StaleObservation,
                    "This project changed. Refresh and try again.".to_owned(),
                ));
            }
            let (_, source) = project
                .sources
                .iter()
                .enumerate()
                .find(|(i, s)| s.on && phone_library::source_id(project.revision, *i) == id)
                .ok_or_else(|| {
                    (
                        ErrorCode::StaleObservation,
                        "This project source is no longer available.".to_owned(),
                    )
                })?;
            let result = match source.kind {
                SourceKind::Note => {
                    let text = meetings
                        .note_text(project, source)
                        .await
                        .map_err(|e| (ErrorCode::StorageUnavailable, e))?;
                    let bytes = text.into_bytes();
                    if offset > bytes.len() {
                        return Err((
                            ErrorCode::InvalidRequest,
                            "Requested offset is out of range.".to_owned(),
                        ));
                    }
                    let end = offset.saturating_add(MEDIA_CHUNK_BYTES).min(bytes.len());
                    let next = (end < bytes.len()).then_some(end);
                    let label = source.label();
                    let file_name = if std::path::Path::new(&label)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                    {
                        label
                    } else {
                        format!("{label}.md")
                    };
                    (
                        file_name,
                        "text/markdown".to_owned(),
                        ChatMediaKind::Document,
                        bytes.len() as u64,
                        None,
                        bytes[offset..end].to_vec(),
                        next,
                    )
                }
                SourceKind::File => {
                    let path = source.path.clone();
                    let file_name = source.label();
                    let name_bg = file_name.clone();
                    let playback_bg = playback.cloned();
                    tokio::task::spawn_blocking(move || {
                        let (mut file, total_len) = crate::chat_media::open_regular_nofollow(
                            &path,
                            crate::chat_media::MAX_PROJECT_SOURCE_BYTES,
                        )?;
                        let prefix = crate::chat_media::sniff_prefix(&mut file, 512);
                        let mime = crate::chat_media::verify_mime(&name_bg, &prefix);
                        let media_kind = ChatMediaKind::from_mime_and_name(&mime, &name_bg);
                        let duration = (mime == "audio/wav")
                            .then(|| {
                                crate::chat_media::wav_duration_ms(
                                    playback_bg.as_ref(),
                                    &path,
                                    &mut file,
                                )
                            })
                            .flatten();
                        let (chunk, next) = crate::chat_media::read_file_chunk(
                            &mut file,
                            total_len,
                            offset,
                            MEDIA_CHUNK_BYTES,
                        )?;
                        Ok::<_, String>((
                            name_bg, mime, media_kind, total_len, duration, chunk, next,
                        ))
                    })
                    .await
                    .map_err(|_| {
                        (
                            ErrorCode::StorageUnavailable,
                            "Could not read this project file.".to_owned(),
                        )
                    })?
                    .map_err(|e| (ErrorCode::InvalidRequest, e))?
                }
                SourceKind::Folder => {
                    return Err((
                        ErrorCode::InvalidRequest,
                        "Folders cannot be downloaded as a single file.".to_owned(),
                    ));
                }
            };
            // Re-check project and source are still active/enabled after reading.
            let latest = meetings
                .book()
                .await
                .map_err(|e| (ErrorCode::StorageUnavailable, e))?;
            let still_ok = latest.get(project_id).is_some_and(|p| {
                p.is_active()
                    && p.updated_at.0 == project.updated_at.0
                    && p.sources
                        .iter()
                        .enumerate()
                        .any(|(i, s)| s.on && phone_library::source_id(p.revision, i) == id)
            });
            if !still_ok {
                return Err((
                    ErrorCode::StaleObservation,
                    "This project changed. Refresh and try again.".to_owned(),
                ));
            }
            let (file_name, mime, media_kind, total_bytes, duration_ms, bytes, next) = result;
            Ok(response(
                file_name,
                mime,
                media_kind,
                total_bytes,
                duration_ms,
                bytes,
                next,
            ))
        }
        "attachment" => {
            let chat = scope_id.ok_or_else(|| {
                (
                    ErrorCode::InvalidRequest,
                    "A chat is required to read this attachment.".to_owned(),
                )
            })?;
            let resolved =
                crate::chat_media::resolve_chat_attachment(chat, id, memory, live_attachments)
                    .await
                    .map_err(|msg| {
                        let code = if msg.starts_with("Could not") {
                            ErrorCode::StorageUnavailable
                        } else {
                            ErrorCode::InvalidRequest
                        };
                        (code, msg)
                    })?;
            if thumbnail {
                let thumb = match &resolved {
                    crate::chat_media::ResolvedChatAttachment::Attachment(file)
                        if !file.thumbnail.is_empty() =>
                    {
                        file.thumbnail.clone()
                    }
                    _ => {
                        let store = files
                            .ok_or_else(|| {
                                (
                                    ErrorCode::StorageUnavailable,
                                    "Attachment storage is unavailable.".to_owned(),
                                )
                            })?
                            .clone();
                        let key = id.to_owned();
                        tokio::task::spawn_blocking(move || store.load(&key))
                            .await
                            .map_err(|_| {
                                (
                                    ErrorCode::StorageUnavailable,
                                    "The preview could not be read.".to_owned(),
                                )
                            })?
                            .map_err(|e| (ErrorCode::InvalidRequest, e.to_string()))?
                            .attachment
                            .thumbnail
                    }
                };
                if thumb.is_empty() || thumb.len() > 256 * 1024 || offset > thumb.len() {
                    return Err((
                        ErrorCode::InvalidRequest,
                        "This preview is unavailable.".to_owned(),
                    ));
                }
                let end = offset.saturating_add(MEDIA_CHUNK_BYTES).min(thumb.len());
                let next = (end < thumb.len()).then_some(end);
                return Ok(response(
                    "preview.png".to_owned(),
                    "image/png".to_owned(),
                    ChatMediaKind::Image,
                    thumb.len() as u64,
                    None,
                    thumb[offset..end].to_vec(),
                    next,
                ));
            }
            let store = files
                .ok_or_else(|| {
                    (
                        ErrorCode::StorageUnavailable,
                        "Attachment storage is unavailable.".to_owned(),
                    )
                })?
                .clone();
            let key = id.to_owned();
            let (mime, declared_size) = match &resolved {
                crate::chat_media::ResolvedChatAttachment::Attachment(file) => {
                    (file.mime_type.clone(), file.size_bytes)
                }
                crate::chat_media::ResolvedChatAttachment::MediaWidget(item) => {
                    (item.mime_type.clone(), item.size_bytes.unwrap_or(0))
                }
            };
            let (name, bytes, more) = tokio::task::spawn_blocking(move || {
                let mut collected = Vec::new();
                let mut file_name = String::new();
                let mut cursor = offset;
                let mut has_more = false;
                while collected.len() < MEDIA_CHUNK_BYTES {
                    let (name, chunk, more) = store
                        .attachment_chunk(&key, cursor)
                        .map_err(|e| e.to_string())?;
                    if file_name.is_empty() {
                        file_name = name;
                    }
                    let chunk_len = chunk.len();
                    collected.extend_from_slice(&chunk);
                    cursor = cursor.saturating_add(chunk_len);
                    has_more = more;
                    if !more || chunk_len == 0 {
                        break;
                    }
                }
                Ok::<_, String>((file_name, collected, has_more))
            })
            .await
            .map_err(|_| {
                (
                    ErrorCode::StorageUnavailable,
                    "The file could not be read.".to_owned(),
                )
            })?
            .map_err(|e| (ErrorCode::InvalidRequest, e))?;
            let media_kind = ChatMediaKind::from_mime_and_name(&mime, &name);
            let next = more.then_some(offset.saturating_add(bytes.len()));
            let total_bytes = if more {
                declared_size.max(offset.saturating_add(bytes.len()).saturating_add(1) as u64)
            } else {
                offset.saturating_add(bytes.len()) as u64
            };
            Ok(response(
                name,
                mime,
                media_kind,
                total_bytes,
                None,
                bytes,
                next,
            ))
        }
        _ => Err((
            ErrorCode::InvalidRequest,
            "Unknown media source kind.".to_owned(),
        )),
    }
}

fn access_failure(error: AccessError) -> RemoteResponse {
    let code = match error {
        AccessError::Disabled => ErrorCode::Disabled,
        AccessError::UnsupportedVersion => ErrorCode::UnsupportedVersion,
        AccessError::NotPaired => ErrorCode::NotPaired,
        AccessError::StaleGeneration => ErrorCode::StaleSession,
        AccessError::InvalidInvitation => ErrorCode::InvalidInvitation,
        AccessError::PhoneLimit | AccessError::InvalidName | AccessError::DuplicatePhone => {
            ErrorCode::InvalidRequest
        }
    };
    failure(code, &error.to_string())
}

fn nonce() -> Result<DeviceId, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Secure randomness is unavailable.".to_owned())?;
    Ok(DeviceId(bytes))
}

#[cfg(test)]
mod tests;
