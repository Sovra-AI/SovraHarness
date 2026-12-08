//! Group records on disk: one JSON file per group, each replaced atomically.
//!
//! The record is small (a group's signed history) and written rarely, so plain file
//! IO is enough. A temporary file plus rename means a crash mid-write never leaves a
//! half-written record, and on Unix the file is readable by its owner only.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

use std::sync::Arc;

use sovra_core::group::{GroupRecord, GroupStore, GroupStoreError, GroupStores};

/// Numbers each save, for its temporary file's name.
static NEXT_SAVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Saves the group record as `<dir>/group.json`.
#[derive(Debug, Clone)]
pub struct FileGroupStore {
    path: PathBuf,
}

impl FileGroupStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            path: dir.into().join("group.json"),
        }
    }

    /// The record kept in `<dir>/<name>`, for a computer's further groups.
    fn named(dir: &std::path::Path, name: &str) -> Self {
        Self {
            path: dir.join(name),
        }
    }

    fn read(&self) -> Result<GroupRecord, GroupStoreError> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| GroupStoreError::Read(error.to_string())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(GroupRecord::default())
            }
            Err(error) => Err(GroupStoreError::Read(error.to_string())),
        }
    }

    fn write(&self, record: &GroupRecord) -> Result<(), GroupStoreError> {
        let write = |error: std::io::Error| GroupStoreError::Write(error.to_string());
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(write)?;
        }
        // Compact: the record is the group's whole signed history, written
        // again on every save, and nobody reads the file by eye.
        let bytes = serde_json::to_vec(record)
            .map_err(|error| GroupStoreError::Write(error.to_string()))?;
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
                file.write_all(&bytes)?;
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
}

impl FileGroupStores {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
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
            .map(|name| Arc::new(FileGroupStore::named(&self.dir, name)) as Arc<dyn GroupStore>)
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
        )))
    }
}
