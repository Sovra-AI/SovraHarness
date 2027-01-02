//! Connections on a paired phone: what it may see, search and safely toggle,
//! and how replies look. Pure; the runtime observes events and sends commands.
//!
//! Security boundary — what a phone may NEVER do has no variant here:
//! - enter API keys, tokens, passwords, client IDs, addresses or commands;
//! - start browser OAuth sign-in or enable an ungranted Google/Microsoft service;
//! - show or scan a `WhatsApp` QR / phone linking code;
//! - approve or run an unapproved local MCP program;
//! - download/install local database binaries (MySQL);
//! - disconnect, unlink, forget or remove any connection.
//!
//! Every ID and string from a phone is strictly validated and looked up against
//! live runtime state before dispatching any command.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::connection_catalogue::{
    CatalogueCard, CatalogueGroup, CatalogueKind, ConnectionCatalogue, LinkPhase, UPCOMING,
    UpcomingCopy, search_upcoming,
};
use crate::connections::{ChannelKind, TelegramStatus, WhatsAppStatus};
use crate::github::GitHubState;
use crate::google::{self, GoogleConnection, GoogleService, GoogleState};
use crate::mcp::{McpPhase, McpService, McpTransport};
use crate::microsoft::{self, MicrosoftService, MicrosoftState};
use crate::models::{Authentication, CatalogState, ModelConnection, ProviderKind};
use crate::notebooklm::{NotebookLmConnection, NotebookLmMode, NotebookLmState};
use crate::storage::local::LocalDatabase;
use crate::storage::{PlaceStatus, StorageBook};

use super::{DataQuery, WireError};

/// Most characters a phone may type into Connections search.
pub const MAX_QUERY_CHARS: usize = 200;
/// Most bytes any connection, service, storage place or tool ID may take.
const MAX_ID_BYTES: usize = 256;
/// Most services, storage places or tools included in one reply.
const MAX_ITEMS: usize = 100;
const MAX_TOOLS: usize = 128;
const MAX_WORKFLOW_NAMES: usize = 20;
const MAX_TEXT_CHARS: usize = 400;

/// Everything a paired phone may change on Connections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneConnectionChange {
    CheckLinks {},
    ReconnectChannel {
        channel: String,
    },
    SetWhatsAppSetting {
        setting: String,
        on: bool,
    },
    SetTelegramSetting {
        setting: String,
        on: bool,
    },
    SetGoogleService {
        service: String,
        on: bool,
    },
    SetMicrosoftService {
        service: String,
        on: bool,
    },
    SetNotebookLmPaused {
        paused: bool,
    },
    CheckStoragePlace {
        id: String,
    },
    SetMcpEnabled {
        id: String,
        enabled: bool,
    },
    ReconnectMcp {
        id: String,
    },
    SetMcpToolEnabled {
        id: String,
        tool: String,
        enabled: bool,
    },
}

impl PhoneConnectionChange {
    pub fn validate(&self) -> Result<(), WireError> {
        let sound = match self {
            Self::ReconnectChannel { channel } => parse_channel(channel).is_some(),
            Self::SetWhatsAppSetting { setting, .. } => {
                matches!(setting.as_str(), "only_self_chat" | "auto_reply_enabled")
            }
            Self::SetTelegramSetting { setting, .. } => {
                matches!(setting.as_str(), "only_owner" | "auto_reply_enabled")
            }
            Self::SetGoogleService { service, .. } => parse_google_service(service).is_some(),
            Self::SetMicrosoftService { service, .. } => parse_microsoft_service(service).is_some(),
            Self::CheckLinks {} | Self::SetNotebookLmPaused { .. } => true,
            Self::CheckStoragePlace { id }
            | Self::SetMcpEnabled { id, .. }
            | Self::ReconnectMcp { id } => is_id(id),
            Self::SetMcpToolEnabled { id, tool, .. } => is_id(id) && is_id(tool),
        };
        if sound { Ok(()) } else { Err(WireError) }
    }
}

