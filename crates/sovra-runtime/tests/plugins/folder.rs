//! A plugin folder on this computer is added switched off, and Check for update
//! reads the folder again and shows the change before anything is replaced.

use super::*;
use sovra_core::plugins::{FOLDER_COMMIT, FOLDER_SOURCE_PREFIX, FolderPackage};

/// The weekly-planning example as the folder `local/weekly-planning` would package it.
fn folder_package(description: &str) -> FolderPackage {
    let mut package: PluginPackage = serde_json::from_slice(PACKAGE).expect("example package");
    package.id = "io.github.local.weekly-planning".into();
    package.title = "local/weekly-planning".into();
    package.description = description.into();
    let bytes = serde_json::to_vec(&package).expect("package json");
    FolderPackage {
        entry: PluginEntry::for_package(
            format!("https://github.com/local/weekly-planning/tree/{FOLDER_COMMIT}"),
            &bytes,
        )
        .expect("entry"),
        bytes,
        left_out: Vec::new(),
    }
}

#[tokio::test]
async fn a_folder_plugin_is_added_off_and_updates_after_review() {
    let store = Arc::new(Store::default());
    *store.folder.lock().unwrap() = Some(folder_package("Plan the week."));
    let client = sovra_runtime::start_with_services(
        "plugin-folder-test",
        AgentConfig::default(),
        RuntimeServices {
            plugins: Some(store.clone()),
            ..RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    let send = |command| client.send(Command::Plugins(command)).unwrap();
    let directory = std::env::temp_dir().join("weekly-planning");

    send(PluginCommand::AddFromFolder {
        directory: directory.clone(),
    });
    let added = until(&client, |event| {
        matches!(event, PluginEvent::Added { .. } | PluginEvent::Error(_))
    })
    .await;
    let Some(Event::Plugins(PluginEvent::Added { id, enabled, .. })) = added.last() else {
        panic!("the folder is added: {added:?}");
    };
    assert!(!enabled, "a folder plugin is added switched off");
    let id = id.clone();
    assert_eq!(id, "io.github.local.weekly-planning");
    let saved = store.load().unwrap().installed.remove(0);
    assert_eq!(
        saved.catalog_url,
        format!("{FOLDER_SOURCE_PREFIX}{}", directory.display())
    );
    assert!(
        saved.github.is_none(),
        "a folder plugin never points at GitHub"
    );

    send(PluginCommand::AddFromFolder {
        directory: directory.clone(),
    });
    let again = until(&client, |event| matches!(event, PluginEvent::Error(_))).await;
    assert!(
        matches!(again.last(), Some(Event::Plugins(PluginEvent::Error(text))) if text.contains("already added"))
    );

    send(PluginCommand::CheckForUpdate { id: id.clone() });
    until(&client, |event| {
        matches!(event, PluginEvent::UpToDate { .. })
    })
    .await;

    // The person edits their plugin; the next check reads the folder again.
    *store.folder.lock().unwrap() = Some(folder_package("Plan the week, then review it."));
    send(PluginCommand::CheckForUpdate { id: id.clone() });
    let ready = until(&client, |event| {
        matches!(
            event,
            PluginEvent::UpdateReady { .. } | PluginEvent::Error(_)
        )
    })
    .await;
    assert!(
        matches!(
            ready.last(),
            Some(Event::Plugins(PluginEvent::UpdateReady { .. }))
        ),
        "{ready:?}"
    );
    assert_eq!(
        store.load().unwrap().installed[0].entry.description,
        "Plan the week.",
        "nothing changes until the person takes the update"
    );
    send(PluginCommand::ApplyUpdate { id: id.clone() });
    let applied = until(&client, |event| {
        matches!(event, PluginEvent::Loaded(_) | PluginEvent::Error(_))
    })
    .await;
    assert!(
        !applied
            .iter()
            .any(|event| matches!(event, Event::Plugins(PluginEvent::Error(_)))),
        "{applied:?}"
    );
    let updated = store.load().unwrap().installed.remove(0);
    assert_eq!(updated.entry.description, "Plan the week, then review it.");
    assert_eq!(updated.catalog_url, saved.catalog_url);
    client.send(Command::Shutdown).unwrap();
}
