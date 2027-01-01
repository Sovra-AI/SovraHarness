//! Encrypted-at-rest snapshot persistence and plaintext/encrypted migration for
//! [`crate::SurrealStore`].
//!
//! When [`crate::StoreLocation::EncryptedOnDisk`] is active, `SurrealDB` runs in
//! memory (`mem://`) so every index (BM25 full-text, HNSW vector search, graph
//! relations and transactions) works identically while zero plaintext database
//! bytes ever touch disk. `<dir>/memory.sve1` is an atomic `SVE1`-encrypted
//! `SurrealQL` snapshot of all of it, and exported plaintext bytes are zeroized in
//! memory. What changed after it is added, encrypted, to a second file beside it
//! ([`crate::changes`]).
//!
//! **A change that returned is on the disk.** Changes that arrive while others are
//! being written share the next writing.
//!
//! **What is in memory only is never taken for saved.** A workflow run reads its
//! journal back to know what it has done. When writing failed, the entry it was
//! for is still in the database in memory, and a crash would lose it. So those
//! reads write it down first, or fail ([`SurrealStore::nothing_unkept`]).
//!
//! **Everything is written whole again** when the changes have grown as large as
//! the snapshot, when a definition changed, when adding to them failed, and when
//! Sovra locks or closes. So what somebody deleted or edited is in no file after
//! that.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use futures::StreamExt as _;
use sovra_core::{MemoryError, MemoryStore as _, SharedVaultCipher, VaultError};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use zeroize::{Zeroize as _, Zeroizing};

use crate::changes::{self, BaseId, ChangesFile, Recorded};
use crate::{EmbeddingIndexRow, StoreConfig, SurrealStore, backend, loading, unavailable};

pub(crate) const ENCRYPTED_SNAPSHOT_NAME: &str = "memory.sve1";
const TEMP_SNAPSHOT_NAME: &str = ".memory.sve1.tmp";
/// `SurrealKV` makes it in every database folder.
const PLAIN_DATABASE_FOLDER: &str = "manifest";
const VAULT_DOMAIN: &str = "memory/snapshot";
/// A snapshot that a changes file belongs to. A Sovra from before those files
/// cannot open it, and so never shows an older state as the newest or saves over
/// it.
const VAULT_AAD: &[u8] = b"memory.sve1+changes";
/// A snapshot from before there were changes files. It holds everything.
const VAULT_AAD_ALONE: &[u8] = b"memory.sve1";

pub(crate) struct EncryptedPersistence {
    pub(crate) dir: PathBuf,
    pub(crate) vault: SharedVaultCipher,
    /// The changes file that is added to. `None` until everything has been written
    /// whole, which the next change does then. Whoever holds this is the only one
    /// who writes.
    pub(crate) file: futures::lock::Mutex<Option<ChangesFile>>,
    /// Set once, by whoever holds `file`: another store may have the files now.
    closed: AtomicBool,
    /// Goes up with every change in the database in memory, once the change is
    /// there.
    changes: AtomicU64,
    /// How far up what is on the disk is known to reach.
    kept: AtomicU64,
}

/// Counts a change of a workflow run when it goes away: also when the change
/// failed, or when whoever asked for it went away in the middle of it. It may
/// be in the database in memory all the same, and nobody may take it for kept.
struct CountsAsChange<'a>(Option<&'a AtomicU64>);

impl Drop for CountsAsChange<'_> {
    fn drop(&mut self) {
        if let Some(changes) = self.0 {
            changes.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl std::fmt::Debug for EncryptedPersistence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedPersistence")
            .field("dir", &self.dir)
            .field("vault", &self.vault)
            .finish_non_exhaustive()
    }
}

impl EncryptedPersistence {
    pub(crate) fn new(dir: PathBuf, vault: SharedVaultCipher) -> Self {
        Self {
            dir,
            vault,
            file: futures::lock::Mutex::new(None),
            closed: AtomicBool::new(false),
            changes: AtomicU64::new(0),
            kept: AtomicU64::new(0),
        }
    }

