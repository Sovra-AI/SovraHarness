use super::*;
use sovra_core::plugins::{
    WorkspaceAction, WorkspaceCommand, WorkspaceEvent, WorkspaceOutcome, WorkspaceRequest,
};

fn installed_workspace() -> (Arc<Store>, String) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugin-workspaces/project-board");
    let manifest =
        std::fs::read(root.join("sovra-workspace.json")).expect("checked-in workspace manifest");
    let parsed = sovra_core::plugins::WorkspaceManifest::parse(&manifest)
        .expect("valid checked-in workspace manifest");
    let snapshot = sovra_core::plugins::RepositorySnapshot {
        repository: sovra_core::plugins::GitHubRepository::parse("example/project-board")
            .expect("valid fixture repository name"),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        description: None,
        skills: Vec::new(),
        manifests: vec![(
            sovra_core::plugins::WORKSPACE_MANIFEST_PATH.into(),
            manifest,
        )],
        module: None,
        left_out: Vec::new(),
        workspace_assets: parsed
            .assets
            .keys()
            .map(|path| {
                (
                    path.clone(),
                    std::fs::read_to_string(root.join(path)).expect("checked-in workspace asset"),
                )
            })
            .collect(),
    };
    let (entry, bytes, pin) = snapshot.package().expect("verified fixture package");
    let id = entry.id.clone();
    let store = Arc::new(Store::default());
    store
        .cache(&entry, &bytes)
        .expect("cache verified fixture package");
    store
        .library
        .lock()
        .expect("fixture library lock")
        .installed
        .push(sovra_core::plugins::InstalledPlugin {
            entry,
            catalog_url: snapshot.repository.web_url(),
            enabled: true,
            github: Some(pin),
        });
    (store, id)
}

pub(super) async fn open(client: &Client, id: &str) -> u64 {
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Open {
                request_id: 1,
                plugin_id: id.into(),
            },
        )))
        .expect("workspace open command accepted");
    until(client, |event| {
        matches!(event, PluginEvent::Workspace(WorkspaceEvent::Opened { .. }))
    })
    .await
    .into_iter()
    .find_map(|event| {
        if let Event::Plugins(PluginEvent::Workspace(WorkspaceEvent::Opened { session, .. })) =
            event
        {
            Some(session)
        } else {
            None
        }
    })
    .expect("workspace opened event returned a session")
}

pub(super) async fn action(
    client: &Client,
    session: u64,
    request_id: u32,
    action: WorkspaceAction,
) -> WorkspaceOutcome {
    let message = serde_json::to_string(&WorkspaceRequest {
        version: 1,
        request_id,
        action,
    })
    .expect("fixture request serializes");
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Request { session, message },
        )))
        .expect("workspace action command accepted");
    until(client, |event| matches!(event, PluginEvent::Workspace(WorkspaceEvent::Replied { session: found, reply }) if *found == session && reply.request_id == request_id)).await.into_iter().find_map(|event| {
        if let Event::Plugins(PluginEvent::Workspace(WorkspaceEvent::Replied { reply, .. })) = event { Some(reply.outcome) } else { None }
    }).expect("matching workspace reply returned an outcome")
}

#[tokio::test]
async fn workspace_saves_reopens_and_rejects_stale_views_and_foreign_tools() {
    let (store, id) = installed_workspace();
    let client = github_client(store.clone(), "http://127.0.0.1:1");
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    let first = open(&client, &id).await;
    assert_eq!(
        action(&client, first, 1, WorkspaceAction::ReadState {}).await,
        WorkspaceOutcome::Ok {
            value: serde_json::json!({"revision":0,"value":{}})
        }
    );
    let value = serde_json::json!({"draft":"Keep this"});
    assert_eq!(
        action(
            &client,
            first,
            2,
            WorkspaceAction::SaveState {
                expected_revision: 0,
                value: value.clone()
            }
        )
        .await,
        WorkspaceOutcome::Ok {
            value: serde_json::json!({"revision":1,"value":value})
        }
    );
    let second = open(&client, &id).await;
    assert!(matches!(
        action(
            &client,
            second,
            1,
            WorkspaceAction::SaveState {
                expected_revision: 0,
                value: serde_json::json!({})
            }
        )
        .await,
        WorkspaceOutcome::Error { .. }
    ));
    assert!(matches!(
        action(
            &client,
            second,
            2,
            WorkspaceAction::CallTool {
                name: "delete_everything".into(),
                arguments: serde_json::json!({})
            }
        )
        .await,
        WorkspaceOutcome::Error { .. }
    ));
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Close { session: first },
        )))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Workspace(WorkspaceEvent::Closed { session, .. }) if *session == first)).await;
    assert_eq!(store.workspace_data(&id, 1).unwrap().value, value);
    assert_eq!(
        action(&client, second, 3, WorkspaceAction::ReadState {}).await,
        WorkspaceOutcome::Ok {
            value: serde_json::json!({"revision":1,"value":value})
        }
    );
}

