//! One small private file per agent that is in the middle of something, beside the
//! conversations and under the same writer lock: `unfinished/<session id>.json`.
//! Kept apart so a saved conversation stays readable by an older Sovra. Blocking.

use super::Store;
use crate::private_storage::{private_directory, read_private_vault_now, write_private_vault_now};
use crate::vault::DOMAIN_CODE;
use sovra_core::code::unfinished::Unfinished;
use std::path::{Path, PathBuf};

/// Far above what a bounded record takes, even when every character is escaped.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn name(id: &str) -> Result<String, String> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid Code conversation identity.".into());
    }
    Ok(format!("{id}.json"))
}

/// Whether any record is kept under `directory`, without opening the storage.
pub(in crate::code) fn any_unfinished(directory: &Path) -> bool {
    std::fs::read_dir(directory.join("unfinished")).is_ok_and(|files| {
        files
            .flatten()
            .any(|file| file.path().extension().is_some_and(|ext| ext == "json"))
    })
}

impl Store {
    fn unfinished_directory(&self) -> PathBuf {
        self.directory.join("unfinished")
    }

    pub(in crate::code) fn write_unfinished(&self, id: &str, bytes: &[u8]) -> Result<(), String> {
        write_private_vault_now(
            &self.unfinished_directory(),
            &name(id)?,
            DOMAIN_CODE,
            &self.vault,
            bytes,
        )
    }

    pub(in crate::code) fn remove_unfinished(&self, id: &str) -> Result<(), String> {
        match std::fs::remove_file(self.unfinished_directory().join(name(id)?)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!(
                "Could not remove the note about unfinished work: {}.",
                error.kind()
            )),
            _ => Ok(()),
        }
    }

    /// Moves a record that cannot be read out of the way, keeping it.
    pub(in crate::code) fn set_unfinished_aside(&self, id: &str) -> Result<(), String> {
        let directory = self.unfinished_directory();
        let from = directory.join(name(id)?);
        let free = (1..1000)
            .map(|n| directory.join(format!("{id}.unreadable-{n}")))
            .find(|path| std::fs::symlink_metadata(path).is_err())
            .ok_or("Too many unreadable notes are kept already.")?;
        std::fs::rename(from, free)
            .map_err(|error| format!("Could not set an unreadable note aside: {}.", error.kind()))
    }

    /// Every record, by agent, with the reason for one that cannot be read. Nothing
    /// is changed.
    pub(in crate::code) fn unfinished(&self) -> Vec<(String, Result<Unfinished, String>)> {
        let directory = self.unfinished_directory();
        let Ok(files) = std::fs::read_dir(&directory) else {
            return Vec::new();
        };
        let checked = private_directory(&directory);
        let mut found: Vec<_> = files
            .flatten()
            .filter_map(|file| {
                let file = file.file_name().into_string().ok()?;
                let id = file.strip_suffix(".json")?;
                name(id).ok()?;
                let record = checked.clone().and_then(|()| self.read_unfinished(id));
                Some((id.to_owned(), record))
            })
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    fn read_unfinished(&self, id: &str) -> Result<Unfinished, String> {
        let filename = name(id)?;
        let bytes = read_private_vault_now(
            &self.unfinished_directory(),
            &filename,
            DOMAIN_CODE,
            &self.vault,
            MAX_BYTES,
        )
        .map_err(|error| {
            if error.contains("exceeds its limit") {
                "It is too large.".into()
            } else {
                error
            }
        })?;
        let record: Unfinished =
            serde_json::from_slice(&bytes).map_err(|_| "It is damaged.".to_owned())?;
        record.validate(id)?;
        Ok(record)
    }
}