pub(super) fn validate(query: &DataQuery) -> Result<(), WireError> {
    let sound = match query {
        DataQuery::ConnectionsSearch { query } => is_query(query),
        DataQuery::ConnectionDetail { connection } => parse_kind(connection).is_some(),
        DataQuery::ConnectionChange { change } => return change.validate(),
        _ => true,
    };
    if sound { Ok(()) } else { Err(WireError) }
}

fn is_id(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_ID_BYTES && !text.chars().any(char::is_control)
}

fn is_query(query: &str) -> bool {
    query.chars().count() <= MAX_QUERY_CHARS && !query.chars().any(char::is_control)
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(most.saturating_sub(1)).collect();
    short.push('…');
    short
}

pub fn parse_kind(slug: &str) -> Option<CatalogueKind> {
    CatalogueKind::ALL
        .into_iter()
        .find(|kind| kind.slug() == slug)
}

pub fn parse_channel(slug: &str) -> Option<ChannelKind> {
    match slug {
        "whatsapp" => Some(ChannelKind::WhatsApp),
        "telegram" => Some(ChannelKind::Telegram),
        _ => None,
    }
}

pub const fn google_service_slug(service: GoogleService) -> &'static str {
    match service {
        GoogleService::Mail => "mail",
        GoogleService::Calendar => "calendar",
        GoogleService::Files => "files",
        GoogleService::Contacts => "contacts",
        GoogleService::Tasks => "tasks",
        GoogleService::NotebookLm => "notebooklm",
    }
}

pub fn parse_google_service(slug: &str) -> Option<GoogleService> {
    GoogleService::ALL
        .into_iter()
        .find(|service| google_service_slug(*service) == slug)
}

pub const fn microsoft_service_slug(service: MicrosoftService) -> &'static str {
    match service {
        MicrosoftService::Mail => "mail",
        MicrosoftService::Calendar => "calendar",
        MicrosoftService::Files => "files",
        MicrosoftService::Contacts => "contacts",
        MicrosoftService::Tasks => "tasks",
        MicrosoftService::Notes => "notes",
        MicrosoftService::SharePoint => "share_point",
        MicrosoftService::Chats => "chats",
        MicrosoftService::Channels => "channels",
        MicrosoftService::Planner => "planner",
    }
}

pub fn parse_microsoft_service(slug: &str) -> Option<MicrosoftService> {
    microsoft::SERVICES
        .iter()
        .map(|info| info.service)
        .find(|service| microsoft_service_slug(*service) == slug)
}

pub const fn phase_slug(phase: LinkPhase) -> &'static str {
    match phase {
        LinkPhase::NotLinked => "not_linked",
        LinkPhase::Working => "working",
        LinkPhase::Linked => "linked",
        LinkPhase::NeedsYou => "needs_you",
    }
}

const fn mcp_phase_slug(phase: McpPhase) -> &'static str {
    match phase {
        McpPhase::Saved => "saved",
        McpPhase::Connecting => "connecting",
        McpPhase::NeedsSignIn => "needs_sign_in",
        McpPhase::NeedsClientDetails => "needs_client_details",
        McpPhase::Connected => "connected",
        McpPhase::Failed => "failed",
        McpPhase::NeedsApproval => "needs_approval",
    }
}

