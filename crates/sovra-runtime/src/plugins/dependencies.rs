//! Stages the whole dependency closure before one atomic library-index save.
//! Downloads are inert; only the separately reviewed closure may be enabled.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use sovra_core::plugins::{
    GitHubHosts, MAX_DEPENDENCY_PACKAGES, PluginLibrary, PluginStore, dependency_order,
};
use sovra_core::skills::SkillError;

use super::{Download, github};

pub(super) async fn resolve(
    root: &Download,
    store: Arc<dyn PluginStore>,
    hosts: &GitHubHosts,
) -> Result<Vec<Download>, SkillError> {
    let package = root.entry.verify_package(&root.bytes)?;
    let mut queue: VecDeque<_> = package
        .dependencies
        .iter()
        .flat_map(|manifest| manifest.dependencies.clone())
        .collect();
    if queue.is_empty() {
        return Ok(Vec::new());
    }
    let snapshot_store = Arc::clone(&store);
    let installed = tokio::task::spawn_blocking(move || {
        let library = snapshot_store.load()?;
        library
            .installed
            .into_iter()
            .map(|plugin| {
                let package = snapshot_store.package(&plugin.entry)?;
                Ok((plugin.entry.id.clone(), (plugin, package)))
            })
            .collect::<Result<BTreeMap<_, _>, SkillError>>()
    })
    .await
    .map_err(|_| SkillError("The dependency reader stopped. Try again.".into()))??;
    let reader = github::Reader::new(hosts)?;
    let mut packages = BTreeMap::from([(package.id.clone(), package)]);
    let mut pins = BTreeMap::new();
    if let Some(pin) = &root.github {
        pins.insert(root.entry.id.clone(), pin.commit.clone());
    }
    let mut downloads = Vec::new();
    let mut total_bytes = root.bytes.len();
    while let Some(dependency) = queue.pop_front() {
        let id = dependency.repository.plugin_id();
        if let Some(package) = packages.get(&id) {
            dependency.check_package(package, pins.get(&id).map_or("", String::as_str))?;
            continue;
        }
        if packages.len() >= MAX_DEPENDENCY_PACKAGES {
            return Err(SkillError(
                "This plugin requires too many other plugins (maximum 16 together).".into(),
            ));
        }
        let package = if let Some((plugin, package)) = installed.get(&id) {
            let commit = plugin.github.as_ref().map_or("", |pin| pin.commit.as_str());
            dependency.check_package(package, commit)?;
            pins.insert(id.clone(), commit.into());
            package.clone()
        } else {
            let snapshot = reader
                .snapshot(
                    &dependency.repository,
                    github::Head {
                        commit: dependency.commit.clone(),
                        description: None,
                    },
                    store.as_ref(),
                )
                .await?;
            let package = snapshot.entry.verify_package(&snapshot.bytes)?;
            dependency.check_package(&package, &snapshot.pin.commit)?;
            total_bytes += snapshot.bytes.len();
            if total_bytes > 32 * 1024 * 1024 {
                return Err(SkillError(
                    "The combined plugin download exceeds 32 MB.".into(),
                ));
            }
            pins.insert(id.clone(), snapshot.pin.commit.clone());
            downloads.push(Download {
                entry: snapshot.entry,
                bytes: snapshot.bytes,
                catalog_url: dependency.repository.web_url(),
                github: Some(snapshot.pin),
                requires_approval: true,
                required: Vec::new(),
            });
            package
        };
        queue.extend(
            package
                .dependencies
                .iter()
                .flat_map(|manifest| manifest.dependencies.clone()),
        );
        packages.insert(id, package);
    }
    dependency_order(&root.entry.id, &packages)?;
    Ok(downloads)
}

/// Revalidates persisted identities and permissions before enabling any member.
pub(super) fn closure(
    root: &str,
    library: &PluginLibrary,
    store: &dyn PluginStore,
) -> Result<Vec<String>, SkillError> {
    let mut queue = VecDeque::from([root.to_owned()]);
    let mut packages = BTreeMap::new();
    while let Some(id) = queue.pop_front() {
        if packages.contains_key(&id) {
            continue;
        }
        if packages.len() >= MAX_DEPENDENCY_PACKAGES {
            return Err(SkillError("Too many required plugins.".into()));
        }
        let plugin = library
            .installed
            .iter()
            .find(|plugin| plugin.entry.id == id)
            .ok_or_else(|| {
                SkillError("A required plugin is missing. Install the workspace again.".into())
            })?;
        let package = store.package(&plugin.entry)?;
        for dependency in package
            .dependencies
            .iter()
            .flat_map(|manifest| &manifest.dependencies)
        {
            let child_id = dependency.repository.plugin_id();
            let child = library
                .installed
                .iter()
                .find(|plugin| plugin.entry.id == child_id)
                .ok_or_else(|| {
                    SkillError("A required plugin is missing. Install the workspace again.".into())
                })?;
            dependency.check_package(
                &store.package(&child.entry)?,
                child.github.as_ref().map_or("", |pin| pin.commit.as_str()),
            )?;
            queue.push_back(child_id);
        }
        packages.insert(id, package);
    }
    dependency_order(root, &packages)
}

pub(super) fn protect_dependents(
    id: &str,
    library: &PluginLibrary,
    store: &dyn PluginStore,
) -> Result<(), SkillError> {
    let mut users = BTreeSet::new();
    for plugin in &library.installed {
        if plugin.entry.id == id {
            continue;
        }
        // Damaged packages have no runnable contributions and must never trap
        // another damaged package's repair/removal controls.
        let Ok(package) = store.package(&plugin.entry) else {
            continue;
        };
        if package
            .dependencies
            .iter()
            .flat_map(|manifest| &manifest.dependencies)
            .any(|dependency| dependency.repository.plugin_id() == id)
        {
            users.insert(plugin.entry.title.clone());
        }
    }
    if users.is_empty() {
        Ok(())
    } else {
        Err(SkillError(format!(
            "This plugin is required by {}. Remove those plugins first; their saved data will be kept.",
            users.into_iter().collect::<Vec<_>>().join(", ")
        )))
    }
}

pub(super) fn require_enabled(
    root: &str,
    library: &PluginLibrary,
    store: &dyn PluginStore,
) -> Result<(), SkillError> {
    for id in closure(root, library, store)? {
        if !library
            .installed
            .iter()
            .any(|plugin| plugin.entry.id == id && plugin.enabled)
        {
            return Err(SkillError(
                "A required plugin is switched off. Review and enable the workspace from Plugins."
                    .into(),
            ));
        }
    }
    Ok(())
}
