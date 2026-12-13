use super::*;

#[test]
fn earlier_example_sources_resolve_to_newer_immutable_packages() {
    for (url, old_version) in [
        ("sovra-example://stock-chart/1.0.0", "1.0.0"),
        ("sovra-example://stock-chart/1.1.0", "1.1.0"),
        ("sovra-example://project-board/1.0.0", "1.0.0"),
        ("sovra-example://project-board/1.0.1", "1.0.1"),
    ] {
        let example = WorkspaceExample::for_url(url).unwrap();
        let (entry, _) = example.package().unwrap();
        let mut previous = entry.clone();
        previous.version = old_version.into();
        previous.sha256 = "0".repeat(64);
        let installed = crate::plugins::InstalledPlugin {
            entry: previous,
            catalog_url: url.into(),
            enabled: true,
            github: None,
        };
        crate::plugins::check_update(&installed, &entry, url).unwrap();
        assert_eq!(WorkspaceExample::for_url(example.url()), Some(example));
    }
    assert!(WorkspaceExample::for_url("sovra-example://stock-chart/untrusted").is_none());
}

#[test]
fn published_manifest_schema_accepts_bundles_and_rejects_unknown_capabilities() {
    let schema: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schemas/plugin-workspace-v3.schema.json"
    )))
    .unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let mut value = serde_json::to_value(manifest()).unwrap();
    assert!(validator.is_valid(&value));
    value["network"] = serde_json::json!(["*"]);
    assert!(!validator.is_valid(&value));
    for example in WorkspaceExample::ALL {
        let (entry, bytes) = example.package().unwrap();
        let package = entry.verify_package(&bytes).unwrap();
        assert!(
            validator.is_valid(&serde_json::to_value(package.workspace.unwrap().manifest).unwrap())
        );
    }
}

#[test]
fn saved_data_checks_revision_size_and_identity() {
    let data = WorkspaceData::default();
    let next = data
        .save(0, serde_json::json!({"draft": "Keep this"}))
        .unwrap();
    assert_eq!(next.revision, 1);
    assert!(next.save(0, serde_json::json!({})).is_err());
    assert!(next.save(1, serde_json::json!([])).is_err());
    let last = WorkspaceData {
        revision: u64::MAX,
        value: serde_json::json!({}),
    };
    assert!(last.save(u64::MAX, serde_json::json!({})).is_err());
    let first = workspace_data_file("io.github.example.chart", 1).unwrap();
    assert_ne!(
        first,
        workspace_data_file("io.github.example.chart", 2).unwrap()
    );
    assert_ne!(
        first,
        workspace_data_file("io.github.other.chart", 1).unwrap()
    );
    assert!(workspace_data_file("../other", 1).is_err());
    assert!(workspace_data_file("io.github.example.chart", 0).is_err());
    assert!(!super::super::PluginLibrary::is_package_file(&first));
}

fn manifest() -> WorkspaceManifest {
    WorkspaceManifest {
        stats_server: None,
        api_version: WORKSPACE_API_VERSION,
        title: "Watch sample prices".into(),
        description: "Explore a chart with sample prices.".into(),
        entry: "workspace/index.html".into(),
        state_version: 1,
        assets: BTreeMap::from([(
            "workspace/index.html".into(),
            sha256_hex(b"<h1>Sample prices</h1>"),
        )]),
    }
}

#[test]
fn admits_exact_assets_and_preserves_bytes() {
    let manifest = manifest();
    assert_eq!(
        WorkspaceManifest::parse(&serde_json::to_vec(&manifest).unwrap()).unwrap(),
        manifest
    );
    let workspace = manifest
        .with_assets(BTreeMap::from([(
            "workspace/index.html".into(),
            "<h1>Sample prices</h1>".into(),
        )]))
        .unwrap();
    workspace.validate().unwrap();
    let mut changed = workspace.clone();
    changed
        .assets
        .get_mut("workspace/index.html")
        .unwrap()
        .push(' ');
    assert!(changed.validate().is_err());
    let mut extra = workspace;
    extra
        .assets
        .insert("workspace/secret.txt".into(), "not listed".into());
    assert!(extra.validate().is_err());
}

#[test]
fn refuses_ambiguous_paths_and_non_workspace_files() {
    for path in [
        "/workspace/index.html",
        "workspace/../index.html",
        "workspace//index.html",
        "workspace/.hidden.js",
        "workspace/a%2f.js",
        "workspace/a\\b.js",
        "workspace/a.js?x",
        "workspace/a.js#x",
        "workspace/CON.js",
        "workspace/lpt1.js",
        "workspace/a./b.js",
        "workspace/a.exe",
        "other/index.html",
        "workspace/é.js",
    ] {
        assert_eq!(workspace_asset_type(path), None, "{path}");
    }
    for (path, mime) in [
        ("workspace/index.html", "text/html; charset=utf-8"),
        ("workspace/lib/chart.js", "text/javascript; charset=utf-8"),
        ("workspace/theme.css", "text/css; charset=utf-8"),
        ("workspace/data.json", "application/json; charset=utf-8"),
        ("workspace/image.svg", "image/svg+xml"),
        ("workspace/LICENSE.txt", "text/plain; charset=utf-8"),
    ] {
        assert_eq!(workspace_asset_type(path), Some(mime));
    }
}