pub const fn computer_only_note(kind: CatalogueKind) -> &'static str {
    match kind {
        CatalogueKind::OnlineAi => {
            "Adding, replacing or removing an API key stays on your computer."
        }
        CatalogueKind::LocalAi => "Downloading or setting up a local AI stays on your computer.",
        CatalogueKind::CompatibleService => {
            "Adding, editing or removing an AI service and its key stays on your computer."
        }
        CatalogueKind::WhatsApp => {
            "Linking with a QR code or phone number, managing trusted chats, and unlinking stay on your computer."
        }
        CatalogueKind::Telegram => {
            "Connecting a bot token, verifying the owner code, and disconnecting stay on your computer."
        }
        CatalogueKind::Google => {
            "Signing in, allowing new Google services, bringing your own client, and disconnecting stay on your computer."
        }
        CatalogueKind::GitHub => {
            "Signing in, pasting a GitHub key, approving changes, and disconnecting stay on your computer."
        }
        CatalogueKind::Microsoft => {
            "Initial setup, signing in, allowing new Microsoft services, and disconnecting stay on your computer."
        }
        CatalogueKind::NotebookLm => {
            "Choosing Personal or Enterprise mode, entering your Google Cloud project ID, signing in, approving deletes or sharing, and disconnecting stay on your computer."
        }
        CatalogueKind::Storage => {
            "Adding, editing, browsing or unlinking storage, and installing MySQL, stay on your computer."
        }
        CatalogueKind::WebAddress => {
            "Adding apps, approving local commands, signing in, renaming and removing servers stay on your computer."
        }
    }
}

fn card_row(card: &CatalogueCard) -> Value {
    json!({
        "kind": card.kind.slug(),
        "group": card.kind.group().slug(),
        "title": card.title,
        "sentence": card.sentence,
        "action": card.action,
        "phase": phase_slug(card.phase),
        "phase_label": card.phase.label(),
    })
}

fn upcoming_row(copy: &UpcomingCopy) -> Value {
    json!({
        "slug": copy.slug,
        "group": copy.group.slug(),
        "title": copy.title,
        "sentence": copy.sentence,
        "status": UpcomingCopy::STATUS,
    })
}

/// Home page payload: counts, Needs you, Your connections, and Add a connection
/// groups with no kind duplicated across sections.
pub fn connections_home(catalogue: &ConnectionCatalogue) -> Value {
    let cards = catalogue.cards();
    let count = |phase: LinkPhase| cards.iter().filter(|card| card.phase == phase).count();
    let linked_count = count(LinkPhase::Linked);
    let needs_you_count = count(LinkPhase::NeedsYou);
    let working_count = count(LinkPhase::Working);
    let available_count = cards
        .len()
        .saturating_sub(linked_count + needs_you_count + working_count);

    let needs_you: Vec<Value> = cards
        .iter()
        .filter(|card| card.phase == LinkPhase::NeedsYou)
        .map(card_row)
        .collect();
    let linked: Vec<Value> = cards
        .iter()
        .filter(|card| matches!(card.phase, LinkPhase::Linked | LinkPhase::Working))
        .map(card_row)
        .collect();
    let groups: Vec<Value> = CatalogueGroup::ALL
        .into_iter()
        .filter_map(|group| {
            let items: Vec<Value> = cards
                .iter()
                .filter(|card| card.kind.group() == group && card.phase == LinkPhase::NotLinked)
                .map(card_row)
                .collect();
            let upcoming: Vec<Value> = UPCOMING
                .iter()
                .filter(|copy| copy.group == group)
                .map(upcoming_row)
                .collect();
            if items.is_empty() && upcoming.is_empty() {
                return None;
            }
            Some(json!({
                "slug": group.slug(),
                "title": group.title(),
                "sentence": group.sentence(),
                "items": items,
                "upcoming": upcoming,
            }))
        })
        .collect();

    json!({
        "summary": {
            "linked": linked_count,
            "needs_you": needs_you_count,
            "working": working_count,
            "available": available_count,
        },
        "needs_you": needs_you,
        "linked": linked,
        "groups": groups,
    })
}

