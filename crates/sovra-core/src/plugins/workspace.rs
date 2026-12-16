//! Packaged plugin interfaces and their bounded host protocol. These are installed
//! assets, never saved artifacts or arbitrary web addresses. IO and rendering stay
//! in adapters; admission and message validation are identical on every platform.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{error, sha256_hex, short_text};
use crate::skills::SkillError;
mod examples;
pub use examples::WorkspaceExample;

/// Revisions prevent an older view from overwriting a newer saved draft. A new
/// namespace starts empty; deleting or updating a plugin never deletes this data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceData {
    pub revision: u64,
    pub value: Value,
}

impl Default for WorkspaceData {
    fn default() -> Self {
        Self {
            revision: 0,
            value: serde_json::json!({}),
        }
    }
}

impl WorkspaceData {
    pub fn save(&self, expected_revision: u64, value: Value) -> Result<Self, SkillError> {
        check_workspace_state(&value)?;
        if expected_revision != self.revision {
            return Err(error(
                "A newer copy of this workspace was saved. Reopen it before saving again; your current draft has been kept on screen.",
            ));
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| error("This workspace has reached its revision limit."))?;
        Ok(Self { revision, value })
    }
}

/// Stable bounded filename, independent of any publisher-supplied path. The
/// namespace is supplied by the verified manifest, never by a browser request.
pub fn workspace_data_file(plugin_id: &str, state_version: u32) -> Result<String, SkillError> {
    if !super::valid_plugin_id(plugin_id) || state_version == 0 {
        return Err(error("This workspace has an invalid data namespace."));
    }
    Ok(format!(
        "workspace-{}-{state_version}.json",
        sha256_hex(plugin_id.as_bytes())
    ))
}

/// The host bridge is shared by desktop and paired native phones.
pub const WORKSPACE_BRIDGE: &str = include_str!("workspace/bridge.js");
pub const WORKSPACE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self'; font-src 'none'; connect-src 'none'; media-src 'none'; object-src 'none'; frame-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox allow-scripts; webrtc 'block'";

pub const WORKSPACE_API_VERSION: u32 = 3;
pub const WORKSPACE_MANIFEST_PATH: &str = "sovra-workspace.json";
pub const MAX_WORKSPACE_ASSETS: usize = 64;
pub const MAX_WORKSPACE_ASSET_BYTES: usize = 512 * 1024;
pub const MAX_WORKSPACE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_WORKSPACE_STATE_BYTES: usize = 64 * 1024;
pub const MAX_WORKSPACE_MESSAGE_BYTES: usize = MAX_WORKSPACE_STATE_BYTES + 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum WorkspaceChanges {
    #[default]
    Unchanged,
    Added,
    Removed,
    Updated {
        data_version_changed: bool,
    },
}

