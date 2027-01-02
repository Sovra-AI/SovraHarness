//! What a phone shows without looking at the window: the chats, one conversation's
//! messages, the schedules and the skills, shaped from this computer's own records.
//! A window snapshot can only carry what is drawn: the transcript builds the messages
//! on screen, the chat list vanishes when the sidebar folds, a page shows only while it
//! is open. These replies do not depend on the window at all. Pure; the runtime fetches.

pub mod library;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    LocalZone, Timestamp,
    agui::MessageRole,
    chat_history::{ChatSummary, ChatThread, ConversationKind},
    schedules::{ScheduleBook, ScheduleItem, ScheduleStatus, WebLookups, latest_runs},
    skills::Skill,
    terminal::{
        CHOICE_ALLOW_ONCE, CHOICE_ALWAYS_ALLOW, CHOICE_DENY, CallStatus, TerminalCall,
        approval_choices,
    },
};

use super::WireError;
pub use super::agents::agents;
pub use super::connections::PhoneConnectionChange;
pub use super::groups::{PhoneGroupAction, group_detail, group_mutate_result, groups_overview};
pub use super::knowledge::{KnowledgePart, PhoneKnowledgeChange};
pub use super::project_boards::{PhoneBoardAction, board_summaries, project_boards};

/// Most items one reply carries. A phone pages for more.
pub const MAX_PAGE: usize = 200;
/// Items per reply when the phone names no limit.
pub const DEFAULT_PAGE: usize = 50;
/// Raw byte chunk size for `DataQuery::Media` (base64 JSON stays well under 8 MiB).
pub const MEDIA_CHUNK_BYTES: usize = 512 * 1024;
const MAX_CHAT_ID_BYTES: usize = 128;
const MAX_MEDIA_ID_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DataQuery {
    /// The chats, pinned first and then newest first, without untouched drafts.
    Chats {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// The newest messages of one chat, or the `limit` before position `before`
    /// (the `before` of the previous reply) for older ones.
    Messages {
        chat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// Answer one waiting card in that chat. `choice` is a button id
    /// from the chat's terminal or messaging `approvals` list (`allow_once`, `always_allow`, `deny`).
    Approval {
        chat: String,
        id: String,
        choice: String,
    },
    /// Saved outputs belonging to a conversation, newest first.
    Outputs {
        chat: String,
    },
    /// Read one current version; never accept a filesystem path from the phone.
    Output {
        chat: String,
        id: String,
        updated_at_ms: i64,
        offset: usize,
    },
    Attachment {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        thumbnail: bool,
        chat: String,
        id: String,
        offset: usize,
    },
    /// Stream bounded binary chunks for a recording, artifact, project source,
    /// or chat attachment so the phone plays/views it locally without touching
    /// the computer's speakers or browser.
    Media {
        source_kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope_id: Option<String>,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version_ms: Option<i64>,
        #[serde(default)]
        offset: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        thumbnail: bool,
    },
    ProjectChats {
        project: String,
    },
    Library {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(default)]
        offset: usize,
    },
    LibraryItem {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        item_kind: String,
        id: String,
        updated_at_ms: i64,
        #[serde(default)]
        offset: usize,
    },
    LibraryLink {
        project: String,
        id: String,
        revision: u64,
        updated_at_ms: i64,
        linked: bool,
    },
    MeetingProjects {},
    Meetings {
        project: String,
    },
    Meeting {
        project: String,
        id: String,
    },
    SaveMeeting {
        project: String,
        id: String,
        revision: u64,
        title: String,
        notes: String,
        add_actions: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board_id: Option<String>,
    },
    /// Read every kanban board and card for one active project.
    ProjectBoards {
        project: String,
    },
    /// Apply one validated multi-board kanban mutation for one active project.
    ProjectBoardMutate {
        project: String,
        action: PhoneBoardAction,
    },
    Schedules {},
    Skills {},
    /// Read only the names shown by Groups help on the paired computer.
    Groups {},
    /// Read the live status and progress steps for one allowlisted built-in connector.
    ConnectorStatus {
        connector: String,
        skill: String,
    },
    /// Start installing or connecting one allowlisted built-in connector or official plugin.
    /// Never accepts arbitrary URLs, commands, or credentials.
    InstallConnector {
        connector: String,
        skill: String,
    },
    /// Summary of every group this computer belongs to, reachability, and unread counts.
    GroupsOverview {},
    /// Unified feed, roster, circles, pending invites and AI toggles for one group.
    GroupDetail {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<usize>,
    },
    /// Validated phone mutation against Sovra Groups.
    GroupMutate {
        action: PhoneGroupAction,
    },
    /// Download one decrypted chunk of a shared group file.
    GroupFileChunk {
        group: String,
        op: String,
        offset: u64,
    },
    /// Every coding agent on this computer, what needs the person first.
    Agents {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// The folders inside `path` (the person's own folder when left out), to choose
    /// where a project is or goes. Names of folders only, never files.
    Folders {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// The bell's list, newest first, with the unread count and update state.
    Notifications {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// Every workflow as a row, and how their runs stand overall. In each of these,
    /// `view` names the answer the phone holds already.
    Workflows {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
    },
    /// One workflow as it is now.
    Workflow {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
    },
    /// One page of a workflow's runs and tries, the newest first.
    WorkflowRuns {
        id: String,
        /// The `next` of the page before this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
    },
    /// One run or try, step by step.
    WorkflowRun {
        run: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
    },
    /// Every open question of every workflow.
    WorkflowQuestions {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
    },
    /// One open question, whole.
    WorkflowQuestion {
        question: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
    },
    /// The home page of Knowledge: a few lines of each part.
    Knowledge {},
    /// One page of one part of Knowledge.
    KnowledgeList {
        part: KnowledgePart,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        /// The `next` of the page before this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        /// Corrected and removed details too.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        past: bool,
    },
    /// One detail, folder or person, whole.
    KnowledgeItem {
        part: KnowledgePart,
        id: String,
    },
    /// Everything that matches, the best first, as the computer's search box finds it.
    KnowledgeSearch {
        query: String,
    },
    /// One of the few things a phone may change in Knowledge.
    KnowledgeChange {
        change: PhoneKnowledgeChange,
    },
    /// The home page of Connections: counts, Needs you, Your connections, and groups.
    Connections {},
    /// Search Connections by everyday words, linked names or known apps.
    ConnectionsSearch {
        query: String,
    },
    /// One kind's detail view, without secrets, auth URLs or raw commands.
    ConnectionDetail {
        connection: String,
    },
    /// One of the safe actions a paired phone may take on Connections.
    ConnectionChange {
        change: PhoneConnectionChange,
    },
}

impl DataQuery {
    pub fn validate(&self) -> Result<(), WireError> {
        let limit = match self {
            Self::Chats { limit }
            | Self::Messages { limit, .. }
            | Self::Agents { limit }
            | Self::Notifications { limit }
            | Self::GroupDetail { limit, .. } => *limit,
            Self::Schedules {}
            | Self::ProjectChats { .. }
            | Self::Library { .. }
            | Self::LibraryItem { .. }
            | Self::LibraryLink { .. }
            | Self::MeetingProjects {}
            | Self::Meetings { .. }
            | Self::Meeting { .. }
            | Self::SaveMeeting { .. }
            | Self::ProjectBoards { .. }
            | Self::ProjectBoardMutate { .. }
            | Self::Skills {}
            | Self::Groups {}
            | Self::ConnectorStatus { .. }
            | Self::InstallConnector { .. }
            | Self::GroupsOverview {}
            | Self::GroupMutate { .. }
            | Self::GroupFileChunk { .. }
            | Self::Outputs { .. }
            | Self::Output { .. }
            | Self::Attachment { .. }
            | Self::Media { .. }
            | Self::Folders { .. }
            | Self::Approval { .. }
            // A page of runs has a bound of its own, below.
            | Self::Workflows { .. }
            | Self::Workflow { .. }
            | Self::WorkflowRuns { .. }
            | Self::WorkflowRun { .. }
            | Self::WorkflowQuestions { .. }
            | Self::WorkflowQuestion { .. }
            | Self::Knowledge {}
            | Self::KnowledgeList { .. }
            | Self::KnowledgeItem { .. }
            | Self::KnowledgeSearch { .. }
            | Self::KnowledgeChange { .. }
            | Self::Connections {}
            | Self::ConnectionsSearch { .. }
            | Self::ConnectionDetail { .. }
            | Self::ConnectionChange { .. } => None,
        };
        self.names_workflows_soundly()?;
        library::validate(self)?;
        super::knowledge::validate(self)?;
        super::connections::validate(self)?;
        if let Self::GroupDetail { group, filter, .. } = self
            && (crate::group::GroupId::from_hex(group).is_err()
                || super::groups::parse_filter(filter.as_deref()).is_none())
        {
            return Err(WireError);
        }
        if let Self::GroupMutate { action } = self {
            action.validate()?;
        }
        if let Self::ProjectBoardMutate { action, .. } = self {
            action.validate()?;
        }
        if let Self::GroupFileChunk { group, op, offset } = self
            && (crate::group::GroupId::from_hex(group).is_err()
                || crate::group::OpHash::from_hex(op).is_err()
                || *offset > crate::group::MAX_SHARED_FILE_BYTES)
        {
            return Err(WireError);
        }
        if let Self::Meetings { project }
        | Self::Library {
            project: Some(project),
            ..
        }
        | Self::LibraryItem {
            project: Some(project),
            ..
        }
        | Self::ProjectChats { project }
        | Self::LibraryLink { project, .. }
        | Self::Meeting { project, .. }
        | Self::SaveMeeting { project, .. }
        | Self::ProjectBoards { project }
        | Self::ProjectBoardMutate { project, .. } = self
            && !crate::projects::valid_id(project)
        {
            return Err(WireError);
        }
        if let Self::SaveMeeting {
            board_id: Some(board_id),
            ..
        } = self
            && !crate::projects::valid_id(board_id)
        {
            return Err(WireError);
        }
        if let Self::Meeting { id, .. } | Self::SaveMeeting { id, .. } = self
            && !crate::projects::valid_id(id)
        {
            return Err(WireError);
        }
        if let Self::SaveMeeting { title, notes, .. } = self
            && (title.chars().count() > crate::projects::MAX_MEETING_TITLE
                || title.trim().is_empty()
                || title.chars().any(char::is_control)
                || notes.len() > crate::projects::MAX_MEETING_NOTES)
        {
            return Err(WireError);
        }
        if limit.is_some_and(|limit| limit == 0 || limit > MAX_PAGE) {
            return Err(WireError);
        }
        if let Self::Folders { path: Some(path) } = self
            && !super::folders::is_folder_path(path)
        {
            return Err(WireError);
        }
        if let Self::Output { id, .. }
        | Self::LibraryItem { id, .. }
        | Self::LibraryLink { id, .. }
        | Self::Attachment { id, .. } = self
            && (id.is_empty() || id.len() > MAX_CHAT_ID_BYTES || id.chars().any(char::is_control))
        {
            return Err(WireError);
        }
        if let Self::Media {
            source_kind,
            scope_id,
            id,
            ..
        } = self
        {
            if !matches!(
                source_kind.as_str(),
                "recording" | "artifact" | "project_source" | "attachment"
            ) {
                return Err(WireError);
            }
            if id.is_empty() || id.len() > MAX_MEDIA_ID_BYTES || id.chars().any(char::is_control) {
                return Err(WireError);
            }
            if let Some(scope) = scope_id
                && (scope.is_empty()
                    || scope.len() > MAX_CHAT_ID_BYTES
                    || scope.chars().any(char::is_control))
            {
                return Err(WireError);
            }
            let needs_scope = matches!(
                source_kind.as_str(),
                "recording" | "project_source" | "attachment"
            );
            if needs_scope && scope_id.is_none() {
                return Err(WireError);
            }
            if matches!(source_kind.as_str(), "recording" | "project_source")
                && let Some(scope) = scope_id
                && !crate::projects::valid_id(scope)
            {
                return Err(WireError);
            }
        }
        if let Self::Messages { chat, .. }
        | Self::Outputs { chat }
        | Self::Attachment { chat, .. }
        | Self::Output { chat, .. }
        | Self::Approval { chat, .. } = self
            && (chat.is_empty()
                || chat.len() > MAX_CHAT_ID_BYTES
                || chat.chars().any(char::is_control))
        {
            return Err(WireError);
        }
        if let Self::Approval { id, choice, .. } = self
            && (id.is_empty()
                || id.len() > MAX_CHAT_ID_BYTES
                || id.chars().any(char::is_control)
                || !matches!(
                    choice.as_str(),
                    CHOICE_ALLOW_ONCE | CHOICE_ALWAYS_ALLOW | CHOICE_DENY
                ))
        {
            return Err(WireError);
        }
        if let Self::ConnectorStatus { connector, skill }
        | Self::InstallConnector { connector, skill } = self
            && (crate::skills::ConnectorId::from_slug(connector).is_none()
                || !valid_skill_slug(skill))
        {
            return Err(WireError);
        }
        if let Self::InstallConnector { connector, .. } = self
            && !crate::skills::ConnectorId::from_slug(connector)
                .is_some_and(crate::skills::ConnectorId::can_install_in_chat)
        {
            return Err(WireError);
        }
        Ok(())
    }

    /// Whether what a workflow read names, and holds already, can be names at all.
    fn names_workflows_soundly(&self) -> Result<(), WireError> {
        let named = super::workflows::is_name;
        let sound = match self {
            Self::Workflows { view } | Self::WorkflowQuestions { view } => {
                view.as_deref().is_none_or(named)
            }
            Self::Workflow { id: name, view }
            | Self::WorkflowRun { run: name, view }
            | Self::WorkflowQuestion {
                question: name,
                view,
            } => named(name) && view.as_deref().is_none_or(named),
            Self::WorkflowRuns {
                id,
                after,
                limit,
                view,
            } => {
                named(id)
                    && view.as_deref().is_none_or(named)
                    && after.as_deref().is_none_or(named)
                    && limit.is_none_or(|limit| {
                        (1..=crate::workflow_runs::MAX_RUNS_SHOWN).contains(&limit)
                    })
            }
            Self::Chats { .. }
            | Self::ProjectChats { .. }
            | Self::Library { .. }
            | Self::LibraryItem { .. }
            | Self::LibraryLink { .. }
            | Self::Media { .. }
            | Self::Messages { .. }
            | Self::Approval { .. }
            | Self::Outputs { .. }
            | Self::Output { .. }
            | Self::Attachment { .. }
            | Self::MeetingProjects {}
            | Self::Meetings { .. }
            | Self::Meeting { .. }
            | Self::SaveMeeting { .. }
            | Self::ProjectBoards { .. }
            | Self::ProjectBoardMutate { .. }
            | Self::Schedules {}
            | Self::Skills {}
            | Self::Groups {}
            | Self::GroupsOverview {}
            | Self::GroupDetail { .. }
            | Self::GroupMutate { .. }
            | Self::GroupFileChunk { .. }
            | Self::ConnectorStatus { .. }
            | Self::InstallConnector { .. }
            | Self::Agents { .. }
            | Self::Folders { .. }
            | Self::Notifications { .. }
            | Self::Knowledge {}
            | Self::KnowledgeList { .. }
            | Self::KnowledgeItem { .. }
            | Self::KnowledgeSearch { .. }
            | Self::KnowledgeChange { .. }
            | Self::Connections {}
            | Self::ConnectionsSearch { .. }
            | Self::ConnectionDetail { .. }
            | Self::ConnectionChange { .. } => true,
        };
        if sound { Ok(()) } else { Err(WireError) }
    }

    fn page(limit: Option<usize>) -> usize {
        limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE)
    }
}

/// [`chat_list`] of whole chats.
pub fn chats(threads: &[ChatThread], limit: Option<usize>, open: Option<&str>) -> Value {
    let active = threads.iter().filter(|thread| thread.is_active());
    let summaries: Vec<ChatSummary> = active.map(ChatSummary::of).collect();
    chat_list(&summaries, limit, open)
}

/// `{"chats": [...], "total": n, "open": id}`: pinned first, then newest first. `open` is
/// the conversation the window shows (where typing goes), or null before there is one;
/// it may name a fresh draft the list leaves out, which a phone shows as empty.
pub fn chat_list(chats: &[ChatSummary], limit: Option<usize>, open: Option<&str>) -> Value {
    let mut listed: Vec<&ChatSummary> = chats.iter().filter(|chat| !chat.untouched_draft).collect();
    listed.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.0.cmp(&a.updated_at.0))
    });
    let total = listed.len();
    let chats: Vec<Value> = listed
        .into_iter()
        .take(DataQuery::page(limit))
        .map(|chat| {
            json!({
                "id": chat.id,
                "title": chat.title,
                "kind": match chat.kind {
                    ConversationKind::Chat => "chat",
                    ConversationKind::Scheduled => "scheduled",
                },
                "pinned": chat.pinned,
                "updated_at_ms": chat.updated_at.0,
                "preview": chat.last_message_preview,
                "messages": chat.messages,
            })
        })
        .collect();
    json!({ "chats": chats, "total": total, "open": open })
}