/// Search payload matching desktop `ConnectionCatalogue::search` + `search_upcoming`.
pub fn connections_search(catalogue: &ConnectionCatalogue, query: &str) -> Value {
    let matches: Vec<Value> = catalogue
        .search(query)
        .into_iter()
        .map(|hit| {
            let card = catalogue.card(hit.kind);
            let mut row = card_row(card);
            if let Some(obj) = row.as_object_mut() {
                obj.insert(
                    "because_of".into(),
                    hit.because_of.map_or(Value::Null, |name| {
                        Value::String(cut(&name, MAX_TEXT_CHARS))
                    }),
                );
                obj.insert(
                    "app".into(),
                    hit.app
                        .map_or(Value::Null, |name| Value::String(name.into())),
                );
            }
            row
        })
        .collect();
    let upcoming: Vec<Value> = search_upcoming(query)
        .into_iter()
        .map(upcoming_row)
        .collect();
    json!({
        "query": query.trim(),
        "matches": matches,
        "upcoming": upcoming,
    })
}

/// Extra context needed to build a secret-free detail reply without touching UI.
#[derive(Debug)]
pub struct ConnectionDetailSources<'a> {
    pub catalogue: &'a ConnectionCatalogue,
    pub connections: &'a [ModelConnection],
    pub catalogs: &'a BTreeMap<String, CatalogState>,
    pub whatsapp: &'a WhatsAppStatus,
    pub whatsapp_settings: crate::connections::WhatsAppSettings,
    pub telegram: &'a TelegramStatus,
    pub telegram_settings: crate::connections::TelegramSettings,
    pub waiting_for_reconnect: &'a std::collections::BTreeSet<ChannelKind>,
    pub channel_notice: Option<&'a str>,
    pub google: &'a GoogleConnection,
    pub github: &'a GitHubState,
    pub github_notice: Option<&'a str>,
    pub microsoft: &'a MicrosoftState,
    pub microsoft_notice: Option<&'a str>,
    pub notebooklm: &'a NotebookLmConnection,
    pub storage: &'a StorageBook,
    pub services: &'a [McpService],
    pub services_notice: Option<&'a str>,
    /// Active workflow titles using each MCP service ID (for pause warnings).
    pub active_workflows: &'a BTreeMap<String, Vec<String>>,
}

/// One kind's detail payload, strictly free of secrets, tokens, auth URLs, and raw commands.
pub fn connection_detail(kind: CatalogueKind, sources: &ConnectionDetailSources<'_>) -> Value {
    let card = sources.catalogue.card(kind);
    let (notice, detail) = match kind {
        CatalogueKind::OnlineAi => (
            None,
            providers_detail(sources, "ai_providers", |k| k == ProviderKind::OpenRouter),
        ),
        CatalogueKind::LocalAi => (
            None,
            providers_detail(sources, "local_ai", |k| k == ProviderKind::Ollama),
        ),
        CatalogueKind::CompatibleService => (
            None,
            providers_detail(sources, "ai_providers", |k| {
                matches!(k, ProviderKind::OpenAiCompatible | ProviderKind::Anthropic)
            }),
        ),
        CatalogueKind::WhatsApp => (sources.channel_notice, whatsapp_detail(sources)),
        CatalogueKind::Telegram => (sources.channel_notice, telegram_detail(sources)),
        CatalogueKind::Google => (sources.google.notice.as_deref(), google_detail(sources)),
        CatalogueKind::GitHub => (sources.github_notice, github_detail(sources)),
        CatalogueKind::Microsoft => (sources.microsoft_notice, microsoft_detail(sources)),
        CatalogueKind::NotebookLm => (
            sources.notebooklm.notice.as_deref(),
            notebooklm_detail(sources),
        ),
        CatalogueKind::Storage => (sources.storage.notice.as_deref(), storage_detail(sources)),
        CatalogueKind::WebAddress => (sources.services_notice, mcp_detail(sources)),
    };

    json!({
        "kind": kind.slug(),
        "title": card.title,
        "sentence": card.sentence,
        "phase": phase_slug(card.phase),
        "phase_label": card.phase.label(),
        "notice": notice.map(|text| cut(text, MAX_TEXT_CHARS)),
        "computer_only_note": computer_only_note(kind),
        "detail": detail,
    })
}

