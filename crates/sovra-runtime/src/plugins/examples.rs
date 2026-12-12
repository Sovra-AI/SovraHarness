//! Installs the immutable offline examples through ordinary package validation
//! and storage. Like downloaded interfaces, each stays off until explicitly allowed.

use sovra_core::plugins::{
    InstalledPlugin, PluginEvent, PluginLibrary, PluginStore, WorkspaceExample,
};
use sovra_core::skills::SkillError;
use std::sync::Arc;

pub(super) async fn install(
    example: WorkspaceExample,
    store: Arc<dyn PluginStore>,
) -> Result<(PluginLibrary, Option<PluginEvent>), SkillError> {
    tokio::task::spawn_blocking(move || {
        let mut library = store.load()?;
        if let Some(installed) = library
            .installed
            .iter()
            .find(|plugin| plugin.entry.id == example.id())
        {
            if WorkspaceExample::for_url(&installed.catalog_url) != Some(example) {
                return Err(SkillError(
                    "A different plugin uses this sample's name. Its installed copy was kept."
                        .into(),
                ));
            }
            let package = store.package(&installed.entry)?;
            return Ok((
                library,
                Some(PluginEvent::Details {
                    id: example.id().into(),
                    package,
                }),
            ));
        }
        let (entry, bytes) = example.package()?;
        let package = entry.verify_package(&bytes)?;
        library.installed.push(InstalledPlugin {
            entry: entry.clone(),
            catalog_url: example.url().into(),
            enabled: false,
            github: None,
        });
        library.validate()?;
        store.cache(&entry, &bytes)?;
        store.save(&library)?;
        Ok((
            library,
            Some(PluginEvent::Added {
                id: entry.id,
                package,
                left_out: Vec::new(),
                enabled: false,
            }),
        ))
    })
    .await
    .map_err(|_| SkillError("The sample workspace could not be installed. Try again.".into()))?
}
