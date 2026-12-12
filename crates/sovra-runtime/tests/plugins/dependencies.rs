//! The public lifecycle must install and approve a dependency closure atomically.

use super::*;
use sovra_core::plugins::{WorkspaceAction, WorkspaceOutcome};

fn fixture(routes: &mut BTreeMap<String, Vec<u8>>, dependency_commit: &str) {
    code_commit(routes, FIRST, &[]);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugin-workspaces/project-board");
    let manifest = std::fs::read(root.join("sovra-workspace.json")).unwrap();
    let parsed = sovra_core::plugins::WorkspaceManifest::parse(&manifest).unwrap();
    let mut files = BTreeMap::from([("sovra-workspace.json".to_owned(), manifest)]);
    for path in parsed.assets.keys() {
        files.insert(path.clone(), std::fs::read(root.join(path)).unwrap());
    }
    files.insert(
        "sovra-dependencies.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1, "version": "1.0.0", "dependencies": [{
                "name": "dates", "repository": {"owner": "owner", "name": "dates"},
                "version": "1.0.0", "commit": dependency_commit, "network": [],
                "tools": ["days_between", "weekday", "add_days"]
            }]
        }))
        .unwrap(),
    );
    routes.insert(
        "/api/repos/owner/chart".into(),
        br#"{"default_branch":"main"}"#.to_vec(),
    );
    routes.insert(
        "/api/repos/owner/chart/commits/main".into(),
        SECOND.as_bytes().to_vec(),
    );
    routes.insert(format!("/api/repos/owner/chart/git/trees/{SECOND}?recursive=1"), serde_json::to_vec(&serde_json::json!({"tree": files.iter().map(|(path, bytes)| serde_json::json!({"path": path, "type": "blob", "size": bytes.len()})).collect::<Vec<_>>()})).unwrap());
    for (path, bytes) in files {
        routes.insert(format!("/raw/owner/chart/{SECOND}/{path}"), bytes);
    }
}

#[tokio::test]
async fn dependencies_install_together_run_only_after_review_and_keep_shared_data() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let mut routes = BTreeMap::new();
    fixture(&mut routes, FIRST);
    let requests = Arc::new(Mutex::new(Vec::new()));
    serve_github(listener, Arc::new(Mutex::new(routes)), requests.clone());
    let store = Arc::new(Store::default());
    let client = sovra_runtime::start_with_services(
        "dependency-test",
        AgentConfig::default(),
        RuntimeServices {
            plugins: Some(store.clone()),
            plugin_code: Some(Arc::new(CountingEngine::default())),
            plugin_hosts: sovra_core::plugins::GitHubHosts {
                api: format!("{root}/api"),
                raw: format!("{root}/raw"),
            },
            ..RuntimeServices::default()
        },
    )
    .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    client
        .send(Command::Plugins(PluginCommand::AddFromGitHub {
            address: "owner/chart".into(),
        }))
        .unwrap();
    let events = until(&client, |event| {
        matches!(event, PluginEvent::Added { .. } | PluginEvent::Error(_))
    })
    .await;
    assert!(
        matches!(
            events.last(),
            Some(Event::Plugins(PluginEvent::Added { .. }))
        ),
        "{events:?}"
    );
    let library = store.load().unwrap();
    assert_eq!(library.installed.len(), 2);
    assert!(library.installed.iter().all(|plugin| !plugin.enabled));
    assert!(
        !requests
            .lock()
            .unwrap()
            .iter()
            .any(|path| path == "/api/repos/owner/dates" || path.contains("dates/commits")),
        "dependencies read only their pinned commit"
    );
    let parent = library
        .installed
        .iter()
        .find(|plugin| plugin.entry.id.ends_with(".chart"))
        .unwrap();
    let id = parent.entry.id.clone();
    client
        .send(Command::Plugins(PluginCommand::AllowCode {
            id: id.clone(),
            package_sha256: "f".repeat(64),
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Error(_))).await;
    assert!(
        store
            .load()
            .unwrap()
            .installed
            .iter()
            .all(|plugin| !plugin.enabled)
    );
    client
        .send(Command::Plugins(PluginCommand::AllowCode {
            id: id.clone(),
            package_sha256: parent.entry.sha256.clone(),
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    assert!(
        store
            .load()
            .unwrap()
            .installed
            .iter()
            .all(|plugin| plugin.enabled)
    );
    let session = workspaces::open(&client, &id).await;
    let reply = workspaces::action(
        &client,
        session,
        1,
        WorkspaceAction::CallTool {
            name: "dates.weekday".into(),
            arguments: serde_json::json!({"date":"2026-12-12"}),
        },
    )
    .await;
    assert_eq!(
        reply,
        WorkspaceOutcome::Ok {
            value: serde_json::json!("answered")
        }
    );
    let denied = workspaces::action(
        &client,
        session,
        2,
        WorkspaceAction::CallTool {
            name: "other.weekday".into(),
            arguments: serde_json::json!({}),
        },
    )
    .await;
    assert!(matches!(denied, WorkspaceOutcome::Error { .. }));
    for command in [
        PluginCommand::Remove {
            id: "io.github.owner.dates".into(),
        },
        PluginCommand::SetEnabled {
            id: "io.github.owner.dates".into(),
            enabled: false,
        },
    ] {
        client.send(Command::Plugins(command)).unwrap();
        until(&client, |event| matches!(event, PluginEvent::Error(_))).await;
        assert_eq!(store.load().unwrap().installed.len(), 2);
    }
    client
        .send(Command::Plugins(PluginCommand::Remove { id }))
        .unwrap();
    until(&client, |event| {
        matches!(event, PluginEvent::Removed { .. })
    })
    .await;
    assert_eq!(
        store.load().unwrap().installed[0].entry.id,
        "io.github.owner.dates",
        "removing the parent never removes a reusable dependency"
    );
}

#[tokio::test]
async fn a_missing_pinned_dependency_leaves_the_installed_library_untouched() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let mut routes = BTreeMap::new();
    fixture(&mut routes, THIRD);
    serve_github(listener, Arc::new(Mutex::new(routes)), Arc::default());
    let store = Arc::new(Store::default());
    let client = github_client(store.clone(), &root);
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    client
        .send(Command::Plugins(PluginCommand::AddFromGitHub {
            address: "owner/chart".into(),
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Error(_))).await;
    assert!(store.load().unwrap().installed.is_empty());
    assert!(
        store.packages.lock().unwrap().is_empty(),
        "failed resolution caches no partial install"
    );
}
