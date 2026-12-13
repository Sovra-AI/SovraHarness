//! The public lifecycle must install and approve a dependency closure atomically.

use super::*;
use sovra_core::plugins::{WorkspaceAction, WorkspaceOutcome};

fn fixture(routes: &mut BTreeMap<String, Vec<u8>>, dependency_commit: &str) {
    code_commit(routes, FIRST, &[]);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugin-workspaces/project-board");
    let manifest = std::fs::read(root.join("sovra-workspace.json"))
        .expect("valid workspace dependency fixture");
    let parsed = sovra_core::plugins::WorkspaceManifest::parse(&manifest)
        .expect("valid workspace dependency fixture");
    let mut files = BTreeMap::from([("sovra-workspace.json".to_owned(), manifest)]);
    for path in parsed.assets.keys() {
        files.insert(
            path.clone(),
            std::fs::read(root.join(path)).expect("valid workspace dependency fixture"),
        );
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
        .expect("valid workspace dependency fixture"),
    );
    routes.insert(
        "/api/repos/owner/chart".into(),
        br#"{"default_branch":"main"}"#.to_vec(),
    );
    routes.insert(
        "/api/repos/owner/chart/commits/main".into(),
        SECOND.as_bytes().to_vec(),
    );
    routes.insert(format!("/api/repos/owner/chart/git/trees/{SECOND}?recursive=1"), serde_json::to_vec(&serde_json::json!({"tree": files.iter().map(|(path, bytes)| serde_json::json!({"path": path, "type": "blob", "size": bytes.len()})).collect::<Vec<_>>()})).expect("valid workspace dependency fixture"));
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
    serve_github(
        listener,
        Arc::new(Mutex::new(routes)),
        requests.clone(),
        Arc::default(),
    );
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
        .find(|plugin| plugin.entry.id == "io.github.owner.chart")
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
async fn an_unrelated_damaged_package_does_not_block_dependency_install_or_approval() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let mut routes = BTreeMap::new();
    fixture(&mut routes, FIRST);
    serve_github(
        listener,
        Arc::new(Mutex::new(routes)),
        Arc::default(),
        Arc::default(),
    );
    let store = Arc::new(Store::default());
    let damaged =
        PluginEntry::for_package("https://example.com/package.json".into(), PACKAGE).unwrap();
    store
        .library
        .lock()
        .unwrap()
        .installed
        .push(sovra_core::plugins::InstalledPlugin {
            entry: damaged.clone(),
            catalog_url: "https://example.com/catalog.json".into(),
            enabled: true,
            github: None,
        });
    let client = sovra_runtime::start_with_services(
        "damaged-unrelated-dependency-test",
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
    let parent = library
        .installed
        .iter()
        .find(|plugin| plugin.entry.id == "io.github.owner.chart")
        .unwrap();
    client
        .send(Command::Plugins(PluginCommand::AllowCode {
            id: parent.entry.id.clone(),
            package_sha256: parent.entry.sha256.clone(),
        }))
        .unwrap();
    let events = until(&client, |event| {
        matches!(event, PluginEvent::Loaded(_) | PluginEvent::Error(_))
    })
    .await;
    assert!(
        matches!(events.last(), Some(Event::Plugins(PluginEvent::Loaded(_)))),
        "{events:?}"
    );
    let library = store.load().unwrap();
    assert_eq!(library.installed.len(), 3);
    assert!(
        library
            .installed
            .iter()
            .filter(|plugin| plugin.entry.id != damaged.id)
            .all(|plugin| plugin.enabled)
    );
    assert!(
        store.package(&damaged).is_err(),
        "unrelated missing bytes were not changed"
    );
}

#[tokio::test]
async fn a_missing_pinned_dependency_leaves_the_installed_library_untouched() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let mut routes = BTreeMap::new();
    fixture(&mut routes, THIRD);
    serve_github(
        listener,
        Arc::new(Mutex::new(routes)),
        Arc::default(),
        Arc::default(),
    );
    let store = Arc::new(Store::default());
    let client = github_client(store.clone(), &root);
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    client
        .send(Command::Plugins(PluginCommand::AddFromGitHub {
            address: "owner/chart".into(),
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Error(_))).await;
    assert_eq!(store.load().unwrap().installed.len(), 0);
    assert!(
        store.packages.lock().unwrap().is_empty(),
        "failed resolution caches no partial install"
    );
}

fn updated_fixture(routes: &mut BTreeMap<String, Vec<u8>>) {
    let old = routes.clone();
    for (path, mut bytes) in old {
        if path.contains(&format!("/chart/{SECOND}/"))
            || path.contains(&format!("/chart/git/trees/{SECOND}"))
        {
            if path.ends_with("sovra-dependencies.json") {
                let mut manifest: serde_json::Value =
                    serde_json::from_slice(&bytes).expect("valid updated dependency fixture");
                manifest["version"] = "1.1.0".into();
                manifest["dependencies"][0]["version"] = "1.1.0".into();
                manifest["dependencies"][0]["commit"] = SECOND.into();
                bytes = serde_json::to_vec(&manifest).expect("valid updated dependency fixture");
            }
            routes.insert(path.replace(SECOND, THIRD), bytes);
        }
    }
    routes.insert(
        "/api/repos/owner/chart/commits/main".into(),
        THIRD.as_bytes().to_vec(),
    );
    code_commit(routes, SECOND, &[]);
    let path = format!("/api/repos/owner/dates/git/trees/{SECOND}?recursive=1");
    let mut tree: serde_json::Value =
        serde_json::from_slice(&routes[&path]).expect("valid updated dependency fixture");
    tree["tree"]
        .as_array_mut()
        .expect("valid updated dependency fixture")
        .push(serde_json::json!({"path":"sovra-dependencies.json","type":"blob","size":100}));
    routes.insert(
        path,
        serde_json::to_vec(&tree).expect("valid updated dependency fixture"),
    );
    routes.insert(
        format!("/raw/owner/dates/{SECOND}/sovra-dependencies.json"),
        br#"{"schema_version":1,"version":"1.1.0","dependencies":[]}"#.to_vec(),
    );
}

#[tokio::test]
async fn update_stages_a_provider_upgrade_then_applies_without_network_and_requires_review() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let mut initial = BTreeMap::new();
    fixture(&mut initial, FIRST);
    let routes = Arc::new(Mutex::new(initial));
    serve_github(listener, routes.clone(), Arc::default(), Arc::default());
    let store = Arc::new(Store::default());
    let client = github_client(store.clone(), &root);
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    client
        .send(Command::Plugins(PluginCommand::AddFromGitHub {
            address: "owner/chart".into(),
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Added { .. })).await;
    let id = "io.github.owner.chart";
    let before = store.load().unwrap();
    updated_fixture(&mut routes.lock().unwrap());
    client
        .send(Command::Plugins(PluginCommand::CheckForUpdate {
            id: id.into(),
        }))
        .unwrap();
    let preview = until(&client, |event| {
        matches!(
            event,
            PluginEvent::UpdateReady { .. } | PluginEvent::Error(_)
        )
    })
    .await;
    assert!(
        matches!(preview.last(), Some(Event::Plugins(PluginEvent::UpdateReady { changes, .. })) if changes.needs_approval()),
        "{preview:?}"
    );
    assert_eq!(
        store.load().unwrap(),
        before,
        "preview does not mutate installed packages"
    );
    // A second workspace installed after preview still pins the old provider.
    // Apply must recheck it, rather than breaking that workspace silently.
    let parent = before
        .installed
        .iter()
        .find(|plugin| plugin.entry.id == id)
        .unwrap();
    let mut shared = store.package(&parent.entry).unwrap();
    let repository = sovra_core::plugins::GitHubRepository::parse("owner/other").unwrap();
    shared.id = repository.plugin_id();
    shared.title = "Other workspace".into();
    let bytes = serde_json::to_vec(&shared).unwrap();
    let entry = PluginEntry::for_package(format!("{}/tree/{SECOND}", repository.web_url()), &bytes)
        .unwrap();
    store.cache(&entry, &bytes).unwrap();
    let mut with_other = before.clone();
    with_other
        .installed
        .push(sovra_core::plugins::InstalledPlugin {
            entry,
            catalog_url: repository.web_url(),
            enabled: false,
            github: Some(sovra_core::plugins::GitHubPin {
                repository,
                commit: SECOND.into(),
            }),
        });
    store.save(&with_other).unwrap();
    client
        .send(Command::Plugins(PluginCommand::ApplyUpdate {
            id: id.into(),
        }))
        .unwrap();
    until(&client, |event| matches!(event, PluginEvent::Error(_))).await;
    assert_eq!(
        store.load().unwrap(),
        with_other,
        "a new dependent vetoes the whole staged upgrade"
    );
    client
        .send(Command::Plugins(PluginCommand::Remove {
            id: "io.github.owner.other".into(),
        }))
        .unwrap();
    until(&client, |event| {
        matches!(event, PluginEvent::Removed { .. })
    })
    .await;
    client
        .send(Command::Plugins(PluginCommand::CheckForUpdate {
            id: id.into(),
        }))
        .unwrap();
    until(&client, |event| {
        matches!(event, PluginEvent::UpdateReady { .. })
    })
    .await;
    routes.lock().unwrap().clear();
    client
        .send(Command::Plugins(PluginCommand::ApplyUpdate {
            id: id.into(),
        }))
        .unwrap();
    let applied = until(&client, |event| {
        matches!(event, PluginEvent::Loaded(_) | PluginEvent::Error(_))
    })
    .await;
    assert!(
        matches!(applied.last(), Some(Event::Plugins(PluginEvent::Loaded(_)))),
        "{applied:?}"
    );
    let library = store.load().unwrap();
    assert_eq!(library.installed.len(), 2);
    assert!(
        library
            .installed
            .iter()
            .all(|plugin| plugin.entry.version == "1.1.0" && !plugin.enabled)
    );
    let plugin = library
        .installed
        .iter()
        .find(|plugin| plugin.entry.id == id)
        .unwrap();
    client
        .send(Command::Plugins(PluginCommand::AllowCode {
            id: id.into(),
            package_sha256: plugin.entry.sha256.clone(),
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
}