    pub(crate) fn ensure_unlocked(&self) -> Result<(), MemoryError> {
        if self.vault.is_unlocked() {
            Ok(())
        } else {
            Err(MemoryError::Unavailable("Sovra is locked".into()))
        }
    }
}

pub(crate) fn vault_error(error: VaultError) -> MemoryError {
    match error {
        VaultError::Locked => MemoryError::Unavailable("Sovra is locked".into()),
        VaultError::Unavailable(message) => MemoryError::Unavailable(message),
        other => MemoryError::Backend(other.to_string()),
    }
}

pub(crate) async fn export_surrealql(db: &Surreal<Any>) -> Result<Zeroizing<Vec<u8>>, MemoryError> {
    let mut stream = db.export(()).await.map_err(|e| backend(&e))?;
    let mut exported = Zeroizing::new(Vec::new());
    while let Some(chunk) = stream.next().await {
        let chunk = Zeroizing::new(chunk.map_err(|e| backend(&e))?);
        exported.extend_from_slice(&chunk);
    }
    Ok(exported)
}

pub(crate) async fn import_surrealql(
    db: &Surreal<Any>,
    mut plaintext: Zeroizing<Vec<u8>>,
) -> Result<(), MemoryError> {
    let sql = Zeroizing::new(String::from_utf8(std::mem::take(&mut *plaintext)).map_err(
        |err| {
            let mut bad = err.into_bytes();
            bad.zeroize();
            MemoryError::Backend("Encrypted memory snapshot is not valid UTF-8.".into())
        },
    )?);
    loading::load(db, &sql).await
}

fn read_encrypted_snapshot(dir: &Path) -> Result<Option<Vec<u8>>, MemoryError> {
    let path = dir.join(ENCRYPTED_SNAPSHOT_NAME);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(MemoryError::Backend(format!(
            "stat encrypted memory snapshot: {error}"
        ))),
        Ok(metadata) if !metadata.file_type().is_file() => Err(MemoryError::Backend(
            "Encrypted memory snapshot must be a regular file.".into(),
        )),
        Ok(_) => fs::read(&path).map(Some).map_err(|error| {
            MemoryError::Backend(format!("read encrypted memory snapshot: {error}"))
        }),
    }
}

/// Everything that is saved, as it was read from the disk.
pub(crate) struct Saved {
    snapshot: Zeroizing<Vec<u8>>,
    /// The snapshot's name and size, and what changed after it. `None` for a
    /// snapshot from before there were changes files.
    changes: Option<(BaseId, u64, Recorded)>,
}

impl Saved {
    /// `None` when nothing has been saved encrypted yet.
    pub(crate) fn read(dir: &Path, vault: &SharedVaultCipher) -> Result<Option<Self>, MemoryError> {
        let Some(ciphertext) = read_encrypted_snapshot(dir)? else {
            changes::refuse_what_lost_its_file(dir)?;
            return Ok(None);
        };
        let opened = |aad| {
            vault
                .decrypt_strict(VAULT_DOMAIN, aad, &ciphertext)
                .map(Zeroizing::new)
        };
        let snapshot = match opened(VAULT_AAD) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return opened(VAULT_AAD_ALONE)
                    .map(|snapshot| {
                        Some(Self {
                            snapshot,
                            changes: None,
                        })
                    })
                    .map_err(|_| vault_error(error));
            }
        };
        let base = BaseId::of(&ciphertext);
        let size = ciphertext.len() as u64;
        drop(ciphertext);
        let recorded = Recorded::read(dir, vault, &base)?;
        Ok(Some(Self {
            snapshot,
            changes: Some((base, size, recorded)),
        }))
    }

    /// Fills the empty `db` with it.
    pub(crate) async fn load(self, db: &Surreal<Any>) -> Result<Loaded, MemoryError> {
        import_surrealql(db, self.snapshot).await?;
        let Some((base, size, recorded)) = self.changes else {
            return Ok(Loaded(None));
        };
        recorded.apply(db).await?;
        Ok(Loaded(Some((base, size, recorded))))
    }
}

