//! Private, atomic persistence for downloaded declarative plugins. The same
//! bounded file helpers as imported skills keep package data out of executables.

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, atomic::Ordering};

use sovra_core::plugins::{
    MAX_PLUGIN_LIBRARY_BYTES, MAX_WORKSPACE_STATE_BYTES, PluginEntry, PluginLibrary, PluginPackage,
    PluginSkill, PluginStore, WorkspaceData, check_workspace_state, package_limit,
    repository_skill, workspace_data_file,
};
use sovra_core::skills::SkillError;
use sovra_core::vault::is_encrypted_blob;
use sovra_core::{SharedVaultCipher, VaultError};

use crate::{NEXT_WRITE, io_error, private_directory, private_write, read_bytes};

const PLUGINS_VAULT_DOMAIN: &str = "plugins/store";
const VAULT_ENVELOPE_OVERHEAD: usize = 1024;

#[derive(Debug)]
pub struct LocalPluginStore {
    directory: PathBuf,
    writes: Mutex<()>,
    vault: SharedVaultCipher,
}

impl LocalPluginStore {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            writes: Mutex::new(()),
            vault: SharedVaultCipher::plaintext(),
        }
    }

    #[must_use]
    pub fn with_vault(mut self, vault: SharedVaultCipher) -> Self {
        self.vault = vault;
        self
    }

    /// Atomically encrypts (`encrypt = true`) or decrypts (`encrypt = false`)
    /// `plugins.json` and plugin workspace data files under the configured vault cipher.
    pub fn migrate_vault(&self, encrypt: bool) -> Result<(), SkillError> {
        let _guard = self
            .writes
            .lock()
            .map_err(|_| SkillError("Plugin storage is unavailable.".into()))?;
        self.vault
            .cipher()
            .map_err(|error| vault_skill_error(&error))?;
        if encrypt && !self.vault.is_unlocked() {
            return Err(SkillError(
                "Local encryption must be unlocked before encrypting plugin data.".into(),
            ));
        }
        let entries = match fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(io_error(&error)),
        };
        for entry in entries {
            let entry = entry.map_err(|error| io_error(&error))?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let limit = if name == "plugins.json" {
                MAX_PLUGIN_LIBRARY_BYTES.saturating_add(VAULT_ENVELOPE_OVERHEAD)
            } else if is_workspace_data_file(&name) {
                MAX_WORKSPACE_STATE_BYTES
                    .saturating_add(128)
                    .saturating_add(VAULT_ENVELOPE_OVERHEAD)
            } else {
                continue;
            };
            let path = entry.path();
            let raw = read_bytes(&path, limit)?;
            let transformed = if encrypt {
                if is_encrypted_blob(&raw) {
                    continue;
                }
                self.vault
                    .encrypt_for(PLUGINS_VAULT_DOMAIN, name.as_bytes(), &raw)
                    .map_err(|error| vault_skill_error(&error))?
            } else {
                if !is_encrypted_blob(&raw) {
                    continue;
                }
                self.vault
                    .decrypt_for(PLUGINS_VAULT_DOMAIN, name.as_bytes(), &raw)
                    .map_err(|error| vault_skill_error(&error))?
            };
            self.write(&path, &transformed)?;
        }
        Ok(())
    }
}

