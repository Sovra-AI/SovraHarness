//! A single-writer, versioned metadata book; failed reads never become empty saves.

mod conversation;
mod unfinished;
#[cfg(test)]
pub(super) use conversation::held;
pub(super) use conversation::{Conversation, RewindPoint};
pub(super) use unfinished::any_unfinished;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    path::PathBuf,
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use sovra_core::code::CodeSessionSummary;

use crate::private_storage::{
    private_directory, private_file, read_private_vault_now, write_private_vault_owned,
};
use crate::vault::DOMAIN_CODE;
use sovra_core::SharedVaultCipher;

pub(super) const MAX_SESSIONS: usize = 512;
/// What every start says once [`MAX_SESSIONS`] are kept. Archived agents count
/// too (the saved list holds them so they can be restored), so archiving does not
/// make room, and the words do not suggest it.
pub(super) const FULL: &str = "Sovra already keeps as many sessions as it can hold (512, archived ones included), so no new session can start. All your sessions and their work are still here.";
const MAX_BOOK_BYTES: u64 = 4 * 1024 * 1024;
const VERSION: u32 = 1;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Book {
    version: u32,
    pub(super) sessions: Vec<CodeSessionSummary>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) goals: BTreeMap<String, sovra_core::code::goal::GoalState>,
    #[serde(default)]
    pub(super) goal_serial: u64,
    /// What each agent's last request ran on, so its card can name its model
    /// after a restart, before it runs again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) ran_on: BTreeMap<String, sovra_core::code::RanOn>,
    /// Counts only. Loading Sessions shouldn't read all the conversation files.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) subagents: BTreeMap<String, usize>,
    /// The pull request Sovra opened for each session, as last read, so it is
    /// still known (and looked at again) after a restart.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) pull_requests: BTreeMap<String, sovra_core::code::pull_requests::PullRequest>,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            version: VERSION,
            sessions: Vec::new(),
            goals: BTreeMap::new(),
            goal_serial: 0,
            ran_on: BTreeMap::new(),
            subagents: BTreeMap::new(),
            pull_requests: BTreeMap::new(),
        }
    }
}

/// Copies share the one writer lock.
#[derive(Clone)]
pub(super) struct Store {
    directory: PathBuf,
    lock: Arc<File>,
    vault: SharedVaultCipher,
}

impl Store {
    #[cfg(test)]
    pub(super) fn open(directory: PathBuf) -> Result<(Self, Book), String> {
        Self::open_with_vault(directory, SharedVaultCipher::plaintext())
    }

    pub(super) fn open_with_vault(
        directory: PathBuf,
        vault: SharedVaultCipher,
    ) -> Result<(Self, Book), String> {
        private_directory(&directory)?;
        let path = directory.join("sessions.lock");
        match std::fs::symlink_metadata(&path) {
            Ok(_) => private_file(&path)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "Could not inspect the Code session lock: {}.",
                    error.kind()
                ));
            }
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let lock = options
            .open(&path)
            .map_err(|_| "Could not open the Code session lock.")?;
        private_file(&path)?;
        lock.try_lock().map_err(|_| {
            "Another Sovra has your coding work open, maybe with its window closed. Open \
                 Sovra to see it, or run `sovra --stop-agents` in a terminal to stop it, then \
                 try again."
        })?;
        let store = Self {
            directory,
            lock: Arc::new(lock),
            vault,
        };
        let book = store.read()?;
        Ok((store, book))
    }

    fn read(&self) -> Result<Book, String> {
        let path = self.directory.join("sessions.json");
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Book::default());
            }
            Err(error) => {
                return Err(format!(
                    "Could not read saved Code sessions: {}.",
                    error.kind()
                ));
            }
            Ok(_) => private_file(&path)?,
        }
        let bytes = read_private_vault_now(
            &self.directory,
            "sessions.json",
            DOMAIN_CODE,
            &self.vault,
            MAX_BOOK_BYTES,
        )
        .map_err(|error| {
            if error.contains("exceeds its limit") {
                "Saved Code sessions exceed the storage limit. The file has been preserved.".into()
            } else {
                error
            }
        })?;
        let book: Book = serde_json::from_slice(&bytes).map_err(
            |_| "Saved Code sessions could not be decoded. The file has been preserved.",
        )?;
        book.validate()?;
        Ok(book)
    }

    pub(super) async fn save(&self, book: &Book) -> Result<(), String> {
        book.validate()?;
        let bytes = serde_json::to_vec(book).map_err(|_| "Could not encode Code sessions.")?;
        if bytes.len() as u64 > MAX_BOOK_BYTES {
            return Err(
                "Code sessions exceed the storage limit. The previous save is unchanged.".into(),
            );
        }
        write_private_vault_owned(
            &self.directory,
            "sessions.json",
            DOMAIN_CODE,
            &self.vault,
            bytes,
            self.lock.clone(),
        )
        .await
        .map_err(|message| format!("Could not save Code sessions. {message}"))
    }
}

impl Book {
    fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err("These Code sessions use an unsupported format. Update Sovra; the file has been preserved.".into());
        }
        let mut ids = BTreeSet::new();
        if self.sessions.len() > MAX_SESSIONS
            || self.sessions.iter().any(|s| {
                s.id.len() != 64
                    || !s.id.bytes().all(|byte| byte.is_ascii_hexdigit())
                    || !ids.insert(&s.id)
                    || sovra_core::code::normalize_session_title(&s.title).is_none()
                    || s.folder.len() > 16_384
                    || !std::path::Path::new(&s.folder).is_absolute()
                    || s.folder.contains('\0')
                    || s.draft.len() > sovra_core::code::MAX_DRAFT_BYTES
                    || s.model
                        .as_ref()
                        .is_some_and(|key| !sovra_core::code::valid_model_key(key))
                    || s.worktree_root
                        .as_ref()
                        .is_some_and(|root| !sovra_core::code::valid_worktree_root(&s.folder, root))
            })
        {
            return Err(
                "Saved Code session metadata is invalid. The file has been preserved.".into(),
            );
        }
        let mut goal_ids = BTreeSet::new();
        if self.goals.iter().any(|(session, goal)| {
            !ids.contains(session)
                || goal.id > self.goal_serial
                || !goal_ids.insert(goal.id)
                || goal.validate().is_err()
        }) {
            return Err("Saved coding goals are invalid. The file has been preserved.".into());
        }
        Ok(())
    }
}