/// Which files the database in memory came from.
#[derive(Default)]
pub(crate) struct Loaded(Option<(BaseId, u64, Recorded)>);

fn write_encrypted_snapshot(
    dir: &Path,
    vault: &SharedVaultCipher,
    exported: &[u8],
) -> Result<(BaseId, u64), MemoryError> {
    let ciphertext = vault
        .encrypt_for(VAULT_DOMAIN, VAULT_AAD, exported)
        .map_err(vault_error)?;
    changes::only_encrypted(&ciphertext)?;
    create_private_dir(dir)?;
    let temp = dir.join(TEMP_SNAPSHOT_NAME);
    let target = dir.join(ENCRYPTED_SNAPSHOT_NAME);
    let base = BaseId::of(&ciphertext);
    // The changes file goes first. Until the snapshot is renamed, the one that is
    // there and its own changes file are what counts.
    let written = changes::create(dir, &base)
        .and_then(|()| {
            private_file(OpenOptions::new().write(true).create(true).truncate(true)).open(&temp)
        })
        .and_then(|mut file| {
            file.write_all(&ciphertext)?;
            file.sync_all()
        })
        // Also the changes file's name is on the disk before the snapshot counts.
        .and_then(|()| sync_folder(dir))
        .and_then(|()| fs::rename(&temp, &target));
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        let _ = fs::remove_file(base.changes_file(dir));
        return Err(MemoryError::Backend(format!(
            "write encrypted memory snapshot: {error}"
        )));
    }
    let _ = sync_folder(dir);
    Ok((base, ciphertext.len() as u64))
}

/// Returns once the names in `dir` are on the disk. Windows keeps them in its own
/// journal and opens no folder as a file. Some network folders cannot do it, which
/// is no reason to save nothing there.
fn sync_folder(dir: &Path) -> std::io::Result<()> {
    if !cfg!(unix) {
        return Ok(());
    }
    match fs::File::open(dir)?.sync_all() {
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::InvalidInput | ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        synced => synced,
    }
}

/// Nobody but the person whose computer this is may read a file made with it.
pub(crate) fn private_file(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
}

fn create_private_dir(dir: &Path) -> Result<(), MemoryError> {
    fs::create_dir_all(dir)
        .map_err(|error| MemoryError::Backend(format!("create memory directory: {error}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|error| MemoryError::Backend(format!("set memory directory mode: {error}")))?;
    }
    Ok(())
}

fn has_plaintext_entries(dir: &Path) -> Result<bool, MemoryError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(MemoryError::Backend(format!(
                "read memory directory: {error}"
            )));
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| {
            MemoryError::Backend(format!("read memory directory entry: {error}"))
        })?;
        let name = entry.file_name();
        if name != ENCRYPTED_SNAPSHOT_NAME
            && name != TEMP_SNAPSHOT_NAME
            && !changes::is_changes_file(&name)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn remove_non_snapshot_entries(dir: &Path) -> Result<(), MemoryError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(MemoryError::Backend(format!(
                "read memory directory for cleanup: {error}"
            )));
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| {
            MemoryError::Backend(format!("read memory directory entry for cleanup: {error}"))
        })?;
        let name = entry.file_name();
        if name == ENCRYPTED_SNAPSHOT_NAME || changes::is_changes_file(&name) {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            MemoryError::Backend(format!("inspect memory entry for cleanup: {error}"))
        })?;
        if file_type.is_dir() {
            fs::remove_dir_all(&path).map_err(|error| {
                MemoryError::Backend(format!("remove plaintext memory directory: {error}"))
            })?;
        } else {
            fs::remove_file(&path).map_err(|error| {
                MemoryError::Backend(format!("remove plaintext memory file: {error}"))
            })?;
        }
    }
    Ok(())
}