fn providers_detail(
    sources: &ConnectionDetailSources<'_>,
    kind_tag: &'static str,
    filter: impl Fn(ProviderKind) -> bool,
) -> Value {
    let providers: Vec<Value> = sources
        .connections
        .iter()
        .filter(|connection| filter(connection.kind))
        .take(MAX_ITEMS)
        .map(|connection| {
            let catalog = sources.catalogs.get(&connection.id);
            let model_count = catalog.map_or(0, |state| state.snapshot.models.len());
            let loading = catalog.is_some_and(|state| state.loading);
            let error = catalog
                .and_then(|state| state.error.as_deref())
                .map(|msg| cut(msg, MAX_TEXT_CHARS));
            let needs_key = connection.authentication != Authentication::None;
            let ready = !needs_key || connection.is_ready();
            json!({
                "id": connection.id,
                "name": cut(&connection.name, MAX_TEXT_CHARS),
                "ready": ready,
                "model_count": model_count,
                "loading": loading,
                "error": error,
            })
        })
        .collect();
    json!({
        "type": kind_tag,
        "providers": providers,
    })
}

fn whatsapp_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let (status, status_label, online, device_name, error) = match sources.whatsapp {
        WhatsAppStatus::Disconnected => ("disconnected", "Not linked", false, None, None),
        WhatsAppStatus::Connecting { .. } => ("connecting", "Connecting…", false, None, None),
        WhatsAppStatus::AwaitingQrScan { .. } => (
            "awaiting_qr",
            "Finish linking on your computer",
            false,
            None,
            None,
        ),
        WhatsAppStatus::VerifyingHandshake { device_label } => (
            "verifying",
            "Finishing up…",
            false,
            Some(cut(device_label, MAX_TEXT_CHARS)),
            None,
        ),
        WhatsAppStatus::Connected { device, online } => (
            "connected",
            if *online { "Linked" } else { "Reconnecting…" },
            *online,
            Some(cut(&device.phone_display, MAX_TEXT_CHARS)),
            None,
        ),
        WhatsAppStatus::Error { message } => (
            "error",
            "Needs you",
            false,
            None,
            Some(cut(message, MAX_TEXT_CHARS)),
        ),
    };
    let linked = matches!(sources.whatsapp, WhatsAppStatus::Connected { .. });
    let waiting = sources
        .waiting_for_reconnect
        .contains(&ChannelKind::WhatsApp);
    json!({
        "type": "whatsapp",
        "status": status,
        "status_label": status_label,
        "online": online,
        "waiting_for_reconnect": waiting,
        "can_reconnect": linked && !online,
        "device_name": device_name,
        "only_self_chat": sources.whatsapp_settings.only_self_chat,
        "auto_reply_enabled": sources.whatsapp_settings.auto_reply_enabled,
        "can_toggle_settings": linked,
        "error": error,
    })
}

fn telegram_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let (status, status_label, online, bot_username, owner_name, error) = match sources.telegram {
        TelegramStatus::Disconnected => ("disconnected", "Not linked", false, None, None, None),
        TelegramStatus::Connecting => ("connecting", "Checking…", false, None, None, None),
        TelegramStatus::AwaitingOwner { bot_username, .. } => (
            "awaiting_owner",
            "Send the code on your computer",
            false,
            Some(cut(bot_username, MAX_TEXT_CHARS)),
            None,
            None,
        ),
        TelegramStatus::Connected {
            bot_username,
            owner_name,
            online,
            ..
        } => (
            "connected",
            if *online { "Linked" } else { "Reconnecting…" },
            *online,
            Some(cut(bot_username, MAX_TEXT_CHARS)),
            Some(cut(owner_name, MAX_TEXT_CHARS)),
            None,
        ),
        TelegramStatus::Error { message } => (
            "error",
            "Needs you",
            false,
            None,
            None,
            Some(cut(message, MAX_TEXT_CHARS)),
        ),
    };
    let linked = matches!(sources.telegram, TelegramStatus::Connected { .. });
    let waiting = sources
        .waiting_for_reconnect
        .contains(&ChannelKind::Telegram);
    json!({
        "type": "telegram",
        "status": status,
        "status_label": status_label,
        "online": online,
        "waiting_for_reconnect": waiting,
        "can_reconnect": linked && !online,
        "bot_username": bot_username,
        "owner_name": owner_name,
        "only_owner": sources.telegram_settings.only_owner,
        "auto_reply_enabled": sources.telegram_settings.auto_reply_enabled,
        "can_toggle_settings": linked,
        "error": error,
    })
}

