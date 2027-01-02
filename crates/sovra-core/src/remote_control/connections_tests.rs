//! Connections on a paired phone: fixture parity and validation rules.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::Timestamp;
use crate::connection_catalogue::{CatalogueSources, catalogue_from};
use crate::connections::{LinkedDevice, WhatsAppSettings};
use crate::github::GitHubState;
use crate::google::GoogleAccount;
use crate::mcp::{McpToolInfo, ToolAccess, WorkflowAccess};
use crate::microsoft::MicrosoftAccount;
use crate::models::{CatalogSnapshot, ModelConnection};
use crate::notebooklm::{NotebookLmAccount, NotebookLmConnection, NotebookLmMode};
use crate::remote_control::{RemoteOperation, RemoteRequest, phone_fixtures::is_the_example};
use crate::storage::{PlaceView, StoragePlace, StorageService};

fn request(sequence: u32, query: DataQuery) -> RemoteRequest {
    RemoteRequest {
        version: 1,
        operation: RemoteOperation::Data {
            generation: crate::group::DeviceId([1; 32]),
            session: crate::group::DeviceId([3; 32]),
            sequence,
            query,
        },
    }
}

fn sample_whatsapp() -> WhatsAppStatus {
    WhatsAppStatus::Connected {
        device: LinkedDevice {
            phone_display: "+1 555-0142".into(),
            device_jid: "15550142:1@s.whatsapp.net".into(),
            companion_name: "Sovra".into(),
            linked_at: Timestamp(10_000),
        },
        online: true,
    }
}

fn sample_google() -> GoogleConnection {
    GoogleConnection {
        state: GoogleState::Connected(GoogleAccount {
            email: "sam@example.com".into(),
            name: "Sam Lee".into(),
            granted: BTreeSet::from([GoogleService::Mail, GoogleService::Calendar]),
            turned_off: BTreeSet::from([GoogleService::Calendar]),
        }),
        sign_in_email: None,
        notice: None,
    }
}

fn sample_storage() -> StorageBook {
    let mut book = StorageBook {
        loaded: true,
        ..StorageBook::default()
    };
    let place = StoragePlace {
        id: "place-1".into(),
        name: "Family photos".into(),
        bucket: "family-photos".into(),
        region: "auto".into(),
        ..StoragePlace::new(StorageService::CloudflareR2)
    };
    book.places.push(PlaceView {
        place,
        has_secret: true,
    });
    book.status.insert("place-1".into(), PlaceStatus::Works);
    book
}

fn sample_services() -> Vec<McpService> {
    vec![McpService {
        id: "notion-1".into(),
        name: "Notion".into(),
        address: "https://mcp.notion.com/mcp".into(),
        phase: McpPhase::Connected,
        message: String::new(),
        tools: vec![McpToolInfo {
            name: "search_pages".into(),
            title: "Search pages".into(),
            description: "Find pages in your Notion workspace.".into(),
            input_schema: Value::Null,
            access: ToolAccess::Reads,
        }],
        transport: McpTransport::Web,
        enabled: true,
        disabled_tools: vec![],
        header_names: vec![],
        workflows: WorkflowAccess::default(),
    }]
}