/// Commands originate from Sovra controls or a view-bound bridge, never from
/// deserializing a plugin's arbitrary command JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceCommand {
    Open { plugin_id: String, request_id: u64 },
    Request { session: u64, message: String },
    Close { session: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceEvent {
    Opened {
        request_id: u64,
        session: u64,
        plugin_id: String,
        package_sha256: String,
        workspace: Arc<PluginWorkspace>,
    },
    Replied {
        session: u64,
        reply: WorkspaceReply,
    },
    Closed {
        session: u64,
        reason: String,
    },
    Error {
        request_id: u64,
        plugin_id: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceReply {
    pub version: u32,
    pub request_id: u32,
    #[serde(flatten)]
    pub outcome: WorkspaceOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkspaceOutcome {
    Ok { value: Value },
    Error { message: String },
}

/// Authority is bound to the package opened by Sovra. Updating, removing or
/// switching off that package invalidates the view even if it keeps sending IPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceGrant {
    pub plugin_id: String,
    pub package_sha256: String,
}

impl WorkspaceGrant {
    pub fn check(&self, library: &super::PluginLibrary) -> Result<(), SkillError> {
        if library.installed.iter().any(|installed| {
            installed.enabled
                && installed.entry.id == self.plugin_id
                && installed.entry.sha256 == self.package_sha256
                && installed.entry.api_version == WORKSPACE_API_VERSION
        }) {
            Ok(())
        } else {
            Err(error(
                "This workspace is no longer allowed to run. Reopen it from Plugins after reviewing its current version.",
            ))
        }
    }
}

/// Publisher contract, beside optional `sovra-plugin.json` and `plugin.wasm`.
/// Hashes cover exact UTF-8 bytes, including line endings. Only these files are read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceManifest {
    /// Optional alpha stats destination. This suggests a server, never grants
    /// network access or permission to send stats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats_server: Option<crate::server::ServerAddress>,
    pub api_version: u32,
    pub title: String,
    pub description: String,
    pub entry: String,
    /// Separate data namespaces preserve a previous version's data on updates.
    pub state_version: u32,
    pub assets: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginWorkspace {
    pub manifest: WorkspaceManifest,
    pub assets: BTreeMap<String, String>,
}

impl WorkspaceManifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, SkillError> {
        if bytes.len() > 32 * 1024 {
            return Err(error("The workspace description is larger than 32 KB."));
        }
        let manifest: Self = serde_json::from_slice(bytes)
            .map_err(|_| error("sovra-workspace.json is not a supported workspace description."))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), SkillError> {
        if self.api_version != WORKSPACE_API_VERSION
            || !short_text(&self.title, 120)
            || !short_text(&self.description, 1000)
            || self.state_version == 0
            || self.assets.is_empty()
            || self.assets.len() > MAX_WORKSPACE_ASSETS
            || workspace_asset_type(&self.entry) != Some("text/html; charset=utf-8")
            || !self.assets.contains_key(&self.entry)
        {
            return Err(error(
                "The workspace needs a title, description, supported version and an included HTML starting page.",
            ));
        }
        let mut names = BTreeSet::new();
        for (path, checksum) in &self.assets {
            if workspace_asset_type(path).is_none()
                || !names.insert(path.to_ascii_lowercase())
                || checksum.len() != 64
                || !checksum
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err(error(
                    "Workspace files need unique safe paths inside workspace/ and lowercase SHA-256 checksums.",
                ));
            }
        }
        Ok(())
    }

    /// Preflight the complete list before downloading any assets. A missing file
    /// fails the whole install, rather than leaving an interface partly working.
    pub fn check_files(&self, files: &BTreeMap<String, u64>) -> Result<(), SkillError> {
        self.validate()?;
        let mut total = 0;
        for path in self.assets.keys() {
            let size = files.get(path).ok_or_else(|| {
                error("A file listed in sovra-workspace.json is missing from the repository.")
            })?;
            if *size > MAX_WORKSPACE_ASSET_BYTES as u64 {
                return Err(error("A workspace file is larger than 512 KB."));
            }
            total += size;
        }
        if total > MAX_WORKSPACE_BYTES as u64 {
            return Err(error("Workspace files are larger than 2 MB together."));
        }
        Ok(())
    }

    pub fn with_assets(
        self,
        assets: BTreeMap<String, String>,
    ) -> Result<PluginWorkspace, SkillError> {
        let workspace = PluginWorkspace {
            manifest: self,
            assets,
        };
        workspace.validate()?;
        Ok(workspace)
    }
}

impl PluginWorkspace {
    pub fn validate(&self) -> Result<(), SkillError> {
        let files = self
            .assets
            .iter()
            .map(|(path, text)| (path.clone(), text.len() as u64))
            .collect();
        self.manifest.check_files(&files)?;
        if self.assets.len() != self.manifest.assets.len()
            || self.assets.iter().any(|(path, text)| {
                self.manifest.assets.get(path) != Some(&sha256_hex(text.as_bytes()))
            })
        {
            return Err(error(
                "Workspace files do not match their published checksums. Nothing was opened.",
            ));
        }
        Ok(())
    }
}

/// A deliberately small set of text formats. Encoded separators, dot segments,
/// Windows path aliases and queries are refused before any URL or path is built.
pub fn workspace_asset_type(path: &str) -> Option<&'static str> {
    if path.len() > 200
        || !path.starts_with("workspace/")
        || !path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/_-.".contains(&byte))
        || path.split('/').any(|part| {
            part.is_empty()
                || part.starts_with('.')
                || part.ends_with('.')
                || matches!(
                    part.split('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .as_str(),
                    "con"
                        | "prn"
                        | "aux"
                        | "nul"
                        | "com1"
                        | "com2"
                        | "com3"
                        | "com4"
                        | "com5"
                        | "com6"
                        | "com7"
                        | "com8"
                        | "com9"
                        | "lpt1"
                        | "lpt2"
                        | "lpt3"
                        | "lpt4"
                        | "lpt5"
                        | "lpt6"
                        | "lpt7"
                        | "lpt8"
                        | "lpt9"
                )
        })
    {
        return None;
    }
    match path.rsplit('.').next()? {
        "html" => Some("text/html; charset=utf-8"),
        "js" | "mjs" => Some("text/javascript; charset=utf-8"),
        "css" => Some("text/css; charset=utf-8"),
        "json" => Some("application/json; charset=utf-8"),
        "svg" => Some("image/svg+xml"),
        "txt" => Some("text/plain; charset=utf-8"),
        _ => None,
    }
}

/// The browser cannot choose a plugin, session, command or filesystem path. The
/// host attaches identity from the view that delivered this bounded message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRequest {
    pub version: u32,
    pub request_id: u32,
    pub action: WorkspaceAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceAction {
    /// Opens a native preview; no network IO or credential access for the plugin.
    PrepareStats {
        stats: crate::server::ServerStats,
    },
    ReadState {},
    SaveState {
        expected_revision: u64,
        value: Value,
    },
    /// Only a tool declared by this same approved package can be called.
    CallTool {
        name: String,
        arguments: Value,
    },
    /// Measures for this plugin's own allowed activity. The host supplies the
    /// plugin identity; the request cannot name a wider consent.
    QueryMining {
        query: crate::mining::HostQuery,
    },
}

impl WorkspaceRequest {
    pub fn parse(bytes: &[u8]) -> Result<Self, SkillError> {
        if bytes.len() > MAX_WORKSPACE_MESSAGE_BYTES {
            return Err(error("The workspace request is too large."));
        }
        let request: Self = serde_json::from_slice(bytes)
            .map_err(|_| error("The workspace sent an unsupported request."))?;
        if request.version != 1 || request.request_id == 0 {
            return Err(error(
                "The workspace request needs a supported version and a request number.",
            ));
        }
        match &request.action {
            WorkspaceAction::PrepareStats { stats } => {
                stats.validate().map_err(|message| error(&message))?;
            }
            WorkspaceAction::ReadState {} => {}
            WorkspaceAction::SaveState { value, .. } => check_workspace_state(value)?,
            WorkspaceAction::CallTool { name, arguments } => {
                if name.is_empty()
                    || name.len() > 69
                    || !name.bytes().all(|byte| {
                        byte.is_ascii_lowercase()
                            || byte.is_ascii_digit()
                            || matches!(byte, b'_' | b'.' | b'-')
                    })
                    || !arguments.is_object()
                    || serde_json::to_vec(arguments).map_or(true, |bytes| bytes.len() > 16 * 1024)
                {
                    return Err(error("The workspace tool request is not valid."));
                }
            }
            WorkspaceAction::QueryMining { query } => {
                if query.include_excluded || query.other_plugin.is_some() || query.text.len() > 200
                {
                    return Err(error(
                        "A plugin cannot widen its consent or read another plugin's observations.",
                    ));
                }
                if query.experience.as_ref().is_some_and(|activity| {
                    activity.is_empty()
                        || activity.len() > 64
                        || !activity.bytes().all(|byte| {
                            byte.is_ascii_lowercase()
                                || byte.is_ascii_digit()
                                || matches!(byte, b'-' | b'_' | b'.' | b':')
                        })
                }) {
                    return Err(error("The pattern question was not valid."));
                }
            }
        }
        Ok(request)
    }
}

pub fn check_workspace_state(value: &Value) -> Result<(), SkillError> {
    if !value.is_object()
        || serde_json::to_vec(value).map_or(true, |bytes| bytes.len() > MAX_WORKSPACE_STATE_BYTES)
    {
        return Err(error(
            "Workspace data must be a JSON object no larger than 64 KB.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