fn google_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let google = sources.google;
    let identity_only = google.signed_in_without_services();
    let status = match &google.state {
        GoogleState::Loading => "loading",
        GoogleState::Unavailable { .. } => "unavailable",
        GoogleState::NotConnected => "not_connected",
        GoogleState::Connecting { .. } => "connecting",
        GoogleState::Connected(_) => "connected",
        GoogleState::NeedsSignIn(_) => "needs_sign_in",
    };
    let status_label = if identity_only.is_some() {
        "Signed in (identity only)"
    } else {
        google.state.status_label()
    };
    let account = google.state.account();
    let connected = matches!(google.state, GoogleState::Connected(_));
    let services: Vec<Value> = google::SERVICES
        .iter()
        .map(|info| {
            let granted = account.is_some_and(|acc| acc.granted.contains(&info.service));
            let on = account.is_some_and(|acc| acc.is_active(info.service));
            json!({
                "id": google_service_slug(info.service),
                "label": info.label,
                "product": info.product,
                "explanation": info.explanation,
                "granted": granted,
                "on": on,
                // Phones may never initiate browser OAuth consent for ungranted services.
                "can_toggle": connected && granted,
            })
        })
        .collect();
    json!({
        "type": "google",
        "status": status,
        "status_label": status_label,
        "account_name": account.map(|acc| cut(&acc.name, MAX_TEXT_CHARS)),
        "account_email": account
            .map(|acc| cut(&acc.email, MAX_TEXT_CHARS))
            .or_else(|| identity_only.map(|email| cut(email, MAX_TEXT_CHARS))),
        "identity_only": identity_only.is_some(),
        "services": services,
    })
}

fn microsoft_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let status = match sources.microsoft {
        MicrosoftState::Loading => "loading",
        MicrosoftState::NeedsSetup => "needs_setup",
        MicrosoftState::NotConnected => "not_connected",
        MicrosoftState::Connecting { .. } => "connecting",
        MicrosoftState::Connected(_) => "connected",
        MicrosoftState::NeedsSignIn(_) => "needs_sign_in",
    };
    let account = sources.microsoft.account();
    let connected = matches!(sources.microsoft, MicrosoftState::Connected(_));
    let services: Vec<Value> = microsoft::SERVICES
        .iter()
        .map(|info| {
            let granted = account.is_some_and(|acc| acc.granted.contains(&info.service));
            let on = account.is_some_and(|acc| acc.active(info.service));
            json!({
                "id": microsoft_service_slug(info.service),
                "label": info.label,
                "explanation": info.explanation,
                "organization_only": info.organization_only,
                "admin_consent": info.admin_consent,
                "granted": granted,
                "on": on,
                // Phones may never initiate browser OAuth consent for ungranted services.
                "can_toggle": connected && granted,
            })
        })
        .collect();
    json!({
        "type": "microsoft",
        "status": status,
        "status_label": sources.microsoft.status_label(),
        "account_name": account.map(|acc| cut(&acc.name, MAX_TEXT_CHARS)),
        "account_email": account.map(|acc| cut(&acc.email, MAX_TEXT_CHARS)),
        "services": services,
    })
}