async fn read_embedding_config(db: &Surreal<Any>) -> Result<(Option<String>, usize), MemoryError> {
    let tables: Option<surrealdb::types::Object> = db
        .query("INFO FOR DB;")
        .await
        .map_err(|e| backend(&e))?
        .check()
        .map_err(|e| backend(&e))?
        .take("tables")
        .map_err(|e| backend(&e))?;
    let has_meta = tables
        .as_ref()
        .is_some_and(|tables| tables.contains_key("meta"));
    if !has_meta {
        return Ok((None, StoreConfig::DEFAULT_EMBEDDING_DIMENSION));
    }
    let row: Option<EmbeddingIndexRow> = db
        .query("SELECT model, dimension FROM ONLY meta:embedding;")
        .await
        .map_err(|e| backend(&e))?
        .check()
        .map_err(|e| backend(&e))?
        .take(0)
        .map_err(|e| backend(&e))?;
    Ok(match row {
        Some(index) => (index.model, index.dimension),
        None => (None, StoreConfig::DEFAULT_EMBEDDING_DIMENSION),
    })
}

impl SurrealStore {
    /// Puts everything on the disk and writes `<dir>/memory.sve1` whole again when
    /// it is not. No-op for non-encrypted stores.
    pub async fn flush_encrypted(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        let mut file = enc.file.lock().await;
        self.write_all_whole(enc, &mut file).await
    }

    /// [`Self::flush_encrypted`], and nothing after it. A call that is still going on
    /// when Sovra locks may end after somebody unlocked it again. By then another
    /// store has the files, and this one knows nothing of what that one saved.
    pub async fn close_encrypted(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        let mut file = enc.file.lock().await;
        let written = self.write_all_whole(enc, &mut file).await;
        enc.closed.store(true, Ordering::SeqCst);
        written
    }

    /// The caller holds `enc.file`.
    async fn write_all_whole(
        &self,
        enc: &EncryptedPersistence,
        file: &mut Option<ChangesFile>,
    ) -> Result<(), MemoryError> {
        self.write_down(enc, file).await?;
        if file.as_ref().is_some_and(ChangesFile::is_empty) {
            return Ok(());
        }
        self.write_snapshot(enc, file).await
    }

    /// Gets this store ready to add changes to what `loaded` came from, with every
    /// definition in place. `before` are the definitions as they were in there. The
    /// changes that opening itself made are noted by now, and stay noted.
    pub(crate) async fn keep_changes(
        &self,
        enc: &EncryptedPersistence,
        loaded: Loaded,
        before: &changes::Definitions,
    ) -> Result<(), MemoryError> {
        changes::remove_others(&enc.dir, loaded.0.as_ref().map(|(base, _, _)| base));
        let mut now = changes::definitions(&self.db).await?;
        if now.mark(&self.db).await? {
            now = changes::definitions(&self.db).await?;
        }
        if let Some((base, size, recorded)) = loaded.0
            && now == *before
        {
            *enc.file.lock().await = ChangesFile::new(&enc.dir, base, size, now).after(&recorded);
        }
        Ok(())
    }

