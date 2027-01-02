//! Runtime tests for paired-phone Connections: event observation, secret-free
//! replies, and strict enforcement of every computer-only security boundary.

use std::collections::BTreeSet;

use sovra_core::auth::{AuthEvent, AuthProvider, AuthSession};
use sovra_core::connections::{ConnectionEvent, LinkedDevice, WhatsAppStatus};
use sovra_core::google::{GoogleAccount, GoogleCommand, GoogleEvent, GoogleService, GoogleState};
use sovra_core::mcp::{McpCommand, McpEvent, McpPhase, McpService, McpToolInfo, McpTransport};
use sovra_core::microsoft::{
    MicrosoftAccount, MicrosoftCommand, MicrosoftEvent, MicrosoftService, MicrosoftState,
};
use sovra_core::remote_control::{DataQuery, ErrorCode, PhoneConnectionChange, RemoteResponse};
use sovra_core::storage::{PlaceView, StorageCommand, StorageEvent, StoragePlace, StorageService};
use sovra_core::{Command, Event, Timestamp};

use super::super::connections::PhoneConnections;

#[tokio::test]
async fn enforces_security_boundaries_and_dispatches_safe_commands() {
    let (tx, rx) = async_channel::bounded::<Command>(16);
    let phone = PhoneConnections::new(None, tx);

    // Observe Google identity-only sign-in via AuthEvent.
    phone.observe_event(&Event::Auth(AuthEvent::Loaded {
        session: Some(AuthSession {
            account_id: "acc-1".into(),
            email: "sam@example.com".into(),
            full_name: "Sam".into(),
            provider: AuthProvider::Google,
            signed_in_at: Timestamp(1),
        }),
        has_accounts: true,
        google_ready: true,
    }));
    phone.observe_event(&Event::Google(GoogleEvent::Changed(
        GoogleState::NotConnected,
    )));
    let home = phone.answer(&DataQuery::Connections {}).await.unwrap();
    let RemoteResponse::Result { value } = home else {
        panic!("expected result");
    };
    assert_eq!(value["summary"]["linked"], 1);
    assert_eq!(value["linked"][0]["kind"], "google");

    // Attempting to toggle a Google service before connection is refused.
    let refused = phone
        .answer(&DataQuery::ConnectionChange {
            change: PhoneConnectionChange::SetGoogleService {
                service: "mail".into(),
                on: true,
            },
        })
        .await
        .unwrap();
    assert!(matches!(
        refused,
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));

    // Connected Google: granted service toggles, ungranted service is refused.
    phone.observe_event(&Event::Google(GoogleEvent::Changed(
        GoogleState::Connected(GoogleAccount {
            email: "sam@example.com".into(),
            name: "Sam".into(),
            granted: BTreeSet::from([GoogleService::Mail]),
            turned_off: BTreeSet::new(),
        }),
    )));
    let denied_ungranted = phone
        .answer(&DataQuery::ConnectionChange {
            change: PhoneConnectionChange::SetGoogleService {
                service: "files".into(),
                on: true,
            },
        })
        .await
        .unwrap();
    assert!(matches!(
        denied_ungranted,
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    let allowed = phone
        .answer(&DataQuery::ConnectionChange {
            change: PhoneConnectionChange::SetGoogleService {
                service: "mail".into(),
                on: false,
            },
        })
        .await
        .unwrap();
    assert!(matches!(allowed, RemoteResponse::Result { .. }));
    assert_eq!(
        rx.try_recv().unwrap(),
        Command::Google(GoogleCommand::SetService {
            service: GoogleService::Mail,
            on: false
        })
    );

    // Microsoft follows the exact same granted-only rule.
    phone.observe_event(&Event::Microsoft(MicrosoftEvent::Changed(
        MicrosoftState::Connected(MicrosoftAccount {
            id: "ms-1".into(),
            name: "Sam".into(),
            email: "sam@contoso.com".into(),
            granted: BTreeSet::from([MicrosoftService::Calendar]),
            turned_off: BTreeSet::new(),
        }),
    )));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::SetMicrosoftService {
                    service: "mail".into(),
                    on: true
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::SetMicrosoftService {
                    service: "calendar".into(),
                    on: false
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Result { .. }
    ));
    assert_eq!(
        rx.try_recv().unwrap(),
        Command::Microsoft(MicrosoftCommand::SetService {
            service: MicrosoftService::Calendar,
            on: false
        })
    );

    // Unapproved local MCP program cannot be enabled, paused or reconnected.
    phone.observe_event(&Event::Mcp(McpEvent::Upsert(McpService {
        id: "unapproved".into(),
        name: "Local tool".into(),
        address: "npx evil".into(),
        phase: McpPhase::NeedsApproval,
        transport: McpTransport::Program {
            command: "npx".into(),
            args: vec!["evil".into()],
            env_names: vec![],
            working_dir: None,
        },
        enabled: true,
        ..McpService::default()
    })));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::SetMcpEnabled {
                    id: "unapproved".into(),
                    enabled: true
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::ReconnectMcp {
                    id: "unapproved".into()
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));

    // Connected MCP service allows pausing, reconnecting, and toggling known tools only.
    phone.observe_event(&Event::Mcp(McpEvent::Upsert(McpService {
        id: "notion".into(),
        name: "Notion".into(),
        address: "https://mcp.notion.com/mcp".into(),
        phase: McpPhase::Connected,
        tools: vec![McpToolInfo {
            name: "search".into(),
            title: "Search".into(),
            description: "Search pages".into(),
            input_schema: serde_json::Value::Null,
            access: sovra_core::mcp::ToolAccess::Reads,
        }],
        transport: McpTransport::Web,
        enabled: true,
        ..McpService::default()
    })));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::SetMcpToolEnabled {
                    id: "notion".into(),
                    tool: "unknown_tool".into(),
                    enabled: false
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::SetMcpToolEnabled {
                    id: "notion".into(),
                    tool: "search".into(),
                    enabled: false
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Result { .. }
    ));
    assert_eq!(
        rx.try_recv().unwrap(),
        Command::Mcp(McpCommand::SetToolEnabled {
            id: "notion".into(),
            tool: "search".into(),
            enabled: false
        })
    );

    // Storage place check only works when a secret is present.
    phone.observe_event(&Event::Storage(StorageEvent::Places(vec![
        PlaceView {
            place: StoragePlace {
                id: "p1".into(),
                name: "Photos".into(),
                ..StoragePlace::new(StorageService::CloudflareR2)
            },
            has_secret: true,
        },
        PlaceView {
            place: StoragePlace {
                id: "p2".into(),
                name: "Backup".into(),
                ..StoragePlace::new(StorageService::BackblazeB2)
            },
            has_secret: false,
        },
    ])));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::CheckStoragePlace { id: "p2".into() }
            })
            .await
            .unwrap(),
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::CheckStoragePlace { id: "p1".into() }
            })
            .await
            .unwrap(),
        RemoteResponse::Result { .. }
    ));
    assert_eq!(
        rx.try_recv().unwrap(),
        Command::Storage(StorageCommand::Check { id: "p1".into() })
    );

    // Disconnected channel refuses reconnect; connected channel allows it.
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::ReconnectChannel {
                    channel: "whatsapp".into()
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    phone.observe_event(&Event::Connections(ConnectionEvent::StatusChanged(
        WhatsAppStatus::Connected {
            device: LinkedDevice {
                phone_display: "+1 555-0142".into(),
                device_jid: "15550142@s.whatsapp.net".into(),
                companion_name: "Sovra".into(),
                linked_at: Timestamp(1),
            },
            online: false,
        },
    )));
    assert!(matches!(
        phone
            .answer(&DataQuery::ConnectionChange {
                change: PhoneConnectionChange::ReconnectChannel {
                    channel: "whatsapp".into()
                }
            })
            .await
            .unwrap(),
        RemoteResponse::Result { .. }
    ));
    assert_eq!(
        rx.try_recv().unwrap(),
        Command::Connections(sovra_core::connections::ConnectionCommand::Reconnect {
            channel: sovra_core::connections::ChannelKind::WhatsApp
        })
    );
}
