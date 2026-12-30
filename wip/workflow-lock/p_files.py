import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
R='crates/sovra-files/src/workflow_files/record.rs'
sub(R,[
('''//! - done: the call finished, and this is what it gave back.
''','''//! - done: the call finished, and this is what it gave back.
//!
//! With local encryption on, a record is kept encrypted as the rest of
//! Sovra's data is: it holds what a step gave back, such as the name of a
//! person's file.
'''),
('''use sovra_core::workflows::{RepeatKey, Value};
''','''use sovra_core::vault::is_encrypted_blob;
use sovra_core::workflows::{RepeatKey, Value};
use sovra_core::{SharedVaultCipher, VaultError};
'''),
('''const MAX_RECORD_BYTES: u64 = 64 * 1024;
''','''const MAX_RECORD_BYTES: u64 = 64 * 1024;
/// More than encrypting a record of that size adds to it.
const MAX_ENVELOPE_BYTES: u64 = 4 * 1024;
/// What an encrypted record is bound to, with the name of its file.
const VAULT_DOMAIN: &str = "workflow-records";
'''),
('''pub(super) struct Records {
    folder: PathBuf,
}

impl Records {
    pub(super) const fn new(folder: PathBuf) -> Self {
        Self { folder }
    }
''','''pub(super) struct Records {
    folder: PathBuf,
    vault: SharedVaultCipher,
}

/// What the cipher said, as the error of a file: a record that is locked or
/// damaged is one that cannot be read, never one that is not there.
fn sealed(error: &VaultError) -> io::Error {
    let kind = match error {
        VaultError::Locked => io::ErrorKind::PermissionDenied,
        VaultError::WrongPassphrase
        | VaultError::WrongRecoveryKey
        | VaultError::InvalidCiphertext
        | VaultError::Crypto(_)
        | VaultError::Storage(_)
        | VaultError::Unavailable(_) => io::ErrorKind::InvalidData,
    };
    io::Error::new(kind, error.to_string())
}

/// The name of a record's file, which an encrypted record is bound to: one
/// that was put in another's place is not read.
fn named(path: &Path) -> &[u8] {
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default()
        .as_bytes()
}

impl Records {
    pub(super) fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            vault: SharedVaultCipher::plaintext(),
        }
    }

    pub(super) fn set_vault(&mut self, vault: SharedVaultCipher) {
        self.vault = vault;
    }

    pub(super) fn are_locked(&self) -> bool {
        self.vault.is_locked()
    }
'''),
('''        Self::read_at(&self.file(key, "json"))
    }

    fn read_at(path: &Path) -> io::Result<Option<Record>> {''','''        self.read_at(&self.file(key, "json"))
    }

    fn read_at(&self, path: &Path) -> io::Result<Option<Record>> {'''),
('''        let mut text = String::new();
        file.take(MAX_RECORD_BYTES + 1).read_to_string(&mut text)?;
        let record: Record = serde_json::from_str(&text)
''','''        let mut kept = Vec::new();
        file.take(MAX_RECORD_BYTES + MAX_ENVELOPE_BYTES)
            .read_to_end(&mut kept)?;
        let text = self
            .vault
            .decrypt_for(VAULT_DOMAIN, named(path), &kept)
            .map_err(|error| sealed(&error))?;
        let record: Record = serde_json::from_slice(&text)
'''),
('''        let text = serde_json::to_vec(record)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let working = self.file(key, "tmp");
''','''        let text = serde_json::to_vec(record)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let kept = self.file(key, "json");
        let text = self
            .vault
            .encrypt_for(VAULT_DOMAIN, named(&kept), &text)
            .map_err(|error| sealed(&error))?;
        self.put(&kept, &self.file(key, "tmp"), &text, None)
    }

    /// Puts `text` in the place of the file `kept` in one step, by way of
    /// `working`, and waits until it is on the disk. `written` is when the
    /// file is to say that it was last written, when that is not now.
    fn put(
        &self,
        kept: &Path,
        working: &Path,
        text: &[u8],
        written: Option<SystemTime>,
    ) -> io::Result<()> {
'''),
('''        let written = options.open(&working).and_then(|mut file| {
            file.write_all(&text)?;
            file.sync_all()
        });
        if let Err(error) = written.and_then(|()| fs::rename(&working, self.file(key, "json"))) {
            let _ = fs::remove_file(&working);
            return Err(error);
        }
''','''        let done = options.open(working).and_then(|mut file| {
            file.write_all(text)?;
            if let Some(written) = written {
                file.set_modified(written)?;
            }
            file.sync_all()
        });
        if let Err(error) = done.and_then(|()| fs::rename(working, kept)) {
            let _ = fs::remove_file(working);
            return Err(error);
        }
'''),
('''    /// Clears away the records of calls that finished long ago, and says how
''','''    /// Encrypts every record that is there, or brings each back to plain text,
    /// as local encryption is turned on or off. A record that is in the wanted
    /// form already is left alone, so one that was cut short is done again
    /// from the start. What a record says, and how old it is, stay the same.
    ///
    /// A half-written file that an earlier Sovra left behind is no record. It
    /// is removed, so that nothing readable stays beside the encrypted ones.
    pub(super) fn migrate(&self, encrypt: bool) -> io::Result<()> {
        let entries = match fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            // Never through a link, and nothing that is not Sovra's own.
            if !entry.file_type()?.is_file() {
                continue;
            }
            match path.extension().and_then(std::ffi::OsStr::to_str) {
                Some("tmp") => fs::remove_file(&path)?,
                Some("json") => {
                    let kept = fs::read(&path)?;
                    if is_encrypted_blob(&kept) == encrypt {
                        continue;
                    }
                    let written = entry.metadata()?.modified().ok();
                    let other = if encrypt {
                        self.vault.encrypt_for(VAULT_DOMAIN, named(&path), &kept)
                    } else {
                        self.vault.decrypt_for(VAULT_DOMAIN, named(&path), &kept)
                    }
                    .map_err(|error| sealed(&error))?;
                    self.put(&path, &path.with_extension("tmp"), &other, written)?;
                }
                Some(_) | None => {}
            }
        }
        Ok(())
    }

    /// Clears away the records of calls that finished long ago, and says how
'''),
('''            let Ok(Some(record)) = Self::read_at(&path) else {''','''            let Ok(Some(record)) = self.read_at(&path) else {'''),
('''use std::time::UNIX_EPOCH;
''','''use std::time::{SystemTime, UNIX_EPOCH};
'''),
])
M='crates/sovra-files/src/workflow_files/mod.rs'
sub(M,[
('''struct Running<'a> {
    keys: &'a Mutex<BTreeSet<RepeatKey>>,
    key: RepeatKey,
}
''','''struct Running<'a> {
    keys: &'a Mutex<BTreeSet<RepeatKey>>,
    ended: &'a Condvar,
    key: RepeatKey,
}
'''),
('''            .remove(&self.key);
    }
}

/// The file actions''','''            .remove(&self.key);
        self.ended.notify_all();
    }
}

/// The file actions'''),
('''    running: Mutex<BTreeSet<RepeatKey>>,
    faults: Faults,
}

impl LocalWorkflowFiles {
''','''    running: Mutex<BTreeSet<RepeatKey>>,
    /// Rung each time one of them ends.
    ended: Condvar,
    /// When Sovra started: what the age of an old record is measured against.
    started: Timestamp,
    /// The old records are still to be cleared away. With local encryption
    /// that is not before they can be read.
    old_ones_wait: AtomicBool,
    faults: Faults,
}

impl LocalWorkflowFiles {
'''),
('''        let cleared = records.clear_old(now);
        if cleared > 0 {
            tracing::info!(cleared, "old workflow file records cleared away");
        }
        Self {
            records,
            closed: ClosedFolders::new(own, home),
            running: Mutex::new(BTreeSet::new()),
            faults: Faults::default(),
        }
    }
''','''        let files = Self {
            records,
            closed: ClosedFolders::new(own, home),
            running: Mutex::new(BTreeSet::new()),
            ended: Condvar::new(),
            started: now,
            old_ones_wait: AtomicBool::new(true),
            faults: Faults::default(),
        };
        files.clear_old_records();
        files
    }

    /// Keeps the records as the rest of Sovra's data is kept: encrypted while
    /// local encryption is on, and out of reach while Sovra is locked. A step
    /// whose record cannot be read or written changes nothing.
    ///
    /// Sovra may have started locked, so the encrypted records of long ago are
    /// cleared away when the first record after that is written.
    #[must_use]
    pub fn with_vault(mut self, vault: SharedVaultCipher) -> Self {
        self.records.set_vault(vault);
        self.old_ones_wait = AtomicBool::new(true);
        self
    }

    /// Encrypts the records that are there, or brings them back to plain text.
    /// A call that is still going has a moment to end first: what it writes
    /// down would otherwise stay in the form it was begun in. Blocking.
    pub fn migrate_vault(&self, encrypt: bool) -> std::io::Result<()> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let (running, _) = self
            .ended
            .wait_timeout_while(running, CALLS_END, |running| !running.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        if !running.is_empty() {
            return Err(std::io::Error::other(
                "A workflow is still working on a file. Try again when it is done.",
            ));
        }
        // No call begins before this is let go of.
        self.records.migrate(encrypt)
    }

    fn clear_old_records(&self) {
        if self.records.are_locked() || !self.old_ones_wait.swap(false, Ordering::Relaxed) {
            return;
        }
        let cleared = self.records.clear_old(self.started);
        if cleared > 0 {
            tracing::info!(cleared, "old workflow file records cleared away");
        }
    }
'''),
('''                keys: &self.running,
                key,
''','''                keys: &self.running,
                ended: &self.ended,
                key,
'''),
('''    fn note(&self, call: &ActionCall, record: &Record) -> Result<(), Halt> {
''','''    fn note(&self, call: &ActionCall, record: &Record) -> Result<(), Halt> {
        self.clear_old_records();
'''),
('''use std::sync::{Mutex, PoisonError};
''','''use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;
'''),
('''use sovra_core::Timestamp;
use sovra_core::workflow_files::''','''use sovra_core::workflow_files::'''),
('''use self::faults::Faults;
''','''use sovra_core::{SharedVaultCipher, Timestamp};

use self::faults::Faults;
'''),
('''/// A key that is being carried out right now.''','''/// How long turning local encryption on or off waits for the calls that are
/// going. No workflow begins another meanwhile.
const CALLS_END: Duration = Duration::from_secs(10);

/// A key that is being carried out right now.'''),
])
