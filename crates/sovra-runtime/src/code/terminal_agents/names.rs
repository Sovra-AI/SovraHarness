//! The person's own names for sessions of other programs, so a list of them can be
//! read at a glance. One private JSON file beside the saved projects; nothing is
//! written into the other program's own records.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::private_storage::{io_error, private_directory, write_private_now};

const FILE: &str = "session-names.json";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Names kept; the one given longest ago is forgotten first.
const MAX_NAMES: usize = 2_000;

#[derive(Default, Clone, Serialize, Deserialize)]
struct Saved {
    /// Which session ([`sovra_core::code::terminal_agents::Agent::name_key`]) and
    /// what it is called, the last given at the end.
    #[serde(default)]
    names: Vec<(String, String)>,
}

/// Without a folder the names last until Sovra closes: a file that could not be
/// read is never written over.
#[derive(Default)]
pub(in crate::code) struct SessionNames {
    directory: Option<PathBuf>,
    saved: Saved,
}

impl SessionNames {
    pub(in crate::code) fn load(directory: &Path) -> Result<Self, String> {
        private_directory(directory)?;
        let path = directory.join(FILE);
        let saved = match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.len() > MAX_FILE_BYTES => {
                return Err("The saved session names are too large to read.".into());
            }
            Ok(_) => {
                let bytes = std::fs::read(&path).map_err(|error| io_error(&error))?;
                serde_json::from_slice(&bytes)
                    .map_err(|_| "The saved session names could not be read.".to_owned())?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(error) => return Err(io_error(&error)),
        };
        Ok(Self {
            directory: Some(directory.to_owned()),
            saved,
        })
    }

    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.saved
            .names
            .iter()
            .find(|(known, _)| known == key)
            .map(|(_, name)| name.as_str())
    }

    /// Gives `key` this name, or takes its name away.
    pub(super) fn set(&mut self, key: String, name: Option<String>) -> Result<(), String> {
        if self.get(&key) == name.as_deref() {
            return Ok(());
        }
        let mut next = self.saved.clone();
        next.names.retain(|(known, _)| *known != key);
        next.names.extend(name.map(|name| (key, name)));
        let over = next.names.len().saturating_sub(MAX_NAMES);
        next.names.drain(..over);
        if let Some(directory) = &self.directory {
            let bytes = serde_json::to_vec_pretty(&next)
                .map_err(|_| "Could not encode the session names.".to_owned())?;
            write_private_now(directory, FILE, &bytes)?;
        }
        self.saved = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_kept_after_a_restart_and_can_be_taken_away() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("code");
        let mut names = SessionNames::load(&folder).unwrap();
        names
            .set("codex:one".into(), Some("Sign-up page".into()))
            .unwrap();
        names
            .set("claude:two".into(), Some("Tests".into()))
            .unwrap();
        names
            .set("codex:one".into(), Some("Sign-up form".into()))
            .unwrap();
        let mut again = SessionNames::load(&folder).unwrap();
        assert_eq!(again.get("codex:one"), Some("Sign-up form"));
        assert_eq!(again.get("claude:two"), Some("Tests"));
        again.set("codex:one".into(), None).unwrap();
        assert_eq!(SessionNames::load(&folder).unwrap().get("codex:one"), None);
    }

    #[test]
    fn a_broken_file_is_reported_and_kept() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("code");
        SessionNames::load(&folder).unwrap();
        std::fs::write(folder.join(FILE), b"not json").unwrap();
        assert!(SessionNames::load(&folder).is_err());
        let mut names = SessionNames::default();
        names
            .set("codex:one".into(), Some("Only for now".into()))
            .unwrap();
        assert_eq!(names.get("codex:one"), Some("Only for now"));
        assert_eq!(std::fs::read(folder.join(FILE)).unwrap(), b"not json");
    }

    #[test]
    fn the_oldest_name_goes_first_when_there_are_too_many() {
        let mut names = SessionNames::default();
        for number in 0..=MAX_NAMES {
            names
                .set(format!("codex:{number}"), Some("n".into()))
                .unwrap();
        }
        assert_eq!(names.get("codex:0"), None);
        assert_eq!(names.saved.names.len(), MAX_NAMES);
    }
}
