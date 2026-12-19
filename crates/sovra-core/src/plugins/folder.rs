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

/// What `/install-plugin` was given: a GitHub address or a folder on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallTarget {
    /// Any address [`GitHubRepository::parse_install`] accepts, as typed.
    GitHub(String),
    Folder(PathBuf),
}

/// Reads what was pasted after `/install-plugin`. `home` expands a leading `~`.
pub fn install_target(input: &str, home: Option<&Path>) -> Result<InstallTarget, SkillError> {
    let text = input.trim().trim_matches(['"', '\'']).trim();
    if text.is_empty() {
        return Err(SkillError(
            "Paste a plugin's GitHub address or a folder's full path after /install-plugin, like /install-plugin https://github.com/owner/plugin.".into(),
        ));
    }
    let text = text.strip_prefix(FOLDER_SOURCE_PREFIX).unwrap_or(text);
    if let Some(rest) = text
        .strip_prefix("~/")
        .or_else(|| text.strip_prefix("~\\"))
        .or_else(|| (text == "~").then_some(""))
    {
        return home
            .map(|home| InstallTarget::Folder(home.join(rest)))
            .ok_or_else(|| {
                SkillError(
                    "Sovra can't find your home folder. Paste the folder's full path.".into(),
                )
            });
    }
    if Path::new(text).is_absolute() || windows_drive(text) {
        return Ok(InstallTarget::Folder(PathBuf::from(text)));
    }
    if text.starts_with('.') {
        return Err(SkillError(
            "Paste the folder's full path, starting with / (or a drive like C:\\ on Windows)."
                .into(),
        ));
    }
    GitHubRepository::parse_install(text).map(|_| InstallTarget::GitHub(text.to_owned()))
}

/// `C:\plugins\dice` or `C:/plugins/dice`, which only Windows calls absolute.
fn windows_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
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
    use super::{InstallTarget, install_target};
    use std::path::{Path, PathBuf};

    #[test]
    fn install_plugin_takes_any_github_address_or_a_folder() {
        let home = Path::new("/home/someone");
        for address in [
            "https://github.com/Sovra-AI/sovra-lucky-dice-plugin",
            "git@github.com:Sovra-AI/sovra-lucky-dice-plugin.git",
            "Sovra-AI/sovra-lucky-dice-plugin",
            "  \"github.com/Sovra-AI/sovra-lucky-dice-plugin\" ",
        ] {
            assert!(
                matches!(
                    install_target(address, Some(home)),
                    Ok(InstallTarget::GitHub(_))
                ),
                "{address}"
            );
        }
        let mut folders = vec![
            ("~/plugins/dice", "/home/someone/plugins/dice"),
            ("C:\\plugins\\dice", "C:\\plugins\\dice"),
        ];
        if cfg!(unix) {
            // A path that starts with `/` is a full path only here.
            folders.extend([
                ("/home/someone/dice", "/home/someone/dice"),
                ("file:///home/someone/dice", "/home/someone/dice"),
                ("'/tmp/my plugin'", "/tmp/my plugin"),
            ]);
        } else {
            folders.push(("file://C:\\plugins\\dice", "C:\\plugins\\dice"));
        }
        for (typed, folder) in folders {
            assert_eq!(
                install_target(typed, Some(home)),
                Ok(InstallTarget::Folder(PathBuf::from(folder))),
                "{typed}"
            );
        }
        for wrong in ["", "   ", "./dice", "https://example.com/dice"] {
            let error = install_target(wrong, Some(home)).expect_err(wrong);
            assert!(!error.0.is_empty(), "{wrong}");
        }
        assert!(install_target("~/dice", None).is_err());
    }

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