/// Lightweight references used by both live chat bubbles and history pages.
pub fn attachment_refs(files: &[crate::files::Attachment]) -> Vec<Value> {
    files
        .iter()
        .map(|f| json!({"id":f.id,"name":f.name,"mime":f.mime_type}))
        .collect()
}

/// Project inline `MediaItem` and `ArtifactSaved` widgets into the phone wire shape.
pub fn media_items_for_phone(message: &crate::agui::ChatMessage) -> Vec<Value> {
    message
        .widgets
        .iter()
        .filter_map(|widget| {
            let item = match widget {
                crate::agui::AgUiWidget::MediaItem(item) => std::borrow::Cow::Borrowed(item),
                crate::agui::AgUiWidget::ArtifactSaved {
                    artifact_id,
                    title,
                    artifact_kind,
                } => {
                    std::borrow::Cow::Owned(crate::chat_media::ChatMediaItem::from_artifact_saved(
                        artifact_id.clone(),
                        title.clone(),
                        *artifact_kind,
                    ))
                }
                _ => return None,
            };
            let source = match &item.source {
                crate::chat_media::ChatMediaSource::Recording {
                    project_id,
                    name,
                    recorded_at_ms,
                } => json!({
                    "type": "recording",
                    "project_id": project_id,
                    "name": name,
                    "recorded_at_ms": recorded_at_ms,
                }),
                crate::chat_media::ChatMediaSource::Artifact {
                    artifact_id,
                    artifact_kind,
                    updated_at_ms,
                } => {
                    let mut obj = json!({
                        "type": "artifact",
                        "artifact_id": artifact_id,
                        "artifact_kind": artifact_kind,
                    });
                    if let Some(ms) = updated_at_ms {
                        obj["updated_at_ms"] = json!(ms);
                    }
                    obj
                }
                crate::chat_media::ChatMediaSource::ProjectSource {
                    project_id,
                    source_id,
                    updated_at_ms,
                } => json!({
                    "type": "project_source",
                    "project_id": project_id,
                    "source_id": source_id,
                    "updated_at_ms": updated_at_ms,
                }),
                crate::chat_media::ChatMediaSource::Attachment {
                    chat_id,
                    attachment_id,
                } => json!({
                    "type": "attachment",
                    "chat_id": chat_id,
                    "attachment_id": attachment_id,
                }),
            };
            let mut row = json!({
                "id": item.id,
                "title": item.title,
                "file_name": item.file_name,
                "mime": item.mime_type,
                "media_kind": item.media_kind,
                "source": source,
            });
            if let Some(size) = item.size_bytes {
                row["size_bytes"] = json!(size);
            }
            if let Some(duration) = item.duration_ms {
                row["duration_ms"] = json!(duration);
            }
            if let Some(lang) = &item.language {
                row["language"] = json!(lang);
            }
            if let Some(preview) = &item.preview_text {
                row["preview_text"] = json!(preview);
            }
            Some(row)
        })
        .collect()
}