    /// Puts everything that changed on the disk. The caller holds `enc.file`.
    async fn write_down(
        &self,
        enc: &EncryptedPersistence,
        file: &mut Option<ChangesFile>,
    ) -> Result<(), MemoryError> {
        enc.ensure_unlocked()?;
        if enc.closed.load(Ordering::SeqCst) {
            return Err(MemoryError::Unavailable("Sovra is locked".into()));
        }
        // Read before the rows are: what is counted by now is in them.
        let changes = enc.changes.load(Ordering::SeqCst);
        if let Some(open) = file {
            match self.add_changes(&enc.vault, open).await {
                Ok(Some(marks)) => {
                    enc.kept.store(changes, Ordering::SeqCst);
                    if open.is_full() {
                        let bytes = open.full_at;
                        if let Err(error) = self.write_snapshot(enc, file).await {
                            // Everything is on the disk. Trying again with the next
                            // change would only make that one slow too.
                            tracing::warn!(%error, "memory could not be written whole again");
                            if let Some(open) = file {
                                open.full_at = bytes.saturating_mul(2);
                            }
                        }
                    } else {
                        self.forget_marks(marks).await;
                    }
                    return Ok(());
                }
                Ok(None) => {}
                Err(error) => {
                    enc.ensure_unlocked()?;
                    tracing::warn!(%error, "memory changes could not be added; writing all of it");
                    *file = None;
                }
            }
        }
        self.write_snapshot(enc, file).await
    }

    /// Writes the whole database down. The caller holds `enc.file`. When it fails,
    /// the files that are there still count, and `file` is as it was.
    async fn write_snapshot(
        &self,
        enc: &EncryptedPersistence,
        file: &mut Option<ChangesFile>,
    ) -> Result<(), MemoryError> {
        enc.ensure_unlocked()?;
        // All read before the export: what is counted or noted by now is in it.
        let changes = enc.changes.load(Ordering::SeqCst);
        let definitions = changes::definitions(&self.db).await?;
        // A row of such a table may have changed unnoted a moment ago. It is in
        // this snapshot or in the next one, which the next change writes.
        let unnoted = definitions.mark(&self.db).await?;
        let marks = self.marks().await?;
        let exported = export_surrealql(&self.db).await?;
        enc.ensure_unlocked()?;
        let (base, size) = write_encrypted_snapshot(&enc.dir, &enc.vault, &exported)?;
        drop(exported);
        changes::remove_others(&enc.dir, Some(&base));
        *file = (!unnoted).then(|| ChangesFile::new(&enc.dir, base, size, definitions));
        enc.kept.store(changes, Ordering::SeqCst);
        self.forget_marks(marks).await;
        Ok(())
    }

    /// Returns once the change its caller just made is on the disk. Changes that
    /// arrive while others are being written wait for that to end, and the next
    /// writing has them all.
    pub(crate) async fn maybe_flush_encrypted(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        let mine = enc.changes.fetch_add(1, Ordering::SeqCst) + 1;
        self.keep_up_to(enc, mine).await
    }

    async fn keep_up_to(&self, enc: &EncryptedPersistence, change: u64) -> Result<(), MemoryError> {
        let mut file = enc.file.lock().await;
        if enc.kept.load(Ordering::SeqCst) >= change {
            return Ok(());
        }
        self.write_down(enc, &mut file).await
    }

    /// Carries out a change of a workflow run, and returns once it is on the
    /// disk. `change` gives an inner error when it was refused and changed
    /// nothing.
    ///
    /// An outer error says that the change is not known to be kept, whichever
    /// half failed.
    pub(crate) async fn change_and_keep<T, R, E>(
        &self,
        change: impl Future<Output = Result<Result<T, R>, E>>,
        failed: impl Fn(&MemoryError) -> E,
    ) -> Result<Result<T, R>, E> {
        let Some(enc) = &self.encrypted else {
            return change.await;
        };
        enc.ensure_unlocked().map_err(|error| failed(&error))?;
        let mut counts = CountsAsChange(Some(&enc.changes));
        let done = change.await?;
        if done.is_err() {
            counts.0 = None;
            return Ok(done);
        }
        drop(counts);
        let changes = enc.changes.load(Ordering::SeqCst);
        self.keep_up_to(enc, changes)
            .await
            .map_err(|error| failed(&error))?;
        Ok(done)
    }

    /// Returns once nothing a caller just read about a workflow run is in memory
    /// alone. Called after the read: what it saw was counted before that.
    pub(crate) async fn nothing_unkept(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        let changes = enc.changes.load(Ordering::SeqCst);
        if enc.kept.load(Ordering::SeqCst) >= changes {
            return Ok(());
        }
        self.keep_up_to(enc, changes).await
    }