fn github_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let status = match sources.github {
        GitHubState::Loading => "loading",
        GitHubState::NotConnected => "not_connected",
        GitHubState::Connecting { .. } => "connecting",
        GitHubState::CheckingKey => "checking_key",
        GitHubState::Connected(_) => "connected",
        GitHubState::NeedsSignIn(_) => "needs_sign_in",
    };
    let account = sources.github.account();
    json!({
        "type": "github",
        "status": status,
        "status_label": sources.github.status_label(),
        "account_name": account.map(|acc| cut(&acc.name, MAX_TEXT_CHARS)),
        "account_login": account.map(|acc| cut(&acc.login, MAX_TEXT_CHARS)),
    })
}

fn notebooklm_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let nlm = sources.notebooklm;
    let status = match &nlm.state {
        NotebookLmState::Loading => "loading",
        NotebookLmState::Unavailable { .. } => "unavailable",
        NotebookLmState::NotConnected => "not_connected",
        NotebookLmState::Connecting { .. } => "connecting",
        NotebookLmState::Connected(_) => "connected",
        NotebookLmState::NeedsSignIn(_) => "needs_sign_in",
    };
    let account = nlm.state.account();
    let mode = account.map_or(nlm.settings.mode, |acc| acc.mode);
    let location = account.map_or(nlm.settings.location, |acc| acc.location);
    let read_only = account.map_or(nlm.settings.read_only, |acc| acc.read_only);
    let include_drive = account.map_or(nlm.settings.include_drive, |acc| acc.include_drive);
    let paused = account.map_or(nlm.settings.paused, |acc| acc.paused);
    let connected = matches!(nlm.state, NotebookLmState::Connected(_));
    let capabilities: Vec<&str> = match mode {
        NotebookLmMode::Personal => vec![
            "List, create, inspect and rename notebooks",
            "Add web, text and file sources (up to 200 MiB)",
            "Inspect source processing status",
        ],
        NotebookLmMode::Enterprise => vec![
            "List, create, inspect and delete notebooks (with Allow)",
            "Add web, text, file, YouTube and Drive sources",
            "Share notebooks and manage roles (with Allow)",
            "Generate and delete Audio Overviews",
            "Ask questions across notebook sources",
        ],
    };
    json!({
        "type": "notebooklm",
        "status": status,
        "status_label": nlm.state.status_label(),
        "mode": mode.slug(),
        "mode_label": mode.label(),
        "location": location.slug(),
        "location_label": location.label(),
        "read_only": read_only,
        "include_drive": include_drive,
        "paused": paused,
        "can_toggle_pause": connected,
        "account_name": account.map(|acc| cut(&acc.name, MAX_TEXT_CHARS)),
        "account_email": account.map(|acc| cut(&acc.email, MAX_TEXT_CHARS)),
        "capabilities": capabilities,
    })
}

fn storage_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let local_databases: Vec<Value> = LocalDatabase::ALL
        .into_iter()
        .map(|database| {
            let id = database.service_id();
            let service = sources.services.iter().find(|item| item.id == id);
            let installed = service.is_some();
            let enabled = service.is_some_and(|item| item.enabled);
            let phase = service.map_or("not_set_up", |item| {
                if item.enabled {
                    mcp_phase_slug(item.phase)
                } else {
                    "paused"
                }
            });
            let phase_label = service.map_or("Not set up", McpService::label);
            // Phones may only pause or resume an already-installed approved database.
            let can_toggle = service.is_some_and(|item| item.phase != McpPhase::NeedsApproval);
            json!({
                "id": id,
                "slug": database.slug(),
                "name": database.name(),
                "description": database.description(),
                "available": database.available(),
                "installed": installed,
                "enabled": enabled,
                "phase": phase,
                "phase_label": phase_label,
                "can_toggle": can_toggle,
            })
        })
        .collect();
    let places: Vec<Value> = sources
        .storage
        .places
        .iter()
        .take(MAX_ITEMS)
        .map(|view| {
            let place = &view.place;
            let status = if view.has_secret {
                sources.storage.status_of(&place.id)
            } else {
                &PlaceStatus::Problem(
                    "Sovra has no sign-in for this place. Edit it on your computer.".to_owned(),
                )
            };
            let (status_slug, problem) = match status {
                PlaceStatus::Unchecked => ("unchecked", None),
                PlaceStatus::Checking => ("checking", None),
                PlaceStatus::Works => ("works", None),
                PlaceStatus::Problem(msg) => ("problem", Some(cut(msg, MAX_TEXT_CHARS))),
            };
            json!({
                "id": place.id,
                "name": cut(&place.name, MAX_TEXT_CHARS),
                "service_label": place.service.label(),
                "summary": cut(&place.summary(), MAX_TEXT_CHARS),
                "allow_saving": place.allow_saving,
                "has_secret": view.has_secret,
                "status": status_slug,
                "status_label": status.label(),
                "problem": problem,
                "can_check": view.has_secret,
            })
        })
        .collect();
    json!({
        "type": "storage",
        "loaded": sources.storage.loaded,
        "local_databases": local_databases,
        "places": places,
    })
}