/// One waiting terminal card, as the desktop card would show it: the command,
/// why it asks, and only the buttons that card offers.
fn phone_approval(call: &TerminalCall) -> Value {
    json!({
        "id": call.call_id,
        "command": call.command,
        "reason": call.description,
        "choices": approval_choices(&call.prompt)
            .into_iter()
            .map(|choice| json!({"id": choice.id, "label": choice.label}))
            .collect::<Vec<_>>(),
    })
}

/// Waiting cards for `chat`, oldest call id first. A finished card is left out.
pub fn waiting_approvals(chat: &str, calls: &[TerminalCall]) -> Vec<Value> {
    let mut waiting: Vec<&TerminalCall> = calls
        .iter()
        .filter(|call| call.session_id == chat && call.status == CallStatus::AwaitingApproval)
        .collect();
    waiting.sort_by(|left, right| left.call_id.cmp(&right.call_id));
    waiting.into_iter().map(phone_approval).collect()
}

/// One page of a chat, oldest first within the page. `before` in the reply is the
/// position to ask for next to go further back, absent at the beginning.
/// `calls` are this computer's terminal cards; only a card still waiting in this
/// chat is offered, whether or not the desktop window has drawn it.
pub fn messages(
    thread: &ChatThread,
    before: Option<usize>,
    limit: Option<usize>,
    calls: &[TerminalCall],
) -> Value {
    let total = thread.messages.len();
    let end = before.unwrap_or(total).min(total);
    let start = end.saturating_sub(DataQuery::page(limit));
    let mut activity = super::activity::ActivityBudget::default();
    let mut page: Vec<Value> = thread.messages[start..end]
        .iter()
        .rev()
        .map(|message| {
            let mut row = json!({
                "id": message.id,
                "from": match message.role {
                    MessageRole::User => "you",
                    MessageRole::Assistant => "sovra",
                },
                "attachments": attachment_refs(&message.attachments),
                "author": message.author,
                "text": text_for_phone(message),
                "timestamp": message.timestamp,
                "at_ms": message.occurred_at.map(|at| at.0),
            });
            let cards = activity.cards(message);
            if !cards.is_empty() {
                row["activity_cards"] = cards.into();
            }
            let media = media_items_for_phone(message);
            if !media.is_empty() {
                row["media_items"] = media.into();
            }
            let places = activity.places(message);
            if !places.is_empty() {
                row["places"] = places.into();
            }
            if let Some(speaker) = &message.speaker {
                row["speaker"] = json!({"name": speaker.name, "role": speaker.role});
            }
            row
        })
        .collect();
    page.reverse();
    json!({
        "chat": thread.id,
        "title": thread.title,
        "messages": page,
        "total": total,
        "before": (start > 0).then_some(start),
        "approvals": waiting_approvals(&thread.id, calls),
    })
}