    pub(crate) fn ensure_unlocked(&self) -> Result<(), MemoryError> {
        if let Some(enc) = &self.encrypted {
            enc.ensure_unlocked()?;
        }
        Ok(())
    }

    /// Opens the encrypted store in `dir`, and first finishes what a Sovra that
    /// stopped while it was turning encryption on or off left there.
    ///
    /// The snapshot is written whole or not at all, and the plain files are
    /// removed only after it. So where there is a snapshot, it and its changes file
    /// have everything, and plain files beside them are only a readable copy: they
    /// are removed. Where there is none, the plain files are still all there is,
    /// and are encrypted now. Without this, what they hold would be taken for
    /// nothing.
    pub async fn open_encrypted(
        dir: &Path,
        vault: &SharedVaultCipher,
    ) -> Result<Self, MemoryError> {
        let config = StoreConfig::encrypted_on_disk(dir, vault.clone());
        if !vault.is_unlocked() || !has_plaintext_entries(dir)? {
            return Self::open(config).await;
        }
        if read_encrypted_snapshot(dir)?.is_none() {
            if !dir.join(PLAIN_DATABASE_FOLDER).is_dir() {
                // Only a file that some program leaves in every folder.
                changes::refuse_what_lost_its_file(dir)?;
            }
            tracing::warn!("encrypting saved memory that an earlier start left unencrypted");
            return Self::migrate_plaintext_to_encrypted(dir, vault).await;
        }
        let store = Self::open(config).await?;
        store.health().await?;
        tracing::warn!("removing an unencrypted copy of memory that an earlier start left");
        remove_non_snapshot_entries(dir)?;
        Ok(store)
    }

    /// Migrates an existing plaintext `SurrealKV` store in `dir` to an encrypted
    /// `SVE1` snapshot (`<dir>/memory.sve1`), verifies the encrypted store opens
    /// cleanly, and deletes the old plaintext `SurrealKV` files.
    pub async fn migrate_plaintext_to_encrypted(
        dir: &Path,
        vault: &SharedVaultCipher,
    ) -> Result<Self, MemoryError> {
        if !vault.is_unlocked() {
            return Err(MemoryError::Unavailable("Sovra is locked".into()));
        }
        let defaults = StoreConfig::encrypted_on_disk(dir, vault.clone());
        let has_plaintext = has_plaintext_entries(dir)?;
        let (embedding_model, embedding_dimension) = if has_plaintext {
            let plain_db = surrealdb::engine::any::connect(StoreConfig::on_disk(dir).address())
                .await
                .map_err(|e| unavailable(&e))?;
            plain_db
                .use_ns(&defaults.namespace)
                .use_db(&defaults.database)
                .await
                .map_err(|e| unavailable(&e))?;
            let embedding_cfg = read_embedding_config(&plain_db).await?;
            let exported = export_surrealql(&plain_db).await?;
            drop(plain_db);
            write_encrypted_snapshot(dir, vault, &exported)?;
            embedding_cfg
        } else if let Some(saved) = Saved::read(dir, vault)? {
            // Already encrypted: inspect its embedding config so reopen matches.
            let probe = surrealdb::engine::any::connect("mem://")
                .await
                .map_err(|e| unavailable(&e))?;
            probe
                .use_ns(&defaults.namespace)
                .use_db(&defaults.database)
                .await
                .map_err(|e| unavailable(&e))?;
            saved.load(&probe).await?;
            read_embedding_config(&probe).await?
        } else {
            let store = Self::open(defaults).await?;
            store.flush_encrypted().await?;
            return Ok(store);
        };

        let mut config = StoreConfig::encrypted_on_disk(dir, vault.clone());
        config.embedding_model = embedding_model;
        config.embedding_dimension = embedding_dimension;
        let store = Self::open(config).await?;
        store.health().await?;
        if has_plaintext {
            remove_non_snapshot_entries(dir)?;
        }
        Ok(store)
    }