fn mcp_detail(sources: &ConnectionDetailSources<'_>) -> Value {
    let mut working = 0usize;
    let mut needs_you = 0usize;
    let mut paused = 0usize;
    let mut ordered: Vec<&McpService> = sources.services.iter().collect();
    ordered.sort_by_key(|service| {
        if service.enabled {
            u8::from(!service.needs_person())
        } else {
            2
        }
    });
    for service in &ordered {
        if !service.enabled {
            paused += 1;
        } else if service.phase == McpPhase::Connected {
            working += 1;
        } else if service.needs_person() {
            needs_you += 1;
        }
    }
    let services: Vec<Value> = ordered
        .into_iter()
        .take(MAX_ITEMS)
        .map(|service| {
            let transport = match service.transport {
                McpTransport::Web => "web",
                McpTransport::Program { .. } => "program",
            };
            let can_toggle = service.phase != McpPhase::NeedsApproval;
            let can_reconnect = service.enabled
                && matches!(
                    service.phase,
                    McpPhase::Connected | McpPhase::Failed | McpPhase::Saved
                );
            let tools: Vec<Value> = service
                .tools
                .iter()
                .take(MAX_TOOLS)
                .map(|tool| {
                    json!({
                        "name": cut(&tool.name, MAX_ID_BYTES),
                        "title": cut(&tool.title, MAX_TEXT_CHARS),
                        "description": cut(&tool.description, MAX_TEXT_CHARS),
                        "enabled": service.tool_is_on(&tool.name),
                    })
                })
                .collect();
            let used_by_active_workflows: Vec<String> = sources
                .active_workflows
                .get(&service.id)
                .into_iter()
                .flatten()
                .take(MAX_WORKFLOW_NAMES)
                .map(|title| cut(title, MAX_TEXT_CHARS))
                .collect();
            json!({
                "id": service.id,
                "name": cut(&service.name, MAX_TEXT_CHARS),
                "transport": transport,
                "enabled": service.enabled,
                "phase": mcp_phase_slug(service.phase),
                "phase_label": service.label(),
                "message": (service.enabled && service.phase != McpPhase::Connected && service.phase != McpPhase::NeedsApproval && !service.message.is_empty())
                    .then(|| cut(&service.message, MAX_TEXT_CHARS)),
                "can_toggle": can_toggle,
                "can_reconnect": can_reconnect,
                "tools_on": service.tools_on(),
                "tools_total": service.tools.len(),
                "tools": tools,
                "used_by_active_workflows": used_by_active_workflows,
            })
        })
        .collect();
    json!({
        "type": "mcp",
        "summary": {
            "working": working,
            "needs_you": needs_you,
            "paused": paused,
            "total": sources.services.len(),
        },
        "services": services,
    })
}

/// Reply to a safe mutation requested by a paired phone.
pub fn changed(message: &str) -> Value {
    json!({ "ok": true, "message": message })
}

#[cfg(test)]
#[path = "connections_tests.rs"]
mod tests;