/// The message, with the screen form and the plan for a workflow written out: a
/// phone has neither to press.
pub(super) fn text_for_phone(message: &crate::agui::ChatMessage) -> std::borrow::Cow<'_, str> {
    let mut text = if message.role == MessageRole::Assistant {
        crate::hide_memory_citation_tokens(&message.text)
    } else {
        std::borrow::Cow::Borrowed(message.text.as_str())
    };
    for widget in &message.widgets {
        let words = if let crate::agui::AgUiWidget::ScreenQuestions(form) = widget {
            form.in_words()
        } else if let crate::agui::AgUiWidget::WorkflowPlan(card) = widget {
            card.in_words()
        } else {
            continue;
        };
        let text = text.to_mut();
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&words);
    }
    text
}

/// `{"notifications": [...], "unread": n, "total": n, "update": {...}|null}`:
/// what the bell shows, so a phone can show the same list and badge. Actions are
/// named, not performed: a phone offers "Restart to update" by asking the person
/// to do it on the computer, since installing closes the window they would watch.
pub fn notifications(
    inbox: &crate::notifications::Inbox,
    update: Option<&crate::updates::UpdateState>,
    limit: Option<usize>,
) -> Value {
    let items: Vec<Value> = inbox
        .items()
        .iter()
        .take(DataQuery::page(limit))
        .map(|item| {
            let mut row = json!({
                "key": item.key,
                "kind": item.kind,
                "priority": item.priority,
                "title": item.title,
                "body": item.body,
                "at_ms": item.at.0,
                "read": item.read,
                "count": item.count,
                "action": item.action.as_ref().map(|action| json!({
                    "label": action.label(),
                    "detail": action,
                })),
            });
            if let Some(question) = crate::notifications::workflow_question_of(&item.key) {
                row["question"] = question.into();
            }
            row
        })
        .collect();
    json!({
        "notifications": items,
        "unread": inbox.unread(),
        "total": inbox.items().len(),
        "update": update.map(|state| json!({
            "current": state.current,
            "status": state.status,
            "summary": state.summary(),
        })),
    })
}

/// Generated by the Code runtime from decoded pixels. The artifact library keeps
/// a portable SVG, while paired clients display the embedded pixels natively.
fn preview_png(item: &crate::artifacts::Artifact) -> Option<&str> {
    if item.kind != crate::artifacts::ArtifactKind::Picture
        || item.source.message_id != crate::artifacts::CODE_PREVIEW_MESSAGE
    {
        return None;
    }
    item.content
        .split_once("href=\"data:image/png;base64,")?
        .1
        .strip_suffix("\"/></svg>")
}

/// Saved results are scoped to the chat that produced them. Earlier versions stay on the host.
pub fn outputs<'a>(
    items: impl IntoIterator<Item = &'a crate::artifacts::Artifact>,
    chat: &str,
) -> Value {
    let mut results: Vec<_> = items
        .into_iter()
        .filter(|item| item.source.session_id == chat)
        .collect();
    results.sort_unstable_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    let mut rows = Vec::new();
    let mut previews = Vec::new();
    for item in results {
        use crate::artifacts::ArtifactKind;
        let preview = item.source.message_id == crate::artifacts::CODE_PREVIEW_MESSAGE;
        // Old clients only read "outputs". Preserve its order and page size.
        let (list, limit) = if preview {
            (&mut previews, 32)
        } else {
            (&mut rows, MAX_PAGE)
        };
        if list.len() >= limit {
            continue;
        }
        let kind = match (preview, item.kind) {
            (true, ArtifactKind::Picture) if preview_png(item).is_some() => json!("preview_png"),
            (true, ArtifactKind::Webpage) => json!("preview_html"),
            (true, ArtifactKind::Project) if item.language == "static-website" => {
                json!("preview_website")
            }
            (_, ArtifactKind::Project) if item.language == "static-website" => {
                json!("static_website")
            }
            // A phone cannot run a screen, so it reads what the screen shows.
            (_, ArtifactKind::Screen) => json!(ArtifactKind::Document),
            _ => json!(item.kind),
        };
        list.push(json!({
            "id": item.id, "title": item.title, "kind": kind,
            "file_name": if kind == "preview_png" {
                "preview.png".into()
            } else if item.kind == ArtifactKind::Screen {
                "screen.md".into()
            } else {
                item.file_name()
            },
            "updated_at_ms": item.updated_at.0,
        }));
    }
    let mut page = json!({ "outputs": rows });
    if !previews.is_empty() {
        page["previews"] = Value::Array(previews);
    }
    page
}

/// UTF-8 byte offsets let a client assemble a file without splitting a character.
pub fn output(
    item: &crate::artifacts::Artifact,
    chat: &str,
    id: &str,
    updated_at_ms: i64,
    offset: usize,
) -> Option<Value> {
    if item.source.session_id != chat || item.id != id || item.updated_at.0 != updated_at_ms {
        return None;
    }
    let content = if let Some(png) = preview_png(item) {
        std::borrow::Cow::Borrowed(png)
    } else if item.kind == crate::artifacts::ArtifactKind::Table {
        std::borrow::Cow::Owned(item.export_text())
    } else if item.kind == crate::artifacts::ArtifactKind::Screen {
        std::borrow::Cow::Owned(format!(
            "{}\n\nThis is a screen. Open it in Artifacts in Sovra on your computer.",
            crate::screens::summary_of(&item.content)
        ))
    } else {
        std::borrow::Cow::Borrowed(item.content.as_str())
    };
    let rest = content.get(offset..)?;
    let length = rest.floor_char_boundary(rest.len().min(64 * 1024));
    let end = offset + length;
    Some(
        json!({ "id": id, "updated_at_ms": updated_at_ms, "offset": offset,
        "text": &rest[..length], "next": (end < content.len()).then_some(end) }),
    )
}

