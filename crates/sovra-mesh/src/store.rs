//! Group records on disk: one JSON file per group, each replaced atomically.
//!
//! The record is small (a group's signed history) and written rarely, so plain file
//! IO is enough. A temporary file plus rename means a crash mid-write never leaves a
//! half-written record, and on Unix the file is readable by its owner only.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

use std::sync::Arc;

use sovra_core::SharedVaultCipher;
use sovra_core::group::{GroupRecord, GroupStore, GroupStoreError, GroupStores};
use sovra_core::vault::is_encrypted_blob;

const GROUPS_VAULT_DOMAIN: &str = "groups/store";

/// Numbers each save, for its temporary file's name.
static NEXT_SAVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Saves the group record as `<dir>/group.json`.
#[derive(Debug, Clone)]
pub struct FileGroupStore {
    path: PathBuf,
    vault: SharedVaultCipher,
}

impl FileGroupStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            path: dir.into().join("group.json"),
            vault: SharedVaultCipher::plaintext(),
        }
    }

    #[must_use]
    pub fn with_vault(mut self, vault: SharedVaultCipher) -> Self {
        self.vault = vault;
        self
    }

    /// The record kept in `<dir>/<name>`, for a computer's further groups.
    fn named(dir: &std::path::Path, name: &str, vault: SharedVaultCipher) -> Self {
        Self {
            path: dir.join(name),
            vault,
        }
    }

    fn aad(&self) -> &[u8] {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("group.json")
            .as_bytes()
    }

    /// Atomically encrypts (`encrypt = true`) or decrypts (`encrypt = false`) this
    /// group's record file on disk under the configured vault cipher.
    pub fn migrate_vault(&self, encrypt: bool) -> Result<(), GroupStoreError> {
        self.vault
            .cipher()
            .map_err(|error| GroupStoreError::Write(error.to_string()))?;
        if encrypt && !self.vault.is_unlocked() {
            return Err(GroupStoreError::Write(
                "Local encryption must be unlocked before encrypting group data.".into(),
            ));
        }
        let raw = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(GroupStoreError::Read(error.to_string())),
        };
        let transformed = if encrypt {
            if is_encrypted_blob(&raw) {
                return Ok(());
            }
            self.vault
                .encrypt_for(GROUPS_VAULT_DOMAIN, self.aad(), &raw)
                .map_err(|error| GroupStoreError::Write(error.to_string()))?
        } else {
            if !is_encrypted_blob(&raw) {
                return Ok(());
            }
            self.vault
                .decrypt_for(GROUPS_VAULT_DOMAIN, self.aad(), &raw)
                .map_err(|error| GroupStoreError::Read(error.to_string()))?
        };
        self.write_bytes(&transformed)
    }

    fn read(&self) -> Result<GroupRecord, GroupStoreError> {
        self.vault
            .cipher()
            .map_err(|error| GroupStoreError::Read(error.to_string()))?;
        match fs::read(&self.path) {
            Ok(bytes) => {
                let plain = self
                    .vault
                    .decrypt_for(GROUPS_VAULT_DOMAIN, self.aad(), &bytes)
                    .map_err(|error| GroupStoreError::Read(error.to_string()))?;
                serde_json::from_slice(&plain)
                    .map_err(|error| GroupStoreError::Read(error.to_string()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(GroupRecord::default())
            }
            Err(error) => Err(GroupStoreError::Read(error.to_string())),
        }
    }

    fn write(&self, record: &GroupRecord) -> Result<(), GroupStoreError> {
        // Compact: the record is the group's whole signed history, written
        // again on every save, and nobody reads the file by eye.
        let bytes = serde_json::to_vec(record)
            .map_err(|error| GroupStoreError::Write(error.to_string()))?;
        let stored = self
            .vault
            .encrypt_for(GROUPS_VAULT_DOMAIN, self.aad(), &bytes)
            .map_err(|error| GroupStoreError::Write(error.to_string()))?;
        self.write_bytes(&stored)
    }

    fn write_bytes(&self, bytes: &[u8]) -> Result<(), GroupStoreError> {
        let write = |error: std::io::Error| GroupStoreError::Write(error.to_string());
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(write)?;
            #[cfg(unix)]
            set_dir_mode(dir);
        }
        // A name of its own for every save, so two saves that overlap never
        // write into each other's unfinished file.
        let save = NEXT_SAVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temporary = self
            .path
            .with_extension(format!("json.{}.{save}.tmp", std::process::id()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let written = options
            .open(&temporary)
            .and_then(|mut file| {
                file.write_all(bytes)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temporary, &self.path));
        if let Err(error) = written {
            // Best effort: an unfinished file is of no use to anyone.
            let _ = fs::remove_file(&temporary);
            return Err(write(error));
        }
        // The new name lives in the folder: without this a power cut straight
        // after can bring the old record back on some file systems.
        #[cfg(unix)]
        if let Some(dir) = self.path.parent() {
            fs::File::open(dir)
                .and_then(|dir| dir.sync_all())
                .map_err(write)?;
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl GroupStore for FileGroupStore {
    async fn load(&self) -> Result<GroupRecord, GroupStoreError> {
        self.read()
    }

    async fn save(&self, record: &GroupRecord) -> Result<(), GroupStoreError> {
        self.write(record)
    }

    async fn remove(&self) -> Result<(), GroupStoreError> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(GroupStoreError::Write(error.to_string())),
        }
    }
}

/// A file name for one more group: `group-<32 hex digits>.json`.
const MORE_PREFIX: &str = "group-";
const MORE_SUFFIX: &str = ".json";

/// The records of a computer's further groups, as `<dir>/group-<random>.json`
/// beside the first group's `group.json`.
#[derive(Debug, Clone)]
pub struct FileGroupStores {
    dir: PathBuf,
    vault: SharedVaultCipher,
}

impl FileGroupStores {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            vault: SharedVaultCipher::plaintext(),
        }
    }

    #[must_use]
    pub fn with_vault(mut self, vault: SharedVaultCipher) -> Self {
        self.vault = vault;
        self
    }

    /// Atomically encrypts (`encrypt = true`) or decrypts (`encrypt = false`)
    /// `group.json` and every `group-<hex>.json` file in `self.dir`.
    pub fn migrate_vault(&self, encrypt: bool) -> Result<(), GroupStoreError> {
        self.vault
            .cipher()
            .map_err(|error| GroupStoreError::Write(error.to_string()))?;
        if encrypt && !self.vault.is_unlocked() {
            return Err(GroupStoreError::Write(
                "Local encryption must be unlocked before encrypting group data.".into(),
            ));
        }
        FileGroupStore::named(&self.dir, "group.json", self.vault.clone())
            .migrate_vault(encrypt)?;
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(GroupStoreError::Read(error.to_string())),
        };
        for entry in entries {
            let entry = entry.map_err(|error| GroupStoreError::Read(error.to_string()))?;
            let Some(name) = entry.file_name().into_string().ok() else {
                continue;
            };
            if Self::is_record(&name) {
                FileGroupStore::named(&self.dir, &name, self.vault.clone())
                    .migrate_vault(encrypt)?;
            }
        }
        Ok(())
    }

    /// Whether `name` is a further group's record and nothing else in the folder
    /// (the first group, a half-written temporary file, anything foreign).
    fn is_record(name: &str) -> bool {
        name.strip_prefix(MORE_PREFIX)
            .and_then(|rest| rest.strip_suffix(MORE_SUFFIX))
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

#[async_trait::async_trait]
impl GroupStores for FileGroupStores {
    async fn existing(&self) -> Vec<Arc<dyn GroupStore>> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| Self::is_record(name))
            .collect();
        // The same order on every start, so the list of groups does not shuffle.
        names.sort();
        names
            .iter()
            .map(|name| {
                Arc::new(FileGroupStore::named(&self.dir, name, self.vault.clone()))
                    as Arc<dyn GroupStore>
            })
            .collect()
    }

    fn fresh(&self) -> Option<Arc<dyn GroupStore>> {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).ok()?;
        let hex = id.iter().fold(String::with_capacity(32), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        });
        Some(Arc::new(FileGroupStore::named(
            &self.dir,
            &format!("{MORE_PREFIX}{hex}{MORE_SUFFIX}"),
            self.vault.clone(),
        )))
    }
}

#[cfg(unix)]
fn set_dir_mode(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn file_group_store_enforces_owner_only_dir_and_file_modes() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!(
            "sovra-mesh-file-perms-{}-{}",
            std::process::id(),
            NEXT_SAVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creates dir");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("sets permissive mode");

        let store = FileGroupStore::new(&dir);
        store
            .save(&GroupRecord::default())
            .await
            .expect("saves group record");

        let dir_mode = fs::metadata(&dir).expect("dir exists").permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700, "groups directory must be owner-only 0700");

        let file_mode = fs::metadata(dir.join("group.json"))
            .expect("file exists")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600, "group.json must be owner-only 0600");

        fs::remove_dir_all(&dir).expect("cleans up");
    }
}
