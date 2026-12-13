//! Plugins added from a folder on this computer: how the folder is named as the
//! plugin's source, and which identity its package gets. Reading the folder is IO
//! and lives in the skills adapter behind [`super::PluginStore::package_folder`].

use std::path::{Path, PathBuf};

use super::GitHubRepository;
use crate::skills::SkillError;

/// The source of a folder plugin is its absolute path after this prefix.
pub const FOLDER_SOURCE_PREFIX: &str = "file://";
/// Folder plugins are packaged as the repository `local/<folder name>`, so their
/// ids (`io.github.local.<name>`) never clash with a plugin added from GitHub.
pub const FOLDER_OWNER: &str = "local";
/// Any valid commit: a folder has no pushed commit.
pub const FOLDER_COMMIT: &str = "0000000000000000000000000000000000000000";

/// A package read from a folder: its entry, bytes, and anything left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPackage {
    pub entry: super::PluginEntry,
    pub bytes: Vec<u8>,
    pub left_out: Vec<String>,
}

/// The source recorded for a plugin added from `folder`. `None` when the path is
/// not absolute or not readable text, which a saved library could not round-trip.
pub fn folder_source(folder: &Path) -> Option<String> {
    let text = folder.to_str()?;
    folder
        .is_absolute()
        .then(|| format!("{FOLDER_SOURCE_PREFIX}{text}"))
}

/// The folder a plugin was added from, when its source is a folder.
pub fn source_folder(source: &str) -> Option<PathBuf> {
    let path = PathBuf::from(source.strip_prefix(FOLDER_SOURCE_PREFIX)?);
    path.is_absolute().then_some(path)
}

/// The repository identity a folder's package is built under: `local/<name>`,
/// with the folder's name made into a valid GitHub-style name.
pub fn folder_repository(folder: &Path) -> Result<GitHubRepository, SkillError> {
    let name: String = folder
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches(|c| matches!(c, '-' | '.'));
    if name.is_empty() {
        return Err(SkillError(
            "Choose the plugin's own folder, the one with its skills inside.".into(),
        ));
    }
    GitHubRepository::parse(&format!("{FOLDER_OWNER}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn absolute(path: &str) -> PathBuf {
        std::env::temp_dir().join(path)
    }

    #[test]
    fn a_folder_source_round_trips_and_needs_an_absolute_path() {
        let folder = absolute("My Plugin");
        let source = folder_source(&folder).expect("absolute");
        assert!(source.starts_with(FOLDER_SOURCE_PREFIX));
        assert_eq!(source_folder(&source), Some(folder));
        assert_eq!(folder_source(Path::new("relative/plugin")), None);
        assert_eq!(source_folder("https://github.com/owner/repo"), None);
        assert_eq!(source_folder("file://relative"), None);
    }

    #[test]
    fn a_folder_becomes_a_local_repository_name() {
        let repository = folder_repository(&absolute("Lucky Dice!")).expect("name");
        assert_eq!(repository.owner, FOLDER_OWNER);
        assert_eq!(repository.name, "lucky-dice");
        assert_eq!(repository.plugin_id(), "io.github.local.lucky-dice");
        assert!(folder_repository(Path::new("/")).is_err());
    }
}