/// A phone lists summaries first. Only the selected meeting includes notes.
pub fn meeting_projects(book: &crate::projects::ProjectBook) -> Value {
    let projects: Vec<_> = book
        .active()
        .into_iter()
        .map(|p| json!({"id":p.id,"name":p.name,"meeting_count":p.meetings.len()}))
        .collect();
    json!({"projects":projects})
}
fn summary(m: &crate::projects::ProjectMeeting) -> Value {
    json!({"id":m.id,"title":m.title,"revision":m.revision,"created_at_ms":m.created_at.0,"updated_at_ms":m.updated_at.0,"action_count":m.actions.len()})
}
pub fn meetings(project: &crate::projects::Project) -> Value {
    json!({"project":project.id,"name":project.name,"boards":board_summaries(project),"meetings":project.meetings.iter().map(summary).collect::<Vec<_>>()})
}
pub fn meeting(project: &crate::projects::Project, id: &str, added: usize) -> Option<Value> {
    let m = project.meeting(id)?;
    let mut item = summary(m);
    item["notes"] = json!(m.notes);
    let actions:Vec<_>=m.actions.iter().filter_map(|action|{
        let (board, card)=project.find_card(action.card_id)?;
        let mut row=json!({"title":action.title,"card_id":card.id,"card_title":card.title,"column":card.column,"archived":card.archived,"board_id":board.id,"board_name":board.name});
        if let Some(time)=card.reminder{row["reminder"]=json!(time);}
        Some(row)
    }).collect();
    item["actions"] = Value::Array(actions);
    Some(
        json!({"project":project.id,"boards":board_summaries(project),"meeting":item,"added":added}),
    )
}

/// The same words the Schedules page shows for each task.
pub fn schedules(book: &ScheduleBook, now: Timestamp, zone: &LocalZone, web: WebLookups) -> Value {
    let latest = latest_runs(&book.runs);
    let schedules: Vec<Value> = book
        .schedules
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "name": item.name,
                "cadence": item.cadence_label(),
                // A task that waits has no next time to promise, on any phone app.
                "next": item
                    .waiting_label(web)
                    .map_or_else(|| item.next_run_label(now, zone), str::to_owned),
                "status": match item.status {
                    ScheduleStatus::Active => "active",
                    ScheduleStatus::Paused => "paused",
                },
                "last": ScheduleItem::result_label(latest.get(item.id.as_str()).copied(), now),
            })
        })
        .collect();
    json!({ "schedules": schedules, "time_zone": zone.label(now) })
}

/// The skills a phone may offer, enabled ones only.
pub fn skills(skills: &[Skill]) -> Value {
    skills_with_connectors(skills, &std::collections::BTreeMap::new())
}

/// The skills a phone may offer, enriched with structured capabilities and live
/// connector status for skills that require an external connector or plugin.
pub fn skills_with_connectors(
    skills: &[Skill],
    connectors: &std::collections::BTreeMap<
        crate::skills::ConnectorId,
        crate::skills::ConnectorSetup,
    >,
) -> Value {
    let skills: Vec<Value> = skills
        .iter()
        .filter(|skill| skill.enabled)
        .map(|skill| {
            let capabilities = skill.capabilities();
            let examples = skill.examples();
            let connector = skill.required_connector().map(|id| {
                let mut setup = connectors
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| crate::skills::ConnectorSetup::default_for(id, &skill.name));
                setup.skill.clone_from(&skill.name);
                setup
            });
            json!({
                "name": skill.name,
                "title": skill.title,
                "description": skill.description,
                "argument_hint": skill.argument_hint,
                "aliases": skill.aliases,
                "help": skill.help(),
                "highlights": skill.highlights(),
                "placeholder": skill.placeholder(),
                "examples": examples,
                "capabilities": capabilities,
                "connector": connector,
                "desktop_action": matches!(skill.kind, crate::skills::SkillKind::Action(_)),
                "workspace": match &skill.kind {
                    crate::skills::SkillKind::Workspace { plugin_id } => Some(plugin_id.as_str()),
                    crate::skills::SkillKind::Action(_) | crate::skills::SkillKind::Procedure => None,
                },
            })
        })
        .collect();
    json!({ "skills": skills })
}

