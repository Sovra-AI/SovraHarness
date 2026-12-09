//! Offline examples shipped with Sovra. Their source marker is explicit and never
//! fetched; it does not pretend these built-in bytes came from a GitHub commit.

use super::{WORKSPACE_API_VERSION, WorkspaceManifest};
use crate::plugins::{PluginEntry, PluginPackage, error};
use crate::skills::SkillError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceExample {
    StockChart,
    ProjectBoard,
}

impl WorkspaceExample {
    pub const ALL: [Self; 2] = [Self::StockChart, Self::ProjectBoard];

    pub fn id(self) -> &'static str {
        match self {
            Self::StockChart => "org.sovra.example.stock-chart",
            Self::ProjectBoard => "org.sovra.example.project-board",
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            Self::StockChart => "sovra-example://stock-chart/1.0.0",
            Self::ProjectBoard => "sovra-example://project-board/1.0.0",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::StockChart => "Sample price chart",
            Self::ProjectBoard => "Project board",
        }
    }

    pub fn for_url(url: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|example| example.url() == url)
    }

    pub fn package(self) -> Result<(PluginEntry, Vec<u8>), SkillError> {
        macro_rules! files {
            ($folder:literal) => {{
                (
                    include_bytes!(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../examples/plugin-workspaces/",
                        $folder,
                        "/sovra-workspace.json"
                    ))
                    .as_slice(),
                    [
                        (
                            "workspace/index.html",
                            include_str!(concat!(
                                env!("CARGO_MANIFEST_DIR"),
                                "/../../examples/plugin-workspaces/",
                                $folder,
                                "/workspace/index.html"
                            )),
                        ),
                        (
                            "workspace/app.js",
                            include_str!(concat!(
                                env!("CARGO_MANIFEST_DIR"),
                                "/../../examples/plugin-workspaces/",
                                $folder,
                                "/workspace/app.js"
                            )),
                        ),
                        (
                            "workspace/styles.css",
                            include_str!(concat!(
                                env!("CARGO_MANIFEST_DIR"),
                                "/../../examples/plugin-workspaces/",
                                $folder,
                                "/workspace/styles.css"
                            )),
                        ),
                    ],
                )
            }};
        }
        let (manifest, assets) = match self {
            Self::StockChart => files!("stock-chart"),
            Self::ProjectBoard => files!("project-board"),
        };
        let manifest = WorkspaceManifest::parse(manifest)?;
        let package = PluginPackage {
            schema_version: 1,
            title: manifest.title.clone(),
            description: manifest.description.clone(),
            api_version: WORKSPACE_API_VERSION,
            id: self.id().into(),
            version: "1.0.0".into(),
            skills: Vec::new(),
            services: Vec::new(),
            code: None,
            workspace: Some(
                manifest.with_assets(
                    assets
                        .into_iter()
                        .map(|(path, text)| (path.into(), text.into()))
                        .collect(),
                )?,
            ),
        };
        let bytes = serde_json::to_vec(&package)
            .map_err(|_| error("This sample workspace could not be prepared."))?;
        let entry = PluginEntry::for_package(self.url().into(), &bytes)?;
        Ok((entry, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_examples_are_verified_offline_packages_with_distinct_origins() {
        for example in WorkspaceExample::ALL {
            let (entry, bytes) = example.package().unwrap();
            assert_eq!(WorkspaceExample::for_url(example.url()), Some(example));
            assert_eq!(entry.id, example.id());
            assert_ne!(example.title(), "");
            assert!(entry.verify_package(&bytes).unwrap().workspace.is_some());
            let library = crate::plugins::PluginLibrary {
                catalog_url: None,
                installed: vec![crate::plugins::InstalledPlugin {
                    entry,
                    catalog_url: example.url().into(),
                    enabled: false,
                    github: None,
                }],
            };
            library.validate().unwrap();
        }
        assert!(WorkspaceExample::for_url("sovra-example://unknown/1.0.0").is_none());
        assert!(WorkspaceExample::for_url("https://example.com/stock-chart").is_none());
    }
}