#[tokio::test]
async fn disabling_a_plugin_closes_its_sessions_and_keeps_data() {
    let (store, id) = installed_workspace();
    let client = github_client(store.clone(), "http://127.0.0.1:1");
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    let session = open(&client, &id).await;
    action(
        &client,
        session,
        1,
        WorkspaceAction::SaveState {
            expected_revision: 0,
            value: serde_json::json!({"note":"keep"}),
        },
    )
    .await;
    client
        .send(Command::Plugins(PluginCommand::SetEnabled {
            id: id.clone(),
            enabled: false,
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Workspace(WorkspaceEvent::Closed { session: found, .. }) if *found == session)).await;
    until(&client, |event| matches!(event, PluginEvent::Loaded(library) if library.installed.iter().any(|plugin| plugin.entry.id == id && !plugin.enabled))).await;
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Open {
                request_id: 1,
                plugin_id: id.clone(),
            },
        )))
        .unwrap();
    until(&client, |event| {
        matches!(event, PluginEvent::Workspace(WorkspaceEvent::Error { .. }))
    })
    .await;
    assert_eq!(
        store.workspace_data(&id, 1).unwrap().value,
        serde_json::json!({"note":"keep"})
    );
}

#[tokio::test]
async fn unknown_bridge_fields_close_the_session_without_writing() {
    let (store, id) = installed_workspace();
    let client = github_client(store.clone(), "http://127.0.0.1:1");
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    let session = open(&client, &id).await;
    client.send(Command::Plugins(PluginCommand::Workspace(WorkspaceCommand::Request { session, message: r#"{"version":1,"request_id":1,"plugin_id":"another-plugin","action":{"type":"save_state","expected_revision":0,"value":{"bad":true}}}"#.into() }))).unwrap();
    until(&client, |event| matches!(event, PluginEvent::Workspace(WorkspaceEvent::Closed { session: found, .. }) if *found == session)).await;
    assert_eq!(store.workspace_data(&id, 1).unwrap().revision, 0);
}

#[tokio::test]
async fn bundled_workspace_stays_off_until_its_exact_package_is_allowed() {
    let example = sovra_core::plugins::WorkspaceExample::ProjectBoard;
    let store = Arc::new(Store::default());
    let client = github_client(store.clone(), "http://127.0.0.1:1");
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    client
        .send(Command::Plugins(PluginCommand::InstallExample(example)))
        .unwrap();
    until(&client, |event| {
        matches!(event, PluginEvent::Added { enabled: false, .. })
    })
    .await;
    let installed = store.load().unwrap().installed.remove(0);
    assert!(!installed.enabled);
    client
        .send(Command::Plugins(PluginCommand::AllowCode {
            id: example.id().into(),
            package_sha256: "0".repeat(64),
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Error(_))).await;
    assert!(!store.load().unwrap().installed[0].enabled);
    client
        .send(Command::Plugins(PluginCommand::AllowCode {
            id: example.id().into(),
            package_sha256: installed.entry.sha256,
        }))
        .unwrap();
    until(
        &client,
        |event| matches!(event, PluginEvent::Loaded(library) if library.installed[0].enabled),
    )
    .await;
    let session = open(&client, example.id()).await;
    assert_eq!(
        action(&client, session, 1, WorkspaceAction::ReadState {}).await,
        WorkspaceOutcome::Ok {
            value: serde_json::json!({"revision":0,"value":{}})
        }
    );
}

#[tokio::test]
async fn closing_a_session_returns_capacity_and_replayed_writes_are_rejected() {
    let (store, id) = installed_workspace();
    let client = github_client(store.clone(), "http://127.0.0.1:1");
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    let mut sessions = Vec::new();
    for _ in 0..4 {
        sessions.push(open(&client, &id).await);
    }
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Open {
                plugin_id: id.clone(),
                request_id: 99,
            },
        )))
        .unwrap();
    until(&client, |event| {
        matches!(
            event,
            PluginEvent::Workspace(WorkspaceEvent::Error { request_id: 99, .. })
        )
    })
    .await;
    let first = sessions[0];
    action(&client, first, 1, WorkspaceAction::ReadState {}).await;
    assert!(matches!(
        action(
            &client,
            first,
            1,
            WorkspaceAction::SaveState {
                expected_revision: 0,
                value: serde_json::json!({"replayed":true}),
            }
        )
        .await,
        WorkspaceOutcome::Error { .. }
    ));
    assert_eq!(store.workspace_data(&id, 1).unwrap().revision, 0);
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Close { session: first },
        )))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Workspace(WorkspaceEvent::Closed {session,..}) if *session==first)).await;
    assert!(open(&client, &id).await > first);
}