/// Validate a skill slug sent over the remote-control wire.
pub fn valid_skill_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agui::ChatMessage;

    #[test]
    fn paired_picture_returns_the_pixels_for_the_current_session_and_version() {
        use crate::artifacts::{Artifact, ArtifactDraft, ArtifactKind, ArtifactSource};
        let item = Artifact::from_draft(
            "frame".into(),
            ArtifactDraft {
                title: "Visual preview · step 1".into(),
                kind: ArtifactKind::Picture,
                language: "svg".into(),
                content: r#"<svg><image href="data:image/png;base64,AQID"/></svg>"#.into(),
                source: ArtifactSource {
                    session_id: "mine".into(),
                    message_id: crate::artifacts::CODE_PREVIEW_MESSAGE.into(),
                    ..Default::default()
                },
            },
            Timestamp(12),
        );
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/preview-outputs-response.json")).unwrap();
        assert_eq!(outputs([&item], "mine"), fixture);
        assert_eq!(
            output(&item, "mine", "frame", 12, 0).unwrap()["text"],
            "AQID"
        );
        assert!(output(&item, "other", "frame", 12, 0).is_none());
        assert!(output(&item, "mine", "frame", 11, 0).is_none());
    }

    #[test]
    fn a_phone_reads_about_a_screen_and_its_questions_never_its_code() {
        use crate::agui::AgUiWidget;
        use crate::artifacts::{Artifact, ArtifactDraft, ArtifactKind, ArtifactSource};
        let item = Artifact::from_draft(
            "screen".into(),
            ArtifactDraft {
                title: "Court cases".into(),
                kind: ArtifactKind::Screen,
                language: String::new(),
                content: "{\"html\":\"<b>secret markup</b>\"}".into(),
                source: ArtifactSource {
                    session_id: "mine".into(),
                    ..Default::default()
                },
            },
            Timestamp(12),
        );
        let row = &outputs([&item], "mine")["outputs"][0];
        assert_eq!(row["kind"], "document");
        assert_eq!(row["file_name"], "screen.md");
        let text = output(&item, "mine", "screen", 12, 0).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(text.contains("on your computer") && !text.contains("markup"));

        let form: crate::screens::ScreenQuestions = serde_json::from_value(json!({
            "questions": [{ "question": "What first?", "choices": [
                { "label": "Overdue" }, { "label": "This week" }
            ] }]
        }))
        .unwrap();
        let mut asked = thread("t", 1, false, 2);
        let last = asked.messages.last_mut().unwrap();
        last.text = "A few questions.".into();
        last.widgets = vec![AgUiWidget::ScreenQuestions(form)];
        let page = messages(&asked, None, None, &[]);
        let text = page["messages"][1]["text"].as_str().unwrap();
        assert!(text.starts_with("A few questions."));
        assert!(text.contains("- What first? Overdue / This week"));

        // The plan for a workflow, with where to press Build it.
        let plan = crate::workflow_builder::Plan::checked(
            &["Look".into(), "Count".into(), "Tell you".into()],
            &["Invoices are PDF files".into()],
        )
        .unwrap();
        let last = asked.messages.last_mut().unwrap();
        last.text = "The plan is on the card.".into();
        last.widgets = vec![AgUiWidget::WorkflowPlan(
            crate::workflow_builder::PlanCard::new(
                crate::workflow_builder::PlanId::new("plan-1"),
                plan,
            ),
        )];
        let page = messages(&asked, None, None, &[]);
        let text = page["messages"][1]["text"].as_str().unwrap();
        assert!(text.starts_with("The plan is on the card.\n\nHere is the plan:\n1. Look\n"));
        assert!(text.contains("- Invoices are PDF files"));
        assert!(text.contains("Press Build it on this plan in Sovra on your computer."));
    }

    #[test]
    fn output_pages_preserve_a_website_and_reject_stale_or_unrelated_reads() {
        use crate::artifacts::{Artifact, ArtifactDraft, ArtifactKind, ArtifactSource};
        let html = format!(
            "{}🌱<button onclick='this.textContent=1'>Count</button>",
            " ".repeat(65535)
        );
        let draft = ArtifactDraft {
            title: "Counter".into(),
            kind: ArtifactKind::Webpage,
            language: "html".into(),
            content: html.clone(),
            source: ArtifactSource {
                session_id: "chat".into(),
                ..Default::default()
            },
        };
        let items = [Artifact::from_draft("result".into(), draft, Timestamp(12))];
        assert_eq!(outputs(&items, "other")["outputs"], json!([]));
        assert_eq!(
            outputs(&items, "chat")["outputs"][0]["file_name"],
            "Counter.html"
        );
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/outputs-response.json")).unwrap();
        assert_eq!(outputs(&items, "chat"), fixture);
        let first = output(&items[0], "chat", "result", 12, 0).unwrap();
        assert_eq!(first["next"], 65535);
        let last = output(&items[0], "chat", "result", 12, 65535).unwrap();
        assert!(last["next"].is_null());
        assert_eq!(
            format!(
                "{}{}",
                first["text"].as_str().unwrap(),
                last["text"].as_str().unwrap()
            ),
            html
        );
        assert!(output(&items[0], "chat", "result", 12, 65536).is_none());
        assert!(output(&items[0], "chat", "result", 11, 0).is_none());
        assert!(output(&items[0], "other", "result", 12, 0).is_none());
    }

    #[test]
    fn notifications_match_the_published_phone_fixture() {
        use crate::notifications::{
            Derived, Deriver, Inbox, Notification, NotificationAction, NotificationCommand,
            NotificationKind, Priority,
        };
        use crate::updates::{UpdateEvent, UpdateState, UpdateStatus};
        let mut inbox = Inbox::default();
        let failed = |body: &str| {
            Notification::new(
                "schedule-failed:daily",
                NotificationKind::Schedule,
                Priority::High,
                "“Morning news” didn’t finish",
                body,
                Timestamp(1_765_340_000_000),
            )
            .with_action(NotificationAction::OpenSchedules)
        };
        inbox.post(failed("Timed out"), Timestamp(1_765_340_000_000));
        inbox.post(failed("No internet"), Timestamp(1_765_340_000_000));
        inbox.apply(
            &NotificationCommand::MarkAllRead,
            Timestamp(1_765_340_000_000),
        );
        let released = crate::Event::Updates(UpdateEvent::State(UpdateState {
            current: "0.10.0".into(),
            status: UpdateStatus::Downloading {
                version: "0.11.0".into(),
                percent: 40,
            },
            last_checked: None,
        }));
        let derived = Deriver::default().observe(&released, Timestamp(1_765_350_000_000));
        let [Derived::Post(released)] = derived.as_slice() else {
            panic!("the shipped deriver posts the release");
        };
        inbox.post(released.clone(), Timestamp(1_765_350_000_000));
        let update = UpdateState {
            current: "0.10.0".into(),
            status: UpdateStatus::Ready {
                version: "0.11.0".into(),
            },
            last_checked: None,
        };
        let expected: Value =
            serde_json::from_str(include_str!("fixtures/notifications-response.json"))
                .expect("fixture is JSON");
        assert_eq!(notifications(&inbox, Some(&update), None), expected);
        let one = notifications(&inbox, None, Some(1));
        assert_eq!(one["notifications"].as_array().map(Vec::len), Some(1));
        assert_eq!(one["total"], 2);
        assert!(one["update"].is_null());
    }

    fn thread(id: &str, updated: i64, pinned: bool, messages: usize) -> ChatThread {
        let mut thread = ChatThread::new(id, Timestamp(updated));
        thread.title = format!("Chat {id}");
        thread.pinned = pinned;
        thread.updated_at = Timestamp(updated);
        thread.last_message_preview = "preview".into();
        for index in 0..messages {
            let message = if index % 2 == 0 {
                ChatMessage::user(
                    format!("{id}-{index}"),
                    format!("question {index}"),
                    "10:00",
                )
            } else {
                let mut reply =
                    ChatMessage::user(format!("{id}-{index}"), format!("answer {index}"), "10:01");
                reply.role = MessageRole::Assistant;
                reply.author = "Sovra".into();
                reply
            };
            thread.messages.push(message);
        }
        thread
    }

    #[test]
    fn phone_history_keeps_long_document_references_with_the_exact_reply() {
        let mut chat = thread("project", 1, false, 2);
        let footer = "\n\n**Document references**\n\n- [1] `adgm/policy.pdf` · lines 12–15";
        let reply = format!("{} 420 [1].{footer}", "Details ".repeat(1800));
        chat.messages[1].text = reply.clone();
        let page = messages(&chat, None, Some(1), &[]);
        assert_eq!(page["messages"][0]["text"], reply);
    }

    #[test]
    fn chats_are_pinned_first_then_newest_without_drafts() {
        let threads = vec![
            thread("old", 10, false, 2),
            thread("new", 30, false, 2),
            thread("pinned", 20, true, 2),
            ChatThread::new("draft", Timestamp(40)),
        ];
        let value = chats(&threads, None, Some("new"));
        let ids: Vec<&str> = value["chats"]
            .as_array()
            .unwrap()
            .iter()
            .map(|chat| chat["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["pinned", "new", "old"]);
        assert_eq!(value["total"], 3);
        assert_eq!(value["open"], "new", "where typing goes");
        assert!(chats(&threads, None, None)["open"].is_null());
        assert_eq!(value["chats"][0]["pinned"], true);
        assert_eq!(value["chats"][0]["messages"], 2);
        assert_eq!(value["chats"][0]["kind"], "chat");
        assert_eq!(
            chats(&threads, Some(1), None)["chats"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            chats(&threads, Some(1), None)["total"],
            3,
            "the count says what is not shown"
        );
    }

    #[test]
    fn sent_files_are_listed_on_their_message_without_inline_bytes() {
        let mut chat = thread("photo-chat", 1, false, 1);
        chat.messages[0].attachments.push(crate::files::Attachment {
            id: "file-1".into(),
            name: "Phone photo.jpg".into(),
            mime_type: "image/jpeg".into(),
            size_bytes: 12,
            purpose: crate::files::ModelPurpose::Images,
            sections: 0,
            note: None,
            thumbnail: vec![1, 2, 3],
        });
        assert_eq!(
            messages(&chat, None, None, &[])["messages"][0]["attachments"],
            json!([{"id":"file-1","name":"Phone photo.jpg","mime":"image/jpeg"}])
        );
    }

    #[test]
    fn messages_page_backwards_from_the_newest() {
        let thread = thread("t", 1, false, 7);
        let newest = messages(&thread, None, Some(3), &[]);
        let texts = |value: &Value| -> Vec<String> {
            value["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["text"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(texts(&newest), ["question 4", "answer 5", "question 6"]);
        assert_eq!(newest["before"], 4);
        assert_eq!(newest["total"], 7);
        assert_eq!(newest["messages"][1]["from"], "sovra");
        assert_eq!(newest["messages"][0]["from"], "you");
        let older = messages(&thread, Some(4), Some(3), &[]);
        assert_eq!(texts(&older), ["answer 1", "question 2", "answer 3"]);
        assert_eq!(older["before"], 1);
        let oldest = messages(&thread, Some(1), Some(3), &[]);
        assert_eq!(texts(&oldest), ["question 0"]);
        assert!(oldest["before"].is_null(), "nothing further back");
        assert_eq!(
            messages(&thread, Some(99), Some(2), &[])["messages"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(newest["approvals"], json!([]));
    }

    fn card(
        id: &str,
        chat: &str,
        command: &str,
        description: &str,
        rules: &[&str],
        status: CallStatus,
    ) -> TerminalCall {
        TerminalCall {
            call_id: id.into(),
            session_id: chat.into(),
            command: command.into(),
            description: description.into(),
            working_dir: "/home/ada".into(),
            status,
            permission: crate::terminal::Permission::Pending,
            prompt: crate::terminal::ApprovalPrompt {
                risks: Vec::new(),
                suggested_rules: rules
                    .iter()
                    .map(|rule| {
                        crate::terminal::AllowRule::new(vec![(*rule).to_owned()]).expect("rule")
                    })
                    .collect(),
            },
        }
    }

    #[test]
    fn a_waiting_chat_card_is_the_prompt_the_desktop_shows() {
        let thread = thread("chat-1", 1, false, 2);
        let touch = card(
            "call-b",
            "chat-1",
            "touch made.txt",
            "Create the marker file",
            &["touch"],
            CallStatus::AwaitingApproval,
        );
        let remove = card(
            "call-a",
            "chat-1",
            "rm notes.txt",
            "Remove the notes",
            &[],
            CallStatus::AwaitingApproval,
        );
        let finished = card(
            "call-c",
            "chat-1",
            "mkdir done",
            "Already finished",
            &["mkdir"],
            CallStatus::Declined,
        );
        let other = card(
            "call-d",
            "chat-2",
            "touch elsewhere.txt",
            "A different chat",
            &["touch"],
            CallStatus::AwaitingApproval,
        );
        let page = messages(&thread, None, Some(1), &[touch, remove, finished, other]);
        assert_eq!(
            page["approvals"],
            json!([
                {
                    "id": "call-a",
                    "command": "rm notes.txt",
                    "reason": "Remove the notes",
                    "choices": [
                        {"id": "allow_once", "label": "Allow once"},
                        {"id": "deny", "label": "Don't allow"},
                    ],
                },
                {
                    "id": "call-b",
                    "command": "touch made.txt",
                    "reason": "Create the marker file",
                    "choices": [
                        {"id": "allow_once", "label": "Allow once"},
                        {"id": "always_allow", "label": "Always allow “touch”"},
                        {"id": "deny", "label": "Don't allow"},
                    ],
                },
            ])
        );
        let older = messages(
            &thread,
            Some(1),
            Some(1),
            &[card(
                "call-b",
                "chat-1",
                "touch made.txt",
                "Create the marker file",
                &["touch"],
                CallStatus::AwaitingApproval,
            )],
        );
        assert_eq!(older["messages"].as_array().unwrap().len(), 1);
        assert_eq!(older["approvals"][0]["command"], "touch made.txt");
        assert_eq!(messages(&thread, None, None, &[])["approvals"], json!([]));
        let several = card(
            "call-e",
            "chat-1",
            "npm install && npm test",
            "Install and test",
            &["npm install", "npm test"],
            CallStatus::AwaitingApproval,
        );
        assert_eq!(
            messages(&thread, None, None, &[several])["approvals"][0]["choices"][1]["label"],
            "Always allow these"
        );
    }

    #[test]
    fn queries_are_bounded() {
        assert!(DataQuery::Chats { limit: None }.validate().is_ok());
        assert!(
            DataQuery::Chats {
                limit: Some(MAX_PAGE)
            }
            .validate()
            .is_ok()
        );
        assert!(DataQuery::Chats { limit: Some(0) }.validate().is_err());
        assert!(
            DataQuery::Chats {
                limit: Some(MAX_PAGE + 1)
            }
            .validate()
            .is_err()
        );
        let messages = |chat: &str| DataQuery::Messages {
            chat: chat.into(),
            before: None,
            limit: None,
        };
        assert!(messages("chat-1").validate().is_ok());
        assert!(messages("").validate().is_err());
        assert!(messages("a\nb").validate().is_err());
        assert!(
            messages(&"x".repeat(MAX_CHAT_ID_BYTES + 1))
                .validate()
                .is_err()
        );
        assert!(
            DataQuery::Approval {
                chat: "chat-1".into(),
                id: "call-1".into(),
                choice: CHOICE_ALLOW_ONCE.into(),
            }
            .validate()
            .is_ok()
        );
        assert!(
            DataQuery::Approval {
                chat: "chat-1".into(),
                id: "call-1".into(),
                choice: "run".into(),
            }
            .validate()
            .is_err()
        );
        assert!(serde_json::from_str::<DataQuery>(r#"{"kind":"chats","extra":1}"#).is_err());
        assert_eq!(
            serde_json::to_value(DataQuery::Skills {}).unwrap(),
            json!({"kind": "skills"})
        );
    }

    #[test]
    fn groups_reply_and_skill_help_match_the_phone_contract() {
        let summary = crate::group::group_summary(["Family", "Garden club"]);
        assert_eq!(
            json!({ "summary": summary }),
            serde_json::from_str::<Value>(include_str!("fixtures/groups-response.json")).unwrap()
        );
        let catalog = crate::skills::SkillCatalog::default();
        let groups = catalog.find("groups").unwrap();
        let row = &skills(std::slice::from_ref(groups))["skills"][0];
        assert_eq!(row["help"], groups.help());
        assert_eq!(row["highlights"], json!(groups.highlights()));
        assert!(row["placeholder"].is_null());
        assert_eq!(row["examples"], json!(groups.examples()));
        assert_eq!(row["capabilities"], json!(groups.capabilities()));
        assert_eq!(row["capabilities"].as_array().unwrap().len(), 9);
        assert_eq!(row["aliases"], json!(groups.aliases));
        assert_eq!(row["desktop_action"], true);
        assert!(row.get("instructions").is_none());
        assert!(row.get("summary").is_none());
        let browse = catalog.find("browse-the-web").unwrap();
        let browse_row = &skills(std::slice::from_ref(browse))["skills"][0];
        assert_eq!(browse_row["connector"]["id"], "chrome");
        assert_eq!(browse_row["connector"]["can_install_in_chat"], true);
        assert_eq!(browse_row["capabilities"], json!([]));
        assert!(
            browse_row["highlights"].as_array().unwrap().len() >= 2,
            "highlights serialized for single-purpose skills"
        );
        assert!(
            browse_row["placeholder"]
                .as_str()
                .is_some_and(|p| p.starts_with("e.g. ") && !p.starts_with('/'))
        );
        assert_ne!(
            browse_row["examples"].as_array().unwrap().len(),
            0,
            "examples retained for backward compatibility"
        );
    }

    #[test]
    fn connector_queries_validate_and_match_fixtures() {
        assert!(
            DataQuery::ConnectorStatus {
                connector: "chrome".into(),
                skill: "browse-the-web".into(),
            }
            .validate()
            .is_ok()
        );
        assert!(
            DataQuery::InstallConnector {
                connector: "chrome".into(),
                skill: "browse-the-web".into(),
            }
            .validate()
            .is_ok()
        );
        // Non-installable connectors cannot be installed via InstallConnector.
        assert!(
            DataQuery::InstallConnector {
                connector: "storage".into(),
                skill: "storage".into(),
            }
            .validate()
            .is_err()
        );
        // Unknown connector or unsafe skill slug is rejected.
        assert!(
            DataQuery::InstallConnector {
                connector: "https://evil.example".into(),
                skill: "browse-the-web".into(),
            }
            .validate()
            .is_err()
        );
        assert!(
            DataQuery::ConnectorStatus {
                connector: "chrome".into(),
                skill: "bad/slug".into(),
            }
            .validate()
            .is_err()
        );
        let setup =
            crate::skills::ConnectorSetup::from_chrome_status("browse-the-web", None, true, None);
        assert_eq!(
            json!({ "connector": setup }),
            serde_json::from_str::<Value>(include_str!("fixtures/connector-status-response.json"))
                .unwrap()
        );
        assert_eq!(
            json!({ "connector": setup }),
            serde_json::from_str::<Value>(include_str!("fixtures/connector-install-response.json"))
                .unwrap()
        );
    }

    #[test]
    fn skills_list_only_enabled_ones() {
        let mut off = crate::skills::SkillCatalog::default()
            .skills()
            .first()
            .cloned()
            .expect("a built-in skill");
        off.enabled = false;
        let mut on = off.clone();
        on.enabled = true;
        on.name = "on".into();
        let value = skills(&[off, on]);
        assert_eq!(value["skills"].as_array().unwrap().len(), 1);
        assert_eq!(value["skills"][0]["name"], "on");
    }

    #[test]
    fn media_query_validates_and_matches_wire_fixtures() {
        let req_fixture: Value =
            serde_json::from_str(include_str!("fixtures/media-request.json")).unwrap();
        let query: DataQuery =
            serde_json::from_value(req_fixture["operation"]["query"].clone()).unwrap();
        query.validate().unwrap();
        assert_eq!(
            serde_json::to_value(&query).unwrap(),
            req_fixture["operation"]["query"]
        );

        let resp_fixture: Value =
            serde_json::from_str(include_str!("fixtures/media-response.json")).unwrap();
        assert_eq!(resp_fixture["source_kind"], "recording");
        assert_eq!(resp_fixture["media_kind"], "audio");
        assert_eq!(resp_fixture["mime"], "audio/wav");

        for bad in [
            json!({"kind":"media","source_kind":"recording","id":"x","offset":0}),
            json!({"kind":"media","source_kind":"project_source","scope_id":"../bad","id":"s","offset":0}),
            json!({"kind":"media","source_kind":"attachment","id":"a","offset":0}),
            json!({"kind":"media","source_kind":"disk","id":"/etc/passwd","offset":0}),
            json!({"kind":"media","source_kind":"artifact","id":"","offset":0}),
        ] {
            assert!(
                serde_json::from_value::<DataQuery>(bad)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
    }

    #[test]
    fn messages_include_media_items_for_inline_and_saved_artifacts() {
        let mut message = ChatMessage::from(crate::MessageParts {
            id: "msg-1".into(),
            role: MessageRole::Assistant,
            author: "Sovra".into(),
            timestamp: "18:00".into(),
            text: "Here is your recording and quarterly report.".into(),
            source: None,
            occurred_at: Some(Timestamp(1_798_220_000_000)),
            widgets: vec![
                crate::agui::AgUiWidget::MediaItem(crate::chat_media::ChatMediaItem {
                    id: "rec-1".into(),
                    title: "Computer audio · 2026-12-25 · 17:59:58".into(),
                    file_name: "2026-12-25T17-59-58.000 UTC - Computer audio.wav".into(),
                    mime_type: "audio/wav".into(),
                    media_kind: crate::chat_media::ChatMediaKind::Audio,
                    size_bytes: Some(125_952),
                    duration_ms: Some(42_000),
                    language: None,
                    preview_text: None,
                    source: crate::chat_media::ChatMediaSource::Recording {
                        project_id: "kitchen".into(),
                        name: "2026-12-25T17-59-58.000 UTC - Computer audio.wav".into(),
                        recorded_at_ms: 1_798_219_998_000,
                    },
                }),
                crate::agui::AgUiWidget::ArtifactSaved {
                    artifact_id: "art-1".into(),
                    title: "Quarterly Report".into(),
                    artifact_kind: crate::artifacts::ArtifactKind::Document,
                },
            ],
            attachments: vec![],
            model: None,
            thinking: String::new(),
            thinking_ms: None,
            speaker: None,
            group: None,
            group_seen_by: crate::chat_group::SeenBy::default(),
            from_phone: false,
            words_of_group: false,
            typed: false,
        });
        let thread = ChatThread {
            id: "chat-42".into(),
            title: "Kitchen planning".into(),
            kind: ConversationKind::Chat,
            schedule_id: None,
            pinned: false,
            created_at: Timestamp(1),
            updated_at: Timestamp(1_798_220_000_000),
            last_message_preview: String::new(),
            messages: vec![message.clone()],
            deleted_at: None,
            room: crate::teams::TeamRoom::default(),
            chat_for: crate::chat_group::ChatFor::default(),
        };
        let rendered = messages(&thread, None, None, &[]);
        let items = rendered["messages"][0]["media_items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["media_kind"], "audio");
        assert_eq!(items[0]["source"]["type"], "recording");
        assert_eq!(items[1]["media_kind"], "document");
        assert_eq!(items[1]["source"]["type"], "artifact");

        // Messages without media omit the field to stay backwards-compatible.
        message.widgets.clear();
        let plain = ChatThread {
            messages: vec![message],
            ..thread
        };
        assert!(
            messages(&plain, None, None, &[])["messages"][0]
                .get("media_items")
                .is_none()
        );

        // Fixtures parse cleanly.
        assert!(
            serde_json::from_str::<Value>(include_str!("fixtures/chat-media-inspect.json"))
                .unwrap()
                .is_object()
        );
        assert!(
            serde_json::from_str::<Value>(include_str!("fixtures/messages-media-response.json"))
                .unwrap()
                .is_object()
        );
    }

    #[test]
    fn messages_include_places_when_present() {
        use crate::agui::{AgUiWidget, ChatMessage, MapPlace, UiComponent};
        let mut thread = ChatThread::new("places-chat", Timestamp(1));
        thread.messages.push(ChatMessage::assistant(
            "places-msg-1",
            "Here are nearby branches.",
            "Just now",
            vec![AgUiWidget::Components {
                surface_id: "places".into(),
                version: 1,
                components: vec![UiComponent::Places {
                    places: vec![MapPlace {
                        name: "Jumeirah Park".into(),
                        area: "Dubai".into(),
                        description: "Open 24/7.".into(),
                        latitude_micro: crate::latitude_micro(25.0422),
                        longitude_micro: crate::longitude_micro(55.1494),
                    }],
                }],
            }],
        ));
        let payload = messages(&thread, None, None, &[]);
        let places = payload["messages"][0]["places"]
            .as_array()
            .expect("places array");
        assert_eq!(places.len(), 1);
        assert_eq!(places[0]["name"], "Jumeirah Park");
        assert_eq!(places[0]["latitude"], json!(25.0422));
        assert_eq!(places[0]["longitude"], json!(55.1494));
    }
}