#[test]
fn connection_queries_validate_and_reject_bad_inputs() {
    assert!(DataQuery::Connections {}.validate().is_ok());
    assert!(
        DataQuery::ConnectionsSearch {
            query: "gmail".into()
        }
        .validate()
        .is_ok()
    );
    assert!(
        DataQuery::ConnectionsSearch {
            query: "bad\nline".into()
        }
        .validate()
        .is_err()
    );
    assert!(
        DataQuery::ConnectionDetail {
            connection: "whatsapp".into()
        }
        .validate()
        .is_ok()
    );
    assert!(
        DataQuery::ConnectionDetail {
            connection: "unknown".into()
        }
        .validate()
        .is_err()
    );
    for ok in [
        PhoneConnectionChange::CheckLinks {},
        PhoneConnectionChange::ReconnectChannel {
            channel: "whatsapp".into(),
        },
        PhoneConnectionChange::SetWhatsAppSetting {
            setting: "only_self_chat".into(),
            on: true,
        },
        PhoneConnectionChange::SetTelegramSetting {
            setting: "auto_reply_enabled".into(),
            on: false,
        },
        PhoneConnectionChange::SetGoogleService {
            service: "mail".into(),
            on: false,
        },
        PhoneConnectionChange::SetMicrosoftService {
            service: "share_point".into(),
            on: true,
        },
        PhoneConnectionChange::SetNotebookLmPaused { paused: true },
        PhoneConnectionChange::CheckStoragePlace {
            id: "place-1".into(),
        },
        PhoneConnectionChange::SetMcpEnabled {
            id: "notion-1".into(),
            enabled: false,
        },
        PhoneConnectionChange::ReconnectMcp {
            id: "notion-1".into(),
        },
        PhoneConnectionChange::SetMcpToolEnabled {
            id: "notion-1".into(),
            tool: "search_pages".into(),
            enabled: false,
        },
    ] {
        assert!(ok.validate().is_ok(), "{ok:?}");
    }
    for bad in [
        PhoneConnectionChange::ReconnectChannel {
            channel: "slack".into(),
        },
        PhoneConnectionChange::SetWhatsAppSetting {
            setting: "disconnect".into(),
            on: true,
        },
        PhoneConnectionChange::SetGoogleService {
            service: "youtube".into(),
            on: true,
        },
        PhoneConnectionChange::CheckStoragePlace { id: String::new() },
        PhoneConnectionChange::SetMcpToolEnabled {
            id: "notion-1".into(),
            tool: "bad\0tool".into(),
            enabled: true,
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn connections_match_phone_fixtures_and_never_leak_secrets() {
    let connections = vec![ModelConnection::new("openrouter", ProviderKind::OpenRouter)];
    let mut catalogs = BTreeMap::new();
    catalogs.insert(
        "openrouter".into(),
        CatalogState {
            snapshot: CatalogSnapshot::default(),
            loading: false,
            error: Some("Your key stopped working.".into()),
            cached: false,
        },
    );
    let whatsapp = sample_whatsapp();
    let telegram = TelegramStatus::Disconnected;
    let google = sample_google();
    let github = GitHubState::NotConnected;
    let microsoft = MicrosoftState::Connected(MicrosoftAccount::default());
    let notebooklm = NotebookLmConnection {
        state: NotebookLmState::Connected(NotebookLmAccount {
            email: "sam@example.com".into(),
            name: "Sam Lee".into(),
            mode: NotebookLmMode::Enterprise,
            project_id: "123456789012".into(),
            ..Default::default()
        }),
        ..NotebookLmConnection::default()
    };
    let storage = sample_storage();
    let services = sample_services();
    let probed = BTreeMap::new();
    let catalogue = catalogue_from(&CatalogueSources {
        connections: &connections,
        catalogs: &catalogs,
        whatsapp: &whatsapp,
        telegram: &telegram,
        google: &google.state,
        github: &github,
        microsoft: &microsoft,
        notebooklm: &notebooklm.state,
        storage: &storage,
        services: &services,
        probed: &probed,
    });
    let waiting = BTreeSet::new();
    let mut active_workflows = BTreeMap::new();
    active_workflows.insert("notion-1".into(), vec!["Morning digest".into()]);
    let detail_sources = ConnectionDetailSources {
        catalogue: &catalogue,
        connections: &connections,
        catalogs: &catalogs,
        whatsapp: &whatsapp,
        whatsapp_settings: WhatsAppSettings::default(),
        telegram: &telegram,
        telegram_settings: crate::connections::TelegramSettings::default(),
        waiting_for_reconnect: &waiting,
        channel_notice: None,
        google: &google,
        github: &github,
        github_notice: None,
        microsoft: &microsoft,
        microsoft_notice: None,
        notebooklm: &notebooklm,
        storage: &storage,
        services: &services,
        services_notice: None,
        active_workflows: &active_workflows,
    };

    is_the_example(
        "connections-home-request.json",
        &serde_json::to_value(request(1, DataQuery::Connections {})).unwrap(),
    );
    is_the_example(
        "connections-home-response.json",
        &connections_home(&catalogue),
    );
    is_the_example(
        "connections-search-request.json",
        &serde_json::to_value(request(
            2,
            DataQuery::ConnectionsSearch {
                query: "gmail".into(),
            },
        ))
        .unwrap(),
    );
    is_the_example(
        "connections-search-response.json",
        &connections_search(&catalogue, "gmail"),
    );
    is_the_example(
        "connections-detail-request.json",
        &serde_json::to_value(request(
            3,
            DataQuery::ConnectionDetail {
                connection: "google".into(),
            },
        ))
        .unwrap(),
    );
    is_the_example(
        "connections-detail-whatsapp-response.json",
        &connection_detail(CatalogueKind::WhatsApp, &detail_sources),
    );
    let google_detail = connection_detail(CatalogueKind::Google, &detail_sources);
    assert_eq!(google_detail["detail"]["services"][0]["can_toggle"], true);
    assert_eq!(google_detail["detail"]["services"][2]["can_toggle"], false);
    is_the_example("connections-detail-google-response.json", &google_detail);
    is_the_example(
        "connections-detail-notebooklm-response.json",
        &connection_detail(CatalogueKind::NotebookLm, &detail_sources),
    );
    is_the_example(
        "connections-detail-mcp-response.json",
        &connection_detail(CatalogueKind::WebAddress, &detail_sources),
    );
    is_the_example(
        "connections-detail-storage-response.json",
        &connection_detail(CatalogueKind::Storage, &detail_sources),
    );
    is_the_example(
        "connections-change-check-request.json",
        &serde_json::to_value(request(
            4,
            DataQuery::ConnectionChange {
                change: PhoneConnectionChange::CheckLinks {},
            },
        ))
        .unwrap(),
    );
    is_the_example(
        "connections-change-toggle-request.json",
        &serde_json::to_value(request(
            5,
            DataQuery::ConnectionChange {
                change: PhoneConnectionChange::SetGoogleService {
                    service: "mail".into(),
                    on: false,
                },
            },
        ))
        .unwrap(),
    );
    is_the_example(
        "connections-change-response.json",
        &changed("Updated Google service."),
    );

    // Ensure secret-bearing fields never appear in any detail payload.
    for kind in CatalogueKind::ALL {
        let json_text = connection_detail(kind, &detail_sources).to_string();
        assert!(!json_text.contains("device_jid"), "{kind:?}");
        assert!(!json_text.contains("base_url"), "{kind:?}");
        assert!(!json_text.contains("client_secret"), "{kind:?}");
        assert!(!json_text.contains("oauth2"), "{kind:?}");
    }
}

#[test]
fn unapproved_mcp_programs_cannot_be_toggled_from_a_phone() {
    let services = vec![McpService {
        id: "local-1".into(),
        name: "Untrusted tool".into(),
        address: "npx some-pkg".into(),
        phase: McpPhase::NeedsApproval,
        transport: McpTransport::Program {
            command: "npx".into(),
            args: vec!["some-pkg".into()],
            env_names: vec!["SECRET_KEY".into()],
            working_dir: None,
        },
        enabled: true,
        ..McpService::default()
    }];
    let catalogs = BTreeMap::new();
    let probed = BTreeMap::new();
    let google = GoogleConnection::default();
    let notebooklm = NotebookLmConnection::default();
    let storage = StorageBook::default();
    let catalogue = catalogue_from(&CatalogueSources {
        connections: &[],
        catalogs: &catalogs,
        whatsapp: &WhatsAppStatus::Disconnected,
        telegram: &TelegramStatus::Disconnected,
        google: &google.state,
        github: &GitHubState::NotConnected,
        microsoft: &MicrosoftState::NotConnected,
        notebooklm: &notebooklm.state,
        storage: &storage,
        services: &services,
        probed: &probed,
    });
    let waiting = BTreeSet::new();
    let active = BTreeMap::new();
    let sources = ConnectionDetailSources {
        catalogue: &catalogue,
        connections: &[],
        catalogs: &catalogs,
        whatsapp: &WhatsAppStatus::Disconnected,
        whatsapp_settings: WhatsAppSettings::default(),
        telegram: &TelegramStatus::Disconnected,
        telegram_settings: crate::connections::TelegramSettings::default(),
        waiting_for_reconnect: &waiting,
        channel_notice: None,
        google: &google,
        github: &GitHubState::NotConnected,
        github_notice: None,
        microsoft: &MicrosoftState::NotConnected,
        microsoft_notice: None,
        notebooklm: &notebooklm,
        storage: &storage,
        services: &services,
        services_notice: None,
        active_workflows: &active,
    };
    let detail = connection_detail(CatalogueKind::WebAddress, &sources);
    assert_eq!(detail["detail"]["services"][0]["can_toggle"], false);
    assert_eq!(detail["detail"]["services"][0]["can_reconnect"], false);
    assert!(!detail.to_string().contains("SECRET_KEY"));
    assert!(!detail.to_string().contains("npx some-pkg"));
}
