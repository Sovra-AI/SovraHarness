//! Encrypted-at-rest snapshot persistence and plaintext/encrypted migration for
//! [`crate::SurrealStore`].
//!
//! When [`crate::StoreLocation::EncryptedOnDisk`] is active, `SurrealDB` runs in
//! memory (`mem://`) so every index (BM25 full-text, HNSW vector search, graph
//! relations and transactions) works identically while zero plaintext database
//! bytes ever touch disk. Mutations flush an atomic `SVE1`-encrypted `SurrealQL`
//! snapshot to `<dir>/memory.sve1` and zeroize exported plaintext bytes in memory.
//!
//! **A change that returned is on the disk.** Every snapshot holds the whole
//! database, so changes that arrive while one is being written share the next
//! one instead of each writing it again.
//!
//! **What is in memory only is never taken for saved.** A workflow run reads its
//! journal back to know what it has done. When a snapshot failed, the entry it
//! was for is still in the database in memory, and a crash would lose it. So
//! those reads write a snapshot first, or fail
//! ([`SurrealStore::nothing_unkept`]).

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use futures::StreamExt as _;
use sovra_core::{MemoryError, MemoryStore as _, SharedVaultCipher, VaultError};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use zeroize::{Zeroize as _, Zeroizing};

use crate::{EmbeddingIndexRow, StoreConfig, SurrealStore, backend, ensure_ok, unavailable};

pub(crate) const ENCRYPTED_SNAPSHOT_NAME: &str = "memory.sve1";
const TEMP_SNAPSHOT_NAME: &str = ".memory.sve1.tmp";
pub(crate) const VAULT_DOMAIN: &str = "memory/snapshot";
pub(crate) const VAULT_AAD: &[u8] = b"memory.sve1";

pub(crate) struct EncryptedPersistence {
    pub(crate) dir: PathBuf,
    pub(crate) vault: SharedVaultCipher,
    pub(crate) flush_lock: futures::lock::Mutex<()>,
    /// Goes up with every change in the database in memory, once the change is
    /// there.
    changes: AtomicU64,
    /// How far up the last snapshot that was written is known to reach.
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
            flush_lock: futures::lock::Mutex::new(()),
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
    if sql.trim().is_empty() {
        return Ok(());
    }
    let response = db.query(sql.as_str()).await.map_err(|e| backend(&e))?;
    ensure_ok(response)?;
    Ok(())
}