impl PluginStore for LocalPluginStore {
    fn workspace_data(
        &self,
        plugin_id: &str,
        state_version: u32,
    ) -> Result<WorkspaceData, SkillError> {
        self.vault
            .cipher()
            .map_err(|error| vault_skill_error(&error))?;
        let name = workspace_data_file(plugin_id, state_version)?;
        private_directory(&self.directory)?;
        let path = self.directory.join(&name);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(WorkspaceData::default());
            }
            Err(error) => return Err(io_error(&error)),
            Ok(_) => {}
        }
        let raw = read_bytes(
            &path,
            MAX_WORKSPACE_STATE_BYTES
                .saturating_add(128)
                .saturating_add(VAULT_ENVELOPE_OVERHEAD),
        )?;
        let bytes = self
            .vault
            .decrypt_for(PLUGINS_VAULT_DOMAIN, name.as_bytes(), &raw)
            .map_err(|error| vault_skill_error(&error))?;
        if bytes.len() > MAX_WORKSPACE_STATE_BYTES + 128 {
            return Err(SkillError(
                "Saved workspace data exceeds the size limit.".into(),
            ));
        }
        let data: WorkspaceData = serde_json::from_slice(&bytes)
            .map_err(|_| SkillError("Saved workspace data could not be read. The file has been kept; no changes were made.".into()))?;
        check_workspace_state(&data.value)?;
        Ok(data)
    }

    fn save_workspace_data(
        &self,
        plugin_id: &str,
        state_version: u32,
        expected_revision: u64,
        value: serde_json::Value,
    ) -> Result<WorkspaceData, SkillError> {
        let _guard = self
            .writes
            .lock()
            .map_err(|_| SkillError("Plugin storage is unavailable.".into()))?;
        self.vault
            .cipher()
            .map_err(|error| vault_skill_error(&error))?;
        let data = self
            .workspace_data(plugin_id, state_version)?
            .save(expected_revision, value)?;
        let bytes = serde_json::to_vec(&data).map_err(|_| {
            SkillError(
                "Workspace data could not be saved. Your current draft has been kept on screen."
                    .into(),
            )
        })?;
        let name = workspace_data_file(plugin_id, state_version)?;
        let stored = self
            .vault
            .encrypt_for(PLUGINS_VAULT_DOMAIN, name.as_bytes(), &bytes)
            .map_err(|error| vault_skill_error(&error))?;
        self.write(&self.directory.join(name), &stored)?;
        Ok(data)
    }

    fn load(&self) -> Result<PluginLibrary, SkillError> {
        self.vault
            .cipher()
            .map_err(|error| vault_skill_error(&error))?;
        private_directory(&self.directory)?;
        let path = self.directory.join("plugins.json");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PluginLibrary::default());
            }
            Err(error) => return Err(io_error(&error)),
            Ok(_) => {}
        }
        let raw = read_bytes(
            &path,
            MAX_PLUGIN_LIBRARY_BYTES.saturating_add(VAULT_ENVELOPE_OVERHEAD),
        )?;
        let bytes = self
            .vault
            .decrypt_for(PLUGINS_VAULT_DOMAIN, b"plugins.json", &raw)
            .map_err(|error| vault_skill_error(&error))?;
        if bytes.len() > MAX_PLUGIN_LIBRARY_BYTES {
            return Err(SkillError(
                "The installed plugin library exceeds 8 MB.".into(),
            ));
        }
        let library: PluginLibrary = serde_json::from_slice(&bytes).map_err(|_| {
            SkillError(
                "The saved plugin library could not be read. Its contents have been preserved."
                    .into(),
            )
        })?;
        library.validate()?;
        Ok(library)
    }

    fn package(&self, entry: &PluginEntry) -> Result<PluginPackage, SkillError> {
        // Validate the entry before using its checksum as a path component.
        entry.validate()?;
        private_directory(&self.directory)?;
        let bytes = read_bytes(
            &self.directory.join(format!("{}.json", entry.sha256)),
            package_limit(&entry.package_url),
        )?;
        entry.verify_package(&bytes)
    }

    fn cache(&self, entry: &PluginEntry, bytes: &[u8]) -> Result<(), SkillError> {
        entry.verify_package(bytes)?;
        private_directory(&self.directory)?;
        let path = self.directory.join(format!("{}.json", entry.sha256));
        match fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(SkillError(
                    "A cached plugin must be a regular file, not a link or directory.".into(),
                ));
            }
            Ok(_) if self.package(entry).is_ok() => return Ok(()),
            // The replacement was verified against the same SHA above. Repairing
            // these bytes changes no version, permission, index or saved state.
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(&error)),
        }
        // Immutable content-addressed files can be shared by installations and
        // retained across updates; only the small index is rewritten.
        self.write(&path, bytes)
    }

    fn remove_unused(&self, library: &PluginLibrary) -> Result<usize, SkillError> {
        // Same lock as `save`, so the index and the files it names change in order.
        let _guard = self
            .writes
            .lock()
            .map_err(|_| SkillError("Plugin storage is unavailable.".into()))?;
        private_directory(&self.directory)?;
        // A crash mid-write leaves its staging file behind for good otherwise.
        crate::remove_stale_staging(&self.directory, crate::STALE_STAGING);
        let keep = library.package_files();
        let mut removed = 0;
        for item in fs::read_dir(&self.directory).map_err(|error| io_error(&error))? {
            let item = item.map_err(|error| io_error(&error))?;
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            // Only regular files shaped like a package are candidates; a link or folder
            // with that name was not written by this store.
            if PluginLibrary::is_package_file(&name)
                && !keep.contains(&name)
                && item
                    .file_type()
                    .map_err(|error| io_error(&error))?
                    .is_file()
            {
                fs::remove_file(item.path()).map_err(|error| io_error(&error))?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn read_skill_file(
        &self,
        folder: Option<&str>,
        content: &str,
    ) -> Result<PluginSkill, SkillError> {
        // Same parser as imported skill folders. Tool grants in `allowed-tools` are
        // dropped: plugin skills are instructions only.
        let skill = crate::format::decode_named(content, folder)?;
        let example = skill
            .metadata
            .get(sovra_core::skills::EXAMPLE_METADATA_KEY)
            .cloned()
            .unwrap_or_default();
        Ok(repository_skill(
            skill.name,
            &skill.title,
            &skill.description,
            skill.instructions,
        )?
        .with_example(&example))
    }

    fn package_folder(
        &self,
        folder: &std::path::Path,
    ) -> Result<sovra_core::plugins::FolderPackage, SkillError> {
        crate::repository::package_folder(folder, self)
    }

    fn save(&self, library: &PluginLibrary) -> Result<(), SkillError> {
        let _guard = self
            .writes
            .lock()
            .map_err(|_| SkillError("Plugin storage is unavailable.".into()))?;
        self.vault
            .cipher()
            .map_err(|error| vault_skill_error(&error))?;
        library.validate()?;
        let bytes = serde_json::to_vec(library)
            .map_err(|_| SkillError("The plugin library could not be saved.".into()))?;
        if bytes.len() > MAX_PLUGIN_LIBRARY_BYTES {
            return Err(SkillError(
                "The installed plugin library exceeds 8 MB.".into(),
            ));
        }
        let stored = self
            .vault
            .encrypt_for(PLUGINS_VAULT_DOMAIN, b"plugins.json", &bytes)
            .map_err(|error| vault_skill_error(&error))?;
        private_directory(&self.directory)?;
        let target = self.directory.join("plugins.json");
        if target
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            return Err(SkillError(
                "The plugin library cannot be a symbolic link.".into(),
            ));
        }
        self.write(&target, &stored)
    }
}

fn vault_skill_error(error: &VaultError) -> SkillError {
    SkillError(error.to_string())
}

fn is_workspace_data_file(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("workspace-")
        .and_then(|rest| rest.strip_suffix(".json"))
    else {
        return false;
    };
    let Some((hash, version)) = rest.split_once('-') else {
        return false;
    };
    hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && version.parse::<u32>().is_ok_and(|v| v > 0)
}

impl LocalPluginStore {
    fn write(&self, target: &std::path::Path, bytes: &[u8]) -> Result<(), SkillError> {
        let staging = self.directory.join(format!(
            ".write-{}-{}",
            std::process::id(),
            NEXT_WRITE.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| {
            private_write(&staging, bytes)?;
            fs::rename(&staging, target).map_err(|error| io_error(&error))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&staging);
        }
        result
    }
}