    /// Opens the store in `dir` unencrypted again, after encrypting it failed
    /// somewhere on the way. The key it was being encrypted with is still in
    /// `vault`.
    ///
    /// A snapshot that key opens was written whole, and the plain files are
    /// removed only after it, so some of them may be gone: it is what counts
    /// then. Without one nothing has been removed yet.
    pub async fn reopen_plaintext(
        dir: &Path,
        vault: &SharedVaultCipher,
    ) -> Result<Self, MemoryError> {
        let encrypted_by_it = read_encrypted_snapshot(dir)?.is_some_and(|ciphertext| {
            [VAULT_AAD, VAULT_AAD_ALONE].iter().any(|aad| {
                vault
                    .decrypt_strict(VAULT_DOMAIN, aad, &ciphertext)
                    .map(Zeroizing::new)
                    .is_ok()
            })
        });
        if encrypted_by_it {
            Self::migrate_encrypted_to_plaintext(dir, vault).await
        } else {
            Self::open(StoreConfig::on_disk(dir)).await
        }
    }

    /// Migrates an encrypted `<dir>/memory.sve1` and its changes back to a plaintext
    /// `SurrealKV` store in `dir`, verifies it opens cleanly, and removes
    /// `<dir>/memory.sve1`.
    pub async fn migrate_encrypted_to_plaintext(
        dir: &Path,
        vault: &SharedVaultCipher,
    ) -> Result<Self, MemoryError> {
        if !vault.is_unlocked() {
            return Err(MemoryError::Unavailable("Sovra is locked".into()));
        }
        let saved = Saved::read(dir, vault)?
            .ok_or_else(|| MemoryError::NotFound(ENCRYPTED_SNAPSHOT_NAME.into()))?;
        // Remove any stale non-snapshot files so SurrealKV opens a clean store.
        remove_non_snapshot_entries(dir)?;

        let defaults = StoreConfig::on_disk(dir);
        let result: Result<Self, MemoryError> = async {
            // Opened as any later start opens it: what is written waits for the
            // disk, and a workflow's journal goes on in this very database.
            let settings =
                surrealdb::opt::Config::new().node_membership_refresh_interval(crate::HEARTBEAT);
            let db = surrealdb::engine::any::connect((defaults.address(), settings))
                .await
                .map_err(|e| unavailable(&e))?;
            db.use_ns(&defaults.namespace)
                .use_db(&defaults.database)
                .await
                .map_err(|e| unavailable(&e))?;
            saved.load(&db).await?;
            changes::stop_marking(&db).await?;
            let (embedding_model, embedding_dimension) = read_embedding_config(&db).await?;
            let mut config = StoreConfig::on_disk(dir);
            config.embedding_model = embedding_model;
            config.embedding_dimension = embedding_dimension;
            let store = Self {
                db,
                config,
                last_fact_ms: Arc::new(AtomicI64::new(0)),
                shown: crate::shown_chats::ShownChats::default(),
                encrypted: None,
            };
            store.apply_schema_with_retries().await?;
            store.health().await?;
            Ok(store)
        }
        .await;

        match result {
            Ok(store) => {
                let snapshot = dir.join(ENCRYPTED_SNAPSHOT_NAME);
                match fs::remove_file(&snapshot) {
                    Err(error) if error.kind() != ErrorKind::NotFound => Err(MemoryError::Backend(
                        format!("remove encrypted memory snapshot: {error}"),
                    )),
                    Ok(()) | Err(_) => {
                        changes::remove_others(dir, None);
                        Ok(store)
                    }
                }
            }
            Err(error) => {
                // Keep memory.sve1 intact and clean up any partial SurrealKV files.
                let _ = remove_non_snapshot_entries(dir);
                Err(error)
            }
        }
    }
}
