//! Reproducible plugin dependencies. Publishers pin a reviewed commit and exact
//! version; installation never executes a package or follows a moving branch.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{GitHubRepository, PluginPackage, error, valid_commit, valid_host, valid_version};
use crate::skills::{SkillError, valid_name};

pub const DEPENDENCIES_MANIFEST_PATH: &str = "sovra-dependencies.json";
pub const MAX_DEPENDENCY_PACKAGES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyManifest {
    pub schema_version: u32,
    pub version: String,
    #[serde(default)]
    pub dependencies: Vec<PluginDependency>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginDependency {
    /// A local namespace for tool calls, for example `market.market_history`.
    pub name: String,
    pub repository: GitHubRepository,
    pub version: String,
    pub commit: String,
    /// Complete network budget for this dependency and its descendants.
    pub network: Vec<String>,
    /// The only tools the parent workspace may call on this dependency.
    pub tools: Vec<String>,
}

impl DependencyManifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, SkillError> {
        if bytes.len() > 32 * 1024 {
            return Err(error("The plugin dependency description exceeds 32 KB."));
        }
        let manifest: Self = serde_json::from_slice(bytes).map_err(|_| {
            error("sovra-dependencies.json is not a supported dependency description.")
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), SkillError> {
        if self.schema_version != 1
            || !valid_version(&self.version)
            || self.dependencies.len() >= MAX_DEPENDENCY_PACKAGES
        {
            return Err(error(
                "Plugin dependencies need a supported version and at most 15 entries.",
            ));
        }
        let mut names = BTreeSet::new();
        let mut repositories = BTreeSet::new();
        for dependency in &self.dependencies {
            dependency.repository.validate()?;
            if !valid_name(&dependency.name)
                || dependency.name.len() > 20
                || !names.insert(&dependency.name)
                || !repositories.insert(dependency.repository.plugin_id())
                || !valid_version(&dependency.version)
                || !valid_commit(&dependency.commit)
                || dependency.network.len() > super::MAX_NETWORK_HOSTS
                || dependency.network.iter().any(|host| !valid_host(host))
                || dependency.network.iter().collect::<BTreeSet<_>>().len()
                    != dependency.network.len()
                || dependency.tools.len() > super::MAX_TOOLS
                || dependency.tools.iter().any(|tool| !tool_name(tool))
                || dependency.tools.iter().collect::<BTreeSet<_>>().len() != dependency.tools.len()
            {
                return Err(error(
                    "Dependencies need unique names, exact versions and commits, and bounded permissions.",
                ));
            }
        }
        Ok(())
    }
}

fn tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

impl PluginDependency {
    pub fn check_package(&self, package: &PluginPackage, commit: &str) -> Result<(), SkillError> {
        if package.id != self.repository.plugin_id()
            || package.version != self.version
            || commit != self.commit
        {
            return Err(error(
                "A required plugin has a conflicting version. No installed plugins were changed.",
            ));
        }
        let tools = package.code.as_ref().map(|code| &code.tools);
        if tools.is_some_and(|tools| tools.len() != self.tools.len())
            || self
                .tools
                .iter()
                .any(|name| tools.is_none_or(|tools| !tools.iter().any(|tool| &tool.name == name)))
        {
            return Err(error(
                "A required plugin does not provide its declared tools.",
            ));
        }
        let mut network = package
            .code
            .iter()
            .flat_map(|code| code.network.iter())
            .chain(
                package
                    .dependencies
                    .iter()
                    .flat_map(|manifest| manifest.dependencies.iter())
                    .flat_map(|dependency| dependency.network.iter()),
            );
        if network.any(|host| !self.network.contains(host)) {
            return Err(error(
                "A required plugin asks for internet access beyond the reviewed permissions.",
            ));
        }
        Ok(())
    }

    pub fn permission_summary(&self) -> String {
        let access = if self.network.is_empty() {
            "No internet access".into()
        } else {
            format!("Can contact {}", self.network.join(", "))
        };
        format!(
            "{} {} — {}. Tools: {}.",
            self.repository.name,
            self.version,
            access,
            self.tools.join(", ")
        )
    }
}

/// Validates the complete closure and returns dependency-first order. Shared
/// dependencies appear once; cycles and missing packages fail before persistence.
pub fn dependency_order(
    root: &str,
    packages: &BTreeMap<String, PluginPackage>,
) -> Result<Vec<String>, SkillError> {
    fn visit(
        id: &str,
        packages: &BTreeMap<String, PluginPackage>,
        active: &mut BTreeSet<String>,
        done: &mut Vec<String>,
    ) -> Result<(), SkillError> {
        if done.iter().any(|known| known == id) {
            return Ok(());
        }
        if !active.insert(id.into()) {
            return Err(error(
                "These plugins depend on each other in a circle. Nothing was installed.",
            ));
        }
        let package = packages
            .get(id)
            .ok_or_else(|| error("A required plugin could not be found."))?;
        if let Some(manifest) = &package.dependencies {
            manifest.validate()?;
            for dependency in &manifest.dependencies {
                visit(&dependency.repository.plugin_id(), packages, active, done)?;
            }
        }
        active.remove(id);
        done.push(id.into());
        Ok(())
    }
    if packages.len() > MAX_DEPENDENCY_PACKAGES {
        return Err(error(
            "This plugin requires too many other plugins (maximum 16 together).",
        ));
    }
    let mut order = Vec::new();
    visit(root, packages, &mut BTreeSet::new(), &mut order)?;
    Ok(order)
}

/// Dependencies advance only to a newer semantic version. Repairing identical
/// package bytes is harmless, but a changed commit cannot reuse an old version.
pub fn check_dependency_upgrade(
    old: &super::InstalledPlugin,
    new: &super::InstalledPlugin,
) -> Result<(), SkillError> {
    if old.entry == new.entry && old.github == new.github && old.catalog_url == new.catalog_url {
        return Ok(());
    }
    super::check_replacement(old, new)?;
    if super::version_parts(&new.entry.version) <= super::version_parts(&old.entry.version) {
        return Err(error(
            "A required plugin has a conflicting version. Its publisher must provide a newer version; nothing was changed.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_and_permissions_are_bounded_and_unambiguous() {
        let mut manifest = DependencyManifest {
            schema_version: 1,
            version: "1.0.0".into(),
            dependencies: vec![PluginDependency {
                name: "market".into(),
                repository: GitHubRepository::parse("Sovra-AI/market").unwrap(),
                version: "1.0.0".into(),
                commit: "a".repeat(40),
                network: vec!["example.com".into()],
                tools: vec!["market_history".into()],
            }],
        };
        assert!(manifest.validate().is_ok());
        manifest.dependencies.push(manifest.dependencies[0].clone());
        assert!(manifest.validate().is_err());
        manifest.dependencies.pop();
        manifest.dependencies[0].commit = "main".into();
        assert!(manifest.validate().is_err());
    }

    fn package(name: &str, children: &[&str]) -> PluginPackage {
        let repository = GitHubRepository::parse(&format!("Sovra-AI/{name}")).unwrap();
        PluginPackage {
            schema_version: 1,
            api_version: 1,
            id: repository.plugin_id(),
            title: name.into(),
            description: "Dependency test".into(),
            version: "1.0.0".into(),
            skills: Vec::new(),
            services: Vec::new(),
            code: None,
            workspace: None,
            dependencies: Some(DependencyManifest {
                schema_version: 1,
                version: "1.0.0".into(),
                dependencies: children
                    .iter()
                    .map(|child| PluginDependency {
                        name: (*child).into(),
                        repository: GitHubRepository::parse(&format!("Sovra-AI/{child}")).unwrap(),
                        version: "1.0.0".into(),
                        commit: "a".repeat(40),
                        network: Vec::new(),
                        tools: Vec::new(),
                    })
                    .collect(),
            }),
        }
    }

    #[test]
    fn shared_dependencies_are_ordered_once_and_cycles_or_missing_packages_fail() {
        let root = package("root", &["left", "right"]);
        let root_id = root.id.clone();
        let shared = package("shared", &[]);
        let shared_id = shared.id.clone();
        let mut packages: BTreeMap<_, _> = [
            root,
            package("left", &["shared"]),
            package("right", &["shared"]),
            shared,
        ]
        .into_iter()
        .map(|package| (package.id.clone(), package))
        .collect();
        let order = dependency_order(&root_id, &packages).unwrap();
        assert_eq!(order.first(), Some(&shared_id));
        assert_eq!(order.last(), Some(&root_id));
        assert_eq!(order.len(), 4);
        packages.insert(shared_id.clone(), package("shared", &["root"]));
        assert!(
            dependency_order(&root_id, &packages)
                .unwrap_err()
                .0
                .contains("circle")
        );
        packages.remove(&shared_id);
        assert!(dependency_order(&root_id, &packages).is_err());
    }

    #[test]
    fn provider_versions_commits_tools_and_transitive_network_cannot_escape_the_review() {
        let root = package("root", &["provider"]);
        let dependency = &root.dependencies.as_ref().unwrap().dependencies[0];
        let mut provider = package("provider", &[]);
        assert!(dependency.check_package(&provider, &"a".repeat(40)).is_ok());
        assert!(
            dependency
                .check_package(&provider, &"b".repeat(40))
                .is_err()
        );
        provider.version = "2.0.0".into();
        assert!(
            dependency
                .check_package(&provider, &"a".repeat(40))
                .is_err()
        );
        provider = package("provider", &["nested"]);
        provider.dependencies.as_mut().unwrap().dependencies[0]
            .network
            .push("example.com".into());
        assert!(
            dependency
                .check_package(&provider, &"a".repeat(40))
                .is_err()
        );
        provider = package("provider", &[]);
        let mut changed = dependency.clone();
        changed.tools.push("unavailable_tool".into());
        assert!(changed.check_package(&provider, &"a".repeat(40)).is_err());
    }
}
