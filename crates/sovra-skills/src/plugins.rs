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

use crate::{NEXT_WRITE, io_error, private_directory, private_write, read_bytes};

#[derive(Debug)]
pub struct LocalPluginStore {
    directory: PathBuf,
    writes: Mutex<()>,
}

impl LocalPluginStore {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            writes: Mutex::new(()),
        }
    }
}

impl PluginStore for LocalPluginStore {
    fn workspace_data(
        &self,
        plugin_id: &str,
        state_version: u32,
    ) -> Result<WorkspaceData, SkillError> {
        let name = workspace_data_file(plugin_id, state_version)?;
        private_directory(&self.directory)?;
        let path = self.directory.join(name);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(WorkspaceData::default());
            }
            Err(error) => return Err(io_error(&error)),
            Ok(_) => {}
        }
        let bytes = read_bytes(&path, MAX_WORKSPACE_STATE_BYTES + 128)?;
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
        let data = self
            .workspace_data(plugin_id, state_version)?
            .save(expected_revision, value)?;
        let bytes = serde_json::to_vec(&data).map_err(|_| {
            SkillError(
                "Workspace data could not be saved. Your current draft has been kept on screen."
                    .into(),
            )
        })?;
        self.write(
            &self
                .directory
                .join(workspace_data_file(plugin_id, state_version)?),
            &bytes,
        )?;
        Ok(data)
    }

    fn load(&self) -> Result<PluginLibrary, SkillError> {
        private_directory(&self.directory)?;
        let path = self.directory.join("plugins.json");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PluginLibrary::default());
            }
            Err(error) => return Err(io_error(&error)),
            Ok(_) => {}
        }
        let bytes = read_bytes(&path, MAX_PLUGIN_LIBRARY_BYTES)?;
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
        library.validate()?;
        let bytes = serde_json::to_vec(library)
            .map_err(|_| SkillError("The plugin library could not be saved.".into()))?;
        if bytes.len() > MAX_PLUGIN_LIBRARY_BYTES {
            return Err(SkillError(
                "The installed plugin library exceeds 8 MB.".into(),
            ));
        }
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
        self.write(&target, &bytes)
    }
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
