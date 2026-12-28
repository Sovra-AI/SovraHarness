//! Encrypted-at-rest snapshot persistence and plaintext/encrypted migration for
//! [`crate::SurrealStore`].
//!
//! When [`crate::StoreLocation::EncryptedOnDisk`] is active, `SurrealDB` runs in
//! memory (`mem://`) so every index (BM25 full-text, HNSW vector search, graph
//! relations and transactions) works identically while zero plaintext database
//! bytes ever touch disk. Mutations flush an atomic `SVE1`-encrypted `SurrealQL`
//! snapshot to `<dir>/memory.sve1` and zeroize exported plaintext bytes in memory.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicI64;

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
        let _guard = enc.flush_lock.lock().await;
        enc.ensure_unlocked()?;
        let exported = export_surrealql(&self.db).await?;
        let ciphertext = enc
            .vault
            .encrypt_for(VAULT_DOMAIN, VAULT_AAD, &exported)
            .map_err(vault_error)?;
        drop(exported);
        write_encrypted_snapshot(&enc.dir, &ciphertext)
    }

    pub(crate) async fn maybe_flush_encrypted(&self) -> Result<(), MemoryError> {
        if self.encrypted.is_some() {
            self.flush_encrypted().await?;
        }
        Ok(())
    }

    pub(crate) fn ensure_unlocked(&self) -> Result<(), MemoryError> {
        if let Some(enc) = &self.encrypted {
            enc.ensure_unlocked()?;
        }
        Ok(())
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
            let plain_db =
                surrealdb::engine::any::connect(format!("surrealkv://{}", dir.display()))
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
            let db = surrealdb::engine::any::connect(format!("surrealkv://{}", dir.display()))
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