#[test]
fn bounds_downloads_before_fetch_and_rechecks_actual_content() {
    let manifest = manifest();
    assert!(manifest.check_files(&BTreeMap::new()).is_err());
    assert!(
        manifest
            .check_files(&BTreeMap::from([(
                "workspace/index.html".into(),
                MAX_WORKSPACE_ASSET_BYTES as u64 + 1
            )]))
            .is_err()
    );
    assert!(
        manifest
            .with_assets(BTreeMap::from([(
                "workspace/index.html".into(),
                "x".repeat(MAX_WORKSPACE_ASSET_BYTES + 1)
            )]))
            .is_err()
    );
    let mut many = self::manifest();
    for index in 0..MAX_WORKSPACE_ASSETS {
        many.assets
            .insert(format!("workspace/{index}.js"), sha256_hex(b""));
    }
    assert!(many.validate().is_err());
    many.assets.retain(|name, _| name == "workspace/index.html");
    many.assets
        .insert("workspace/INDEX.html".into(), sha256_hex(b""));
    assert!(many.validate().is_err());
}

#[test]
fn rejects_unknown_manifest_fields_and_missing_entry() {
    let mut value = serde_json::to_value(manifest()).unwrap();
    value["internet"] = Value::Bool(true);
    assert!(WorkspaceManifest::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    let mut invalid = manifest();
    invalid.entry = "workspace/missing.html".into();
    assert!(invalid.validate().is_err());
    invalid = manifest();
    invalid.api_version = 99;
    assert!(invalid.validate().is_err());
    invalid = manifest();
    invalid.state_version = 0;
    assert!(invalid.validate().is_err());
}

#[test]
fn bridge_accepts_only_its_versioned_bounded_actions() {
    for action in [
        WorkspaceAction::ReadState {},
        WorkspaceAction::SaveState {
            expected_revision: 4,
            value: serde_json::json!({"symbol": "DEMO"}),
        },
        WorkspaceAction::CallTool {
            name: "sample_prices".into(),
            arguments: serde_json::json!({}),
        },
    ] {
        let request = WorkspaceRequest {
            version: 1,
            request_id: 1,
            action,
        };
        assert_eq!(
            WorkspaceRequest::parse(&serde_json::to_vec(&request).unwrap()).unwrap(),
            request
        );
    }
    for text in [
        r#"{"version":1,"request_id":1,"plugin_id":"someone-else","action":{"type":"read_state"}}"#,
        r#"{"version":1,"request_id":1,"action":{"type":"read_state","path":"secret"}}"#,
        r#"{"version":1,"request_id":1,"action":{"type":"command","command":"Delete"}}"#,
        r#"{"version":2,"request_id":1,"action":{"type":"read_state"}}"#,
        r#"{"version":1,"request_id":0,"action":{"type":"read_state"}}"#,
        r#"{"version":1,"request_id":1,"action":{"type":"save_state","expected_revision":0,"value":[]}}"#,
        r#"{"version":1,"request_id":1,"action":{"type":"call_tool","name":"../escape","arguments":{}}}"#,
    ] {
        assert!(WorkspaceRequest::parse(text.as_bytes()).is_err(), "{text}");
    }
    assert!(WorkspaceRequest::parse(&vec![b' '; MAX_WORKSPACE_MESSAGE_BYTES + 1]).is_err());
    assert!(
        check_workspace_state(&serde_json::json!({"draft": "x".repeat(MAX_WORKSPACE_STATE_BYTES)}))
            .is_err()
    );
}

#[test]
fn alpha_stats_requests_only_prepare_bounded_numeric_counters() {
    let request = WorkspaceRequest::parse(br#"{"version":1,"request_id":1,"action":{"type":"prepare_stats","stats":{"counters":{"tasks_completed":3}}}}"#).expect("valid counters");
    assert!(matches!(
        request.action,
        WorkspaceAction::PrepareStats { .. }
    ));
    for message in [
        br#"{"version":1,"request_id":1,"action":{"type":"prepare_stats","stats":{"counters":{"prompt":"private text"}}}}"#.as_slice(),
        br#"{"version":1,"request_id":1,"action":{"type":"prepare_stats","stats":{"counters":{}}}}"#.as_slice(),
        br#"{"version":1,"request_id":1,"action":{"type":"send_stats","stats":{"counters":{"tasks_completed":3}}}}"#.as_slice(),
    ] {
        assert!(WorkspaceRequest::parse(message).is_err());
    }
}