pub(crate) fn read_encrypted_snapshot(dir: &Path) -> Result<Option<Vec<u8>>, MemoryError> {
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

pub(crate) fn write_encrypted_snapshot(dir: &Path, ciphertext: &[u8]) -> Result<(), MemoryError> {
    create_private_dir(dir)?;
    let temp = dir.join(TEMP_SNAPSHOT_NAME);
    let target = dir.join(ENCRYPTED_SNAPSHOT_NAME);
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let written = options
        .open(&temp)
        .and_then(|mut file| {
            file.write_all(ciphertext)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, &target));
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(MemoryError::Backend(format!(
            "write encrypted memory snapshot: {error}"
        )));
    }
    #[cfg(unix)]
    if let Ok(folder) = fs::File::open(dir) {
        let _ = folder.sync_all();
    }
    Ok(())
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
        if name != ENCRYPTED_SNAPSHOT_NAME && name != TEMP_SNAPSHOT_NAME {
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
        if entry.file_name() == ENCRYPTED_SNAPSHOT_NAME {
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
    /// Exports the in-memory database as `SurrealQL`, encrypts it under the vault's
    /// DEK, and atomically replaces `<dir>/memory.sve1`. No-op for non-encrypted stores.
    pub async fn flush_encrypted(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        let _one_at_a_time = enc.flush_lock.lock().await;
        self.write_snapshot(enc).await
    }

    /// Writes the whole database down. The caller holds `flush_lock`.
    async fn write_snapshot(&self, enc: &EncryptedPersistence) -> Result<(), MemoryError> {
        enc.ensure_unlocked()?;
        // Read before the export: what is counted by now is in it.
        let changes = enc.changes.load(Ordering::SeqCst);
        let exported = export_surrealql(&self.db).await?;
        let ciphertext = enc
            .vault
            .encrypt_for(VAULT_DOMAIN, VAULT_AAD, &exported)
            .map_err(vault_error)?;
        drop(exported);
        write_encrypted_snapshot(&enc.dir, &ciphertext)?;
        enc.kept.store(changes, Ordering::SeqCst);
        Ok(())
    }

    /// Returns once the change its caller just made is on the disk. Changes that
    /// arrive while a snapshot is being written wait for it to end, and the
    /// next one has them all.
    pub(crate) async fn maybe_flush_encrypted(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        let mine = enc.changes.fetch_add(1, Ordering::SeqCst) + 1;
        self.keep_up_to(enc, mine).await
    }

    async fn keep_up_to(&self, enc: &EncryptedPersistence, change: u64) -> Result<(), MemoryError> {
        let _one_at_a_time = enc.flush_lock.lock().await;
        if enc.kept.load(Ordering::SeqCst) >= change {
            return Ok(());
        }
        self.write_snapshot(enc).await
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
    /// removed only after it. So where there is a snapshot it has everything, and
    /// plain files beside it are only a readable copy: they are removed. Where
    /// there is none, the plain files are still all there is, and are encrypted
    /// now. Without this, what they hold would be taken for nothing.
    pub async fn open_encrypted(
        dir: &Path,
        vault: &SharedVaultCipher,
    ) -> Result<Self, MemoryError> {
        let config = StoreConfig::encrypted_on_disk(dir, vault.clone());
        if !vault.is_unlocked() || !has_plaintext_entries(dir)? {
            return Self::open(config).await;
        }
        if read_encrypted_snapshot(dir)?.is_none() {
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
            let plain_db = surrealdb::engine::any::connect((
                StoreConfig::on_disk(dir).address(),
                crate::engine_settings(),
            ))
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
            let ciphertext = vault
                .encrypt_for(VAULT_DOMAIN, VAULT_AAD, &exported)
                .map_err(vault_error)?;
            drop(exported);
            write_encrypted_snapshot(dir, &ciphertext)?;
            embedding_cfg
        } else if let Some(ciphertext) = read_encrypted_snapshot(dir)? {
            // Already encrypted: inspect its embedding config so reopen matches.
            let plaintext = Zeroizing::new(
                vault
                    .decrypt_strict(VAULT_DOMAIN, VAULT_AAD, &ciphertext)
                    .map_err(vault_error)?,
            );
            let probe = surrealdb::engine::any::connect("mem://")
                .await
                .map_err(|e| unavailable(&e))?;
            probe
                .use_ns(&defaults.namespace)
                .use_db(&defaults.database)
                .await
                .map_err(|e| unavailable(&e))?;
            import_surrealql(&probe, plaintext).await?;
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
            vault
                .decrypt_strict(VAULT_DOMAIN, VAULT_AAD, &ciphertext)
                .map(Zeroizing::new)
                .is_ok()
        });
        if encrypted_by_it {
            Self::migrate_encrypted_to_plaintext(dir, vault).await
        } else {
            Self::open(StoreConfig::on_disk(dir)).await
        }
    }

    /// Migrates an encrypted `<dir>/memory.sve1` snapshot back to a plaintext
    /// `SurrealKV` store in `dir`, verifies it opens cleanly, and removes
    /// `<dir>/memory.sve1`.
    pub async fn migrate_encrypted_to_plaintext(
        dir: &Path,
        vault: &SharedVaultCipher,
    ) -> Result<Self, MemoryError> {
        if !vault.is_unlocked() {
            return Err(MemoryError::Unavailable("Sovra is locked".into()));
        }
        let ciphertext = read_encrypted_snapshot(dir)?
            .ok_or_else(|| MemoryError::NotFound(ENCRYPTED_SNAPSHOT_NAME.into()))?;
        let plaintext = Zeroizing::new(
            vault
                .decrypt_strict(VAULT_DOMAIN, VAULT_AAD, &ciphertext)
                .map_err(vault_error)?,
        );
        // Remove any stale non-snapshot files so SurrealKV opens a clean store.
        remove_non_snapshot_entries(dir)?;

        let defaults = StoreConfig::on_disk(dir);
        let result: Result<Self, MemoryError> = async {
            // Opened as any later start opens it: what is written waits for the
            // disk, and a workflow's journal goes on in this very database.
            let settings =
                crate::engine_settings().node_membership_refresh_interval(crate::HEARTBEAT);
            let db = surrealdb::engine::any::connect((defaults.address(), settings))
                .await
                .map_err(|e| unavailable(&e))?;
            db.use_ns(&defaults.namespace)
                .use_db(&defaults.database)
                .await
                .map_err(|e| unavailable(&e))?;
            import_surrealql(&db, plaintext).await?;
            let (embedding_model, embedding_dimension) = read_embedding_config(&db).await?;
            let mut config = StoreConfig::on_disk(dir);
            config.embedding_model = embedding_model;
            config.embedding_dimension = embedding_dimension;
            let store = Self {
                db,
                config,
                last_fact_ms: Arc::new(AtomicI64::new(0)),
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
                    Ok(()) => Ok(store),
                    Err(error) if error.kind() == ErrorKind::NotFound => Ok(store),
                    Err(error) => Err(MemoryError::Backend(format!(
                        "remove encrypted memory snapshot: {error}"
                    ))),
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
