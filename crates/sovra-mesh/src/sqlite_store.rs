//! SQLite-backed group record storage with content-addressed detached blobs.
//!
//! Stores metadata and signed operation logs in `<dir>/groups.db` (WAL mode,
//! owner-only `0600` permissions on Unix) and detached encrypted payloads/chunks
//! in `<dir>/blobs/<2-hex-prefix>/<content_hash>.bin` (`0600` on Unix).
//!
//! Incremental upserts / `INSERT OR IGNORE` ensure updating `shown_at` or adding
//! a single operation never rewrites prior operation rows. On first open (and on
//! load/listing), legacy `<dir>/group.json` and `<dir>/group-<32 hex>.json` files
//! are atomically imported into SQLite, verified by row count, and renamed to
//! `<filename>.migrated.bak`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};
use sovra_core::SharedVaultCipher;
use sovra_core::Timestamp;
use sovra_core::group::{
    AskRecord, Bytes, ContentHash, DeviceId, FederatedSettings, GroupId, GroupRecord, GroupStore,
    GroupStoreError, GroupStores, InviteId, KnowledgeBody, KnowledgeOp, MembershipOp, OpHash,
    PeerAddress, PersonId, SavedInvite, WorkSettings,
};
use sovra_core::swarm::audit::WitnessMark;
use sovra_core::swarm::ledger::LedgerEntry;
use sovra_core::vault::is_encrypted_blob;

/// Whole-record seal for a SQLite slot. Separate from the JSON-file domain so a
/// copied `group.json` envelope cannot be replayed as a database blob.
const SEALED_DOMAIN: &str = "groups/sqlite";
/// Domain the JSON group files use. Legacy imports still have to open those.
const FILE_DOMAIN: &str = "groups/store";
const NORMALIZED_TABLES: &[&str] = &[
    "groups_meta",
    "membership_ops",
    "knowledge_ops",
    "lane_keys",
    "pending_invites",
    "peer_addresses",
    "audit_entries",
    "peer_audit_entries",
    "audit_witnesses",
    "audit_forked",
];

const DB_FILE: &str = "groups.db";
const BLOBS_DIR: &str = "blobs";
const PRIMARY_SLOT: &str = "group";
const MORE_PREFIX: &str = "group-";
const MORE_SUFFIX: &str = ".json";
const MIGRATED_SUFFIX: &str = ".migrated.bak";

/// Numbers each atomic blob temp write so concurrent puts never collide.
static NEXT_BLOB_TMP: AtomicU64 = AtomicU64::new(0);

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS groups_meta (
    slot_key TEXT PRIMARY KEY,
    group_id TEXT,
    person_id TEXT,
    person_name TEXT NOT NULL DEFAULT '',
    computer_name TEXT NOT NULL DEFAULT '',
    shown_at INTEGER,
    seen_op_count INTEGER NOT NULL DEFAULT 0,
    federated_json TEXT NOT NULL,
    asks_json TEXT NOT NULL DEFAULT '[]',
    work_json TEXT NOT NULL,
    help_train INTEGER NOT NULL DEFAULT 0,
    training_help INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS membership_ops (
    slot_key TEXT NOT NULL,
    op_hash TEXT NOT NULL,
    seq_inserted INTEGER NOT NULL,
    op_json TEXT NOT NULL,
    PRIMARY KEY (slot_key, op_hash)
);
CREATE INDEX IF NOT EXISTS idx_membership_ops_seq
    ON membership_ops (slot_key, seq_inserted);

CREATE TABLE IF NOT EXISTS knowledge_ops (
    slot_key TEXT NOT NULL,
    lane_id TEXT NOT NULL,
    op_hash TEXT NOT NULL,
    seq_inserted INTEGER NOT NULL,
    header_json TEXT NOT NULL,
    payload_hash TEXT,
    purged INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (slot_key, op_hash)
);
CREATE INDEX IF NOT EXISTS idx_knowledge_ops_seq
    ON knowledge_ops (slot_key, seq_inserted);
CREATE INDEX IF NOT EXISTS idx_knowledge_ops_lane_seq
    ON knowledge_ops (slot_key, lane_id, seq_inserted);
CREATE INDEX IF NOT EXISTS idx_knowledge_ops_payload
    ON knowledge_ops (slot_key, payload_hash) WHERE payload_hash IS NOT NULL;

CREATE TABLE IF NOT EXISTS lane_keys (
    slot_key TEXT NOT NULL,
    key_hash TEXT NOT NULL,
    sealed_bytes BLOB NOT NULL,
    PRIMARY KEY (slot_key, key_hash)
);

CREATE TABLE IF NOT EXISTS pending_invites (
    slot_key TEXT NOT NULL,
    invite_id TEXT NOT NULL,
    invite_json TEXT NOT NULL,
    used INTEGER NOT NULL DEFAULT 0,
    issuer TEXT,
    PRIMARY KEY (slot_key, invite_id)
);

CREATE TABLE IF NOT EXISTS peer_addresses (
    slot_key TEXT NOT NULL,
    device_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    address_json TEXT NOT NULL,
    PRIMARY KEY (slot_key, device_id)
);
CREATE INDEX IF NOT EXISTS idx_peer_addresses_pos
    ON peer_addresses (slot_key, position);

CREATE TABLE IF NOT EXISTS audit_entries (
    slot_key TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    author TEXT NOT NULL,
    seq INTEGER NOT NULL,
    position INTEGER NOT NULL,
    entry_json TEXT NOT NULL,
    PRIMARY KEY (slot_key, entry_hash)
);
CREATE INDEX IF NOT EXISTS idx_audit_entries_pos
    ON audit_entries (slot_key, position);
CREATE INDEX IF NOT EXISTS idx_audit_entries_author_seq
    ON audit_entries (slot_key, author, seq);

CREATE TABLE IF NOT EXISTS peer_audit_entries (
    slot_key TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    author TEXT NOT NULL,
    seq INTEGER NOT NULL,
    position INTEGER NOT NULL,
    entry_json TEXT NOT NULL,
    PRIMARY KEY (slot_key, entry_hash)
);
CREATE INDEX IF NOT EXISTS idx_peer_audit_entries_pos
    ON peer_audit_entries (slot_key, position);

CREATE TABLE IF NOT EXISTS audit_witnesses (
    slot_key TEXT NOT NULL,
    witness TEXT NOT NULL,
    size INTEGER NOT NULL,
    mark_json TEXT NOT NULL,
    PRIMARY KEY (slot_key, witness, size)
);

CREATE TABLE IF NOT EXISTS audit_forked (
    slot_key TEXT NOT NULL,
    device_id TEXT NOT NULL,
    PRIMARY KEY (slot_key, device_id)
);

CREATE TABLE IF NOT EXISTS sealed_slots (
    slot_key TEXT PRIMARY KEY,
    record_blob BLOB NOT NULL
);
";

#[derive(Debug)]
struct SharedDb {
    dir: PathBuf,
    db_path: PathBuf,
    conn: Mutex<Connection>,
    legacy_migrated: AtomicBool,
    wal_restricted: AtomicBool,
    vault: SharedVaultCipher,
}

impl SharedDb {
    fn open(dir: PathBuf, vault: SharedVaultCipher) -> Result<Self, GroupStoreError> {
        fs::create_dir_all(&dir).map_err(write_err)?;
        let blobs = dir.join(BLOBS_DIR);
        fs::create_dir_all(&blobs).map_err(write_err)?;
        #[cfg(unix)]
        {
            set_dir_mode(&dir);
            set_dir_mode(&blobs);
        }

        let db_path = dir.join(DB_FILE);
        ensure_owner_only_file(&db_path)?;

        let conn = Connection::open(&db_path).map_err(write_err_sql)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -16384;
             PRAGMA wal_autocheckpoint = 1000;",
        )
        .map_err(write_err_sql)?;
        conn.execute_batch(SCHEMA_SQL).map_err(write_err_sql)?;
        ensure_asks_column(&conn)?;
        restrict_db_files(&db_path);
        let wal_exists = wal_sidecar_exists(&db_path);

        let shared = Self {
            dir,
            db_path,
            conn: Mutex::new(conn),
            legacy_migrated: AtomicBool::new(false),
            wal_restricted: AtomicBool::new(wal_exists),
            vault,
        };
        shared.migrate_legacy_all()?;
        Ok(shared)
    }

    fn blob_path(&self, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        self.dir
            .join(BLOBS_DIR)
            .join(&hex[..2])
            .join(format!("{hex}.bin"))
    }

    fn put_blob(&self, hash: &ContentHash, data: &[u8]) -> Result<(), GroupStoreError> {
        let computed = blake3::hash(data);
        if computed.as_bytes() != hash.as_bytes() {
            return Err(GroupStoreError::Write("blob content hash mismatch".into()));
        }
        let path = self.blob_path(hash);
        let parent = path
            .parent()
            .ok_or_else(|| GroupStoreError::Write("blob path missing parent directory".into()))?;
        fs::create_dir_all(parent).map_err(write_err)?;
        #[cfg(unix)]
        set_dir_mode(parent);

        let seq = NEXT_BLOB_TMP.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".tmp.{}.{seq}", std::process::id()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let written = options
            .open(&temp)
            .and_then(|mut file| {
                file.write_all(data)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temp, &path));
        if let Err(error) = written {
            let _ = fs::remove_file(&temp);
            return Err(write_err(error));
        }
        #[cfg(unix)]
        {
            set_file_mode(&path);
            fs::File::open(parent)
                .and_then(|dir| dir.sync_all())
                .map_err(write_err)?;
        }
        Ok(())
    }

    fn get_blob(&self, hash: &ContentHash) -> Result<Option<Vec<u8>>, GroupStoreError> {
        let path = self.blob_path(hash);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(read_err(error)),
        };
        let computed = blake3::hash(&bytes);
        if computed.as_bytes() != hash.as_bytes() {
            return Err(GroupStoreError::Read("blob content hash mismatch".into()));
        }
        Ok(Some(bytes))
    }

    fn delete_blob(&self, hash: &ContentHash) -> Result<(), GroupStoreError> {
        let path = self.blob_path(hash);
        match fs::remove_file(&path) {
            Ok(()) => {
                #[cfg(unix)]
                if let Some(parent) = path.parent() {
                    let _ = fs::File::open(parent).and_then(|dir| dir.sync_all());
                }
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(write_err(error)),
        }
    }

    fn migrate_legacy_all(&self) -> Result<(), GroupStoreError> {
        if self.legacy_migrated.load(Ordering::Acquire) {
            return Ok(());
        }
        let primary = self.dir.join("group.json");
        if primary.is_file() {
            self.migrate_legacy_file(&primary, PRIMARY_SLOT)?;
        }
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.legacy_migrated.store(true, Ordering::Release);
                return Ok(());
            }
            Err(error) => return Err(read_err(error)),
        };
        let mut legacy_more = Vec::new();
        for entry in entries.filter_map(Result::ok) {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if let Some(slot_key) = legacy_slot_from_filename(&name) {
                legacy_more.push((entry.path(), slot_key));
            }
        }
        legacy_more.sort_by(|a, b| a.1.cmp(&b.1));
        for (path, slot_key) in legacy_more {
            if path.is_file() {
                self.migrate_legacy_file(&path, &slot_key)?;
            }
        }
        self.legacy_migrated.store(true, Ordering::Release);
        Ok(())
    }

    fn migrate_legacy_file(&self, path: &Path, slot_key: &str) -> Result<(), GroupStoreError> {
        let mut conn = self
            .conn
            .lock()
            .expect("sqlite connection lock is never poisoned");
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(write_err_sql)?;

        // Another handle may have migrated and renamed this file before we took the lock.
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tx.commit().map_err(write_err_sql)?;
                return Ok(());
            }
            Err(error) => return Err(read_err(error)),
        };
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("group.json");
        let plain = if is_encrypted_blob(&bytes) {
            self.vault
                .decrypt_for(FILE_DOMAIN, name.as_bytes(), &bytes)
                .map_err(|error| GroupStoreError::Read(error.to_string()))?
        } else {
            bytes
        };
        let record: GroupRecord = serde_json::from_slice(&plain)
            .map_err(|error| GroupStoreError::Read(format!("{}: {error}", path.display())))?;

        if self.vault.is_encrypted() {
            let blob = self.seal_record(slot_key, &record)?;
            tx.execute(
                "INSERT INTO sealed_slots (slot_key, record_blob) VALUES (?1, ?2)
                 ON CONFLICT(slot_key) DO UPDATE SET record_blob = excluded.record_blob",
                params![slot_key, blob],
            )
            .map_err(write_err_sql)?;
            delete_normalized_in_tx(&tx, slot_key)?;
        } else {
            save_in_tx(&tx, slot_key, &record)?;
            verify_counts_in_tx(&tx, slot_key, &record)?;
            tx.execute("DELETE FROM sealed_slots WHERE slot_key = ?1", [slot_key])
                .map_err(write_err_sql)?;
        }
        tx.commit().map_err(write_err_sql)?;
        restrict_db_files(&self.db_path);

        let backup = path.with_file_name(format!(
            "{}{MIGRATED_SUFFIX}",
            path.file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| GroupStoreError::Write("invalid legacy filename".into()))?
        ));
        fs::rename(path, &backup).map_err(write_err)?;
        #[cfg(unix)]
        if let Some(parent) = path.parent() {
            fs::File::open(parent)
                .and_then(|dir| dir.sync_all())
                .map_err(write_err)?;
        }
        tracing::info!(slot = slot_key, backup = %backup.display(), "migrated legacy group record to SQLite");
        Ok(())
    }

    fn load_slot(&self, slot_key: &str) -> Result<GroupRecord, GroupStoreError> {
        self.migrate_slot_if_legacy_present(slot_key)?;
        let conn = self
            .conn
            .lock()
            .expect("sqlite connection lock is never poisoned");
        if self.vault.is_encrypted()
            && let Some(blob) = sealed_blob(&conn, slot_key)?
        {
            return self.open_record(slot_key, &blob);
        }
        load_in_conn(&conn, slot_key)
    }

    fn save_slot(&self, slot_key: &str, record: &GroupRecord) -> Result<(), GroupStoreError> {
        let mut conn = self
            .conn
            .lock()
            .expect("sqlite connection lock is never poisoned");
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(write_err_sql)?;
        if self.vault.is_encrypted() {
            let blob = self.seal_record(slot_key, record)?;
            tx.execute(
                "INSERT INTO sealed_slots (slot_key, record_blob) VALUES (?1, ?2)
                 ON CONFLICT(slot_key) DO UPDATE SET record_blob = excluded.record_blob",
                params![slot_key, blob],
            )
            .map_err(write_err_sql)?;
            // The normalized tables would keep names and history in the clear.
            delete_normalized_in_tx(&tx, slot_key)?;
        } else {
            save_in_tx(&tx, slot_key, record)?;
            tx.execute("DELETE FROM sealed_slots WHERE slot_key = ?1", [slot_key])
                .map_err(write_err_sql)?;
        }
        tx.commit().map_err(write_err_sql)?;
        if !self.wal_restricted.load(Ordering::Acquire) && wal_sidecar_exists(&self.db_path) {
            restrict_db_files(&self.db_path);
            self.wal_restricted.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn remove_slot(&self, slot_key: &str) -> Result<(), GroupStoreError> {
        let mut conn = self
            .conn
            .lock()
            .expect("sqlite connection lock is never poisoned");
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(write_err_sql)?;
        delete_normalized_in_tx(&tx, slot_key)?;
        tx.execute("DELETE FROM sealed_slots WHERE slot_key = ?1", [slot_key])
            .map_err(write_err_sql)?;
        tx.commit().map_err(write_err_sql)?;
        Ok(())
    }

    /// Encrypts every slot into `sealed_slots`, or writes those blobs back into
    /// the normalized tables when local encryption is turned off.
    fn migrate_vault(&self, encrypt: bool) -> Result<(), GroupStoreError> {
        self.vault
            .cipher()
            .map_err(|error| GroupStoreError::Write(error.to_string()))?;
        if encrypt && !self.vault.is_unlocked() {
            return Err(GroupStoreError::Write(
                "Local encryption must be unlocked before encrypting group data.".into(),
            ));
        }
        let mut conn = self
            .conn
            .lock()
            .expect("sqlite connection lock is never poisoned");
        if encrypt {
            // Zero the plain rows as they are deleted. The rewrite below then
            // drops those pages so the name does not survive in free space.
            conn.execute_batch("PRAGMA secure_delete = ON;")
                .map_err(write_err_sql)?;
        }
        let slots = slot_keys(&conn)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(write_err_sql)?;
        for slot_key in slots {
            if encrypt {
                let record = if let Some(blob) = sealed_blob(&tx, &slot_key)? {
                    self.open_record(&slot_key, &blob)?
                } else {
                    load_in_conn(&tx, &slot_key)?
                };
                let blob = self.seal_record(&slot_key, &record)?;
                tx.execute(
                    "INSERT INTO sealed_slots (slot_key, record_blob) VALUES (?1, ?2)
                     ON CONFLICT(slot_key) DO UPDATE SET record_blob = excluded.record_blob",
                    params![slot_key, blob],
                )
                .map_err(write_err_sql)?;
                delete_normalized_in_tx(&tx, &slot_key)?;
            } else if let Some(blob) = sealed_blob(&tx, &slot_key)? {
                let record = self.open_record(&slot_key, &blob)?;
                save_in_tx(&tx, &slot_key, &record)?;
                tx.execute("DELETE FROM sealed_slots WHERE slot_key = ?1", [slot_key])
                    .map_err(write_err_sql)?;
            }
        }
        tx.commit().map_err(write_err_sql)?;
        if encrypt {
            // A delete only frees the page. The write-ahead log and free pages
            // still hold the plain names until the file is rewritten.
            conn.execute_batch(
                "PRAGMA wal_checkpoint(TRUNCATE);
                 VACUUM;
                 PRAGMA wal_checkpoint(TRUNCATE);
                 PRAGMA secure_delete = OFF;",
            )
            .map_err(write_err_sql)?;
            restrict_db_files(&self.db_path);
        }
        Ok(())
    }

    fn seal_record(
        &self,
        slot_key: &str,
        record: &GroupRecord,
    ) -> Result<Vec<u8>, GroupStoreError> {
        let plain = serde_json::to_vec(record).map_err(write_err_json)?;
        self.vault
            .encrypt_for(SEALED_DOMAIN, slot_key.as_bytes(), &plain)
            .map_err(|error| GroupStoreError::Write(error.to_string()))
    }

    fn open_record(&self, slot_key: &str, stored: &[u8]) -> Result<GroupRecord, GroupStoreError> {
        let plain = self
            .vault
            .decrypt_for(SEALED_DOMAIN, slot_key.as_bytes(), stored)
            .map_err(|error| GroupStoreError::Read(error.to_string()))?;
        serde_json::from_slice(&plain).map_err(read_err_json)
    }

    fn list_more_slots(&self) -> Result<Vec<String>, GroupStoreError> {
        self.migrate_legacy_all()?;
        let conn = self
            .conn
            .lock()
            .expect("sqlite connection lock is never poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT slot_key FROM groups_meta WHERE slot_key LIKE 'group-%'
                 UNION
                 SELECT slot_key FROM sealed_slots WHERE slot_key LIKE 'group-%'
                 ORDER BY slot_key",
            )
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(read_err_sql)?;
        let mut slots = Vec::new();
        for row in rows {
            let slot = row.map_err(read_err_sql)?;
            if is_more_slot_key(&slot) {
                slots.push(slot);
            }
        }
        Ok(slots)
    }

    fn migrate_slot_if_legacy_present(&self, slot_key: &str) -> Result<(), GroupStoreError> {
        if self.legacy_migrated.load(Ordering::Acquire) {
            return Ok(());
        }
        let legacy = self.dir.join(format!("{slot_key}{MORE_SUFFIX}"));
        if legacy.is_file() {
            self.migrate_legacy_file(&legacy, slot_key)?;
        }
        Ok(())
    }
}

/// Saves the primary group record in slot `"group"` inside `<dir>/groups.db`.
#[derive(Debug, Clone)]
pub struct SqliteGroupStore {
    shared: Arc<SharedDb>,
    slot_key: String,
}

impl SqliteGroupStore {
    /// Opens or creates `<dir>/groups.db` for the primary slot `"group"`,
    /// migrating any legacy `<dir>/group.json` and `<dir>/group-<32 hex>.json` files.
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self, GroupStoreError> {
        Self::open(dir, SharedVaultCipher::plaintext())
    }

    /// Same as [`Self::new`], using `vault` for legacy files and for records at rest.
    pub fn open(
        dir: impl Into<PathBuf>,
        vault: SharedVaultCipher,
    ) -> Result<Self, GroupStoreError> {
        let shared = Arc::new(SharedDb::open(dir.into(), vault)?);
        Ok(Self {
            shared,
            slot_key: PRIMARY_SLOT.to_owned(),
        })
    }

    fn with_slot(shared: Arc<SharedDb>, slot_key: String) -> Self {
        Self { shared, slot_key }
    }

    /// Returns a [`SqliteGroupStores`] handle sharing this store's single
    /// `groups.db` connection pool, so additional group slots never reopen the DB.
    pub fn stores(&self) -> SqliteGroupStores {
        SqliteGroupStores {
            shared: self.shared.clone(),
        }
    }

    /// Writes a content-addressed encrypted blob atomically, verifying its BLAKE3 hash.
    pub fn put_blob(&self, hash: &ContentHash, data: &[u8]) -> Result<(), GroupStoreError> {
        self.shared.put_blob(hash, data)
    }

    /// Reads a content-addressed encrypted blob, verifying its BLAKE3 hash on read.
    pub fn get_blob(&self, hash: &ContentHash) -> Result<Option<Vec<u8>>, GroupStoreError> {
        self.shared.get_blob(hash)
    }

    /// Physically removes `<dir>/blobs/<2-hex-prefix>/<content_hash>.bin` from disk.
    pub fn delete_blob(&self, hash: &ContentHash) -> Result<(), GroupStoreError> {
        self.shared.delete_blob(hash)
    }
}

#[async_trait::async_trait]
impl GroupStore for SqliteGroupStore {
    async fn load(&self) -> Result<GroupRecord, GroupStoreError> {
        self.shared.load_slot(&self.slot_key)
    }

    async fn save(&self, record: &GroupRecord) -> Result<(), GroupStoreError> {
        self.shared.save_slot(&self.slot_key, record)
    }

    async fn remove(&self) -> Result<(), GroupStoreError> {
        self.shared.remove_slot(&self.slot_key)
    }
}

/// Manages additional group slots `"group-<32 hex>"` inside `<dir>/groups.db`.
#[derive(Debug, Clone)]
pub struct SqliteGroupStores {
    shared: Arc<SharedDb>,
}

impl SqliteGroupStores {
    /// Opens or creates `<dir>/groups.db` for additional group slots,
    /// migrating any legacy `<dir>/group.json` and `<dir>/group-<32 hex>.json` files.
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self, GroupStoreError> {
        let shared = Arc::new(SharedDb::open(dir.into(), SharedVaultCipher::plaintext())?);
        Ok(Self { shared })
    }

    /// Encrypts or decrypts every group record in this database.
    pub fn migrate_vault(&self, encrypt: bool) -> Result<(), GroupStoreError> {
        self.shared.migrate_vault(encrypt)
    }

    /// Writes a content-addressed encrypted blob atomically, verifying its BLAKE3 hash.
    pub fn put_blob(&self, hash: &ContentHash, data: &[u8]) -> Result<(), GroupStoreError> {
        self.shared.put_blob(hash, data)
    }

    /// Reads a content-addressed encrypted blob, verifying its BLAKE3 hash on read.
    pub fn get_blob(&self, hash: &ContentHash) -> Result<Option<Vec<u8>>, GroupStoreError> {
        self.shared.get_blob(hash)
    }

    /// Physically removes `<dir>/blobs/<2-hex-prefix>/<content_hash>.bin` from disk.
    pub fn delete_blob(&self, hash: &ContentHash) -> Result<(), GroupStoreError> {
        self.shared.delete_blob(hash)
    }
}

#[async_trait::async_trait]
impl GroupStores for SqliteGroupStores {
    async fn existing(&self) -> Vec<Arc<dyn GroupStore>> {
        match self.shared.list_more_slots() {
            Ok(slots) => slots
                .into_iter()
                .map(|slot| {
                    Arc::new(SqliteGroupStore::with_slot(self.shared.clone(), slot))
                        as Arc<dyn GroupStore>
                })
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "couldn't list saved SQLite group slots");
                Vec::new()
            }
        }
    }

    fn fresh(&self) -> Option<Arc<dyn GroupStore>> {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).ok()?;
        let hex = id.iter().fold(String::with_capacity(32), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        });
        Some(Arc::new(SqliteGroupStore::with_slot(
            self.shared.clone(),
            format!("{MORE_PREFIX}{hex}"),
        )))
    }
}

fn is_more_slot_key(slot: &str) -> bool {
    slot.strip_prefix(MORE_PREFIX)
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn legacy_slot_from_filename(name: &str) -> Option<String> {
    if name.ends_with(MIGRATED_SUFFIX) {
        return None;
    }
    let id = name
        .strip_prefix(MORE_PREFIX)
        .and_then(|rest| rest.strip_suffix(MORE_SUFFIX))?;
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("{MORE_PREFIX}{id}"))
}

fn op_payload_hash(op: &KnowledgeOp) -> Option<ContentHash> {
    op.unsigned()
        .payload_hash
        .or_else(|| match &op.unsigned().body {
            KnowledgeBody::Detached { payload_hash, .. } => Some(*payload_hash),
            KnowledgeBody::Share { .. }
            | KnowledgeBody::Corroborate { .. }
            | KnowledgeBody::Withdraw { .. }
            | KnowledgeBody::Redact { .. }
            | KnowledgeBody::ShareArtifact { .. }
            | KnowledgeBody::ShareTemplate { .. }
            | KnowledgeBody::KeyGrant { .. }
            | KnowledgeBody::Sealed { .. }
            | KnowledgeBody::ShareFile { .. }
            | KnowledgeBody::ProjectOp { .. } => None,
        })
}

fn sealed_blob(conn: &Connection, slot_key: &str) -> Result<Option<Vec<u8>>, GroupStoreError> {
    conn.query_row(
        "SELECT record_blob FROM sealed_slots WHERE slot_key = ?1",
        [slot_key],
        |row| row.get(0),
    )
    .optional()
    .map_err(read_err_sql)
}

fn delete_normalized_in_tx(tx: &Transaction<'_>, slot_key: &str) -> Result<(), GroupStoreError> {
    for table in NORMALIZED_TABLES {
        let sql = format!("DELETE FROM {table} WHERE slot_key = ?1");
        tx.execute(&sql, [slot_key]).map_err(write_err_sql)?;
    }
    Ok(())
}

fn slot_keys(conn: &Connection) -> Result<Vec<String>, GroupStoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT slot_key FROM groups_meta
             UNION
             SELECT slot_key FROM sealed_slots
             ORDER BY slot_key",
        )
        .map_err(read_err_sql)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(read_err_sql)?;
    let mut slots = Vec::new();
    for row in rows {
        slots.push(row.map_err(read_err_sql)?);
    }
    Ok(slots)
}

fn save_in_tx(
    tx: &Transaction<'_>,
    slot_key: &str,
    record: &GroupRecord,
) -> Result<(), GroupStoreError> {
    let group_id = record.group.as_ref().map(GroupId::to_hex);
    let person_id = record.person.as_ref().map(PersonId::to_hex);
    let shown_at = record.shown_at.map(Timestamp::millis);
    let seen_op_count = i64::try_from(
        record
            .membership
            .len()
            .saturating_add(record.knowledge.len()),
    )
    .map_err(|_| GroupStoreError::Write("operation count exceeds SQLite integer limit".into()))?;
    let federated_json = serde_json::to_string(&record.federated).map_err(write_err_json)?;
    let asks_json = serde_json::to_string(&record.asks).map_err(write_err_json)?;
    let work_json = serde_json::to_string(&record.work).map_err(write_err_json)?;

    tx.prepare_cached(
        "INSERT INTO groups_meta (
             slot_key, group_id, person_id, person_name, computer_name,
             shown_at, seen_op_count, federated_json, asks_json, work_json, help_train, training_help
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(slot_key) DO UPDATE SET
             group_id = excluded.group_id,
             person_id = excluded.person_id,
             person_name = excluded.person_name,
             computer_name = excluded.computer_name,
             shown_at = excluded.shown_at,
             seen_op_count = excluded.seen_op_count,
             federated_json = excluded.federated_json,
             asks_json = excluded.asks_json,
             work_json = excluded.work_json,
             help_train = excluded.help_train,
             training_help = excluded.training_help
         WHERE
             groups_meta.group_id IS NOT excluded.group_id
             OR groups_meta.person_id IS NOT excluded.person_id
             OR groups_meta.person_name != excluded.person_name
             OR groups_meta.computer_name != excluded.computer_name
             OR groups_meta.shown_at IS NOT excluded.shown_at
             OR groups_meta.seen_op_count != excluded.seen_op_count
             OR groups_meta.federated_json != excluded.federated_json
             OR groups_meta.asks_json != excluded.asks_json
             OR groups_meta.work_json != excluded.work_json
             OR groups_meta.help_train != excluded.help_train
             OR groups_meta.training_help != excluded.training_help",
    )
    .map_err(write_err_sql)?
    .execute(params![
        slot_key,
        group_id,
        person_id,
        record.person_name,
        record.computer_name,
        shown_at,
        seen_op_count,
        federated_json,
        asks_json,
        work_json,
        i64::from(record.help_train),
        i64::from(record.training_help),
    ])
    .map_err(write_err_sql)?;

    sync_membership_ops(tx, slot_key, &record.membership)?;
    sync_knowledge_ops(tx, slot_key, &record.knowledge)?;
    sync_lane_keys(tx, slot_key, &record.lane_keys)?;
    sync_pending_invites(tx, slot_key, &record.invites)?;
    sync_peer_addresses(tx, slot_key, &record.addresses)?;
    sync_audit_table(tx, "audit_entries", slot_key, &record.audit)?;
    sync_audit_table(tx, "peer_audit_entries", slot_key, &record.peer_audit)?;
    sync_audit_witnesses(tx, slot_key, &record.audit_witnesses)?;
    sync_audit_forked(tx, slot_key, &record.audit_forked)?;
    Ok(())
}

fn sync_membership_ops(
    tx: &Transaction<'_>,
    slot_key: &str,
    ops: &[MembershipOp],
) -> Result<(), GroupStoreError> {
    let mut existing: BTreeMap<String, i64> = BTreeMap::new();
    let mut max_seq = 0i64;
    {
        let mut stmt = tx
            .prepare_cached("SELECT op_hash, seq_inserted FROM membership_ops WHERE slot_key = ?1")
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (hash, seq) = row.map_err(read_err_sql)?;
            max_seq = max_seq.max(seq);
            existing.insert(hash, seq);
        }
    }

    let mut wanted = BTreeSet::new();
    let mut to_insert = Vec::new();
    for op in ops {
        let hash = op.hash().to_hex();
        if wanted.insert(hash.clone()) && !existing.contains_key(&hash) {
            to_insert.push((hash, op));
        }
    }

    for stale in existing.keys().filter(|hash| !wanted.contains(*hash)) {
        tx.execute(
            "DELETE FROM membership_ops WHERE slot_key = ?1 AND op_hash = ?2",
            params![slot_key, stale],
        )
        .map_err(write_err_sql)?;
    }

    if !to_insert.is_empty() {
        let mut insert = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO membership_ops (slot_key, op_hash, seq_inserted, op_json)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(write_err_sql)?;
        for (hash, op) in to_insert {
            max_seq = max_seq
                .checked_add(1)
                .ok_or_else(|| GroupStoreError::Write("membership sequence overflow".into()))?;
            let json = serde_json::to_string(op).map_err(write_err_json)?;
            insert
                .execute(params![slot_key, hash, max_seq, json])
                .map_err(write_err_sql)?;
        }
    }
    Ok(())
}

fn sync_knowledge_ops(
    tx: &Transaction<'_>,
    slot_key: &str,
    ops: &[KnowledgeOp],
) -> Result<(), GroupStoreError> {
    let mut existing: BTreeMap<String, (i64, bool)> = BTreeMap::new();
    let mut max_seq = 0i64;
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT op_hash, seq_inserted, purged FROM knowledge_ops WHERE slot_key = ?1",
            )
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)? != 0,
                ))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (hash, seq, purged) = row.map_err(read_err_sql)?;
            max_seq = max_seq.max(seq);
            existing.insert(hash, (seq, purged));
        }
    }

    let redacted: BTreeSet<String> = ops
        .iter()
        .filter_map(|op| match &op.unsigned().body {
            KnowledgeBody::Redact { detail } => Some(detail.to_hex()),
            KnowledgeBody::Share { .. }
            | KnowledgeBody::Corroborate { .. }
            | KnowledgeBody::Withdraw { .. }
            | KnowledgeBody::ShareArtifact { .. }
            | KnowledgeBody::ShareTemplate { .. }
            | KnowledgeBody::KeyGrant { .. }
            | KnowledgeBody::Sealed { .. }
            | KnowledgeBody::Detached { .. }
            | KnowledgeBody::ShareFile { .. }
            | KnowledgeBody::ProjectOp { .. } => None,
        })
        .collect();

    let mut wanted = BTreeSet::new();
    let mut to_insert = Vec::new();
    let mut to_purge = Vec::new();
    for op in ops {
        let hash = op.hash().to_hex();
        if !wanted.insert(hash.clone()) {
            continue;
        }
        let is_purged = redacted.contains(&hash);
        match existing.get(&hash) {
            None => to_insert.push((hash, op, is_purged)),
            Some((_, was_purged)) if is_purged && !*was_purged => to_purge.push(hash),
            Some(_) => {}
        }
    }

    for stale in existing.keys().filter(|hash| !wanted.contains(*hash)) {
        tx.execute(
            "DELETE FROM knowledge_ops WHERE slot_key = ?1 AND op_hash = ?2",
            params![slot_key, stale],
        )
        .map_err(write_err_sql)?;
    }

    if !to_insert.is_empty() {
        let mut insert = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO knowledge_ops (
                     slot_key, lane_id, op_hash, seq_inserted, header_json, payload_hash, purged
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(write_err_sql)?;
        for (hash, op, is_purged) in to_insert {
            max_seq = max_seq
                .checked_add(1)
                .ok_or_else(|| GroupStoreError::Write("knowledge sequence overflow".into()))?;
            let lane_id = op.unsigned().lane.0.to_hex();
            let header_json = serde_json::to_string(op).map_err(write_err_json)?;
            let payload_hash = op_payload_hash(op).as_ref().map(ContentHash::to_hex);
            insert
                .execute(params![
                    slot_key,
                    lane_id,
                    hash,
                    max_seq,
                    header_json,
                    payload_hash,
                    i64::from(is_purged),
                ])
                .map_err(write_err_sql)?;
        }
    }

    if !to_purge.is_empty() {
        let mut update = tx
            .prepare_cached(
                "UPDATE knowledge_ops SET purged = 1 WHERE slot_key = ?1 AND op_hash = ?2",
            )
            .map_err(write_err_sql)?;
        for hash in to_purge {
            update
                .execute(params![slot_key, hash])
                .map_err(write_err_sql)?;
        }
    }
    Ok(())
}

fn sync_lane_keys(
    tx: &Transaction<'_>,
    slot_key: &str,
    keys: &BTreeMap<OpHash, Bytes>,
) -> Result<(), GroupStoreError> {
    let mut existing: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    {
        let mut stmt = tx
            .prepare_cached("SELECT key_hash, sealed_bytes FROM lane_keys WHERE slot_key = ?1")
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (hash, bytes) = row.map_err(read_err_sql)?;
            existing.insert(hash, bytes);
        }
    }
    let wanted: BTreeSet<String> = keys.keys().map(OpHash::to_hex).collect();
    for stale in existing.keys().filter(|hash| !wanted.contains(*hash)) {
        tx.execute(
            "DELETE FROM lane_keys WHERE slot_key = ?1 AND key_hash = ?2",
            params![slot_key, stale],
        )
        .map_err(write_err_sql)?;
    }
    if !keys.is_empty() {
        let mut upsert = tx
            .prepare_cached(
                "INSERT INTO lane_keys (slot_key, key_hash, sealed_bytes)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(slot_key, key_hash) DO UPDATE SET
                     sealed_bytes = excluded.sealed_bytes",
            )
            .map_err(write_err_sql)?;
        for (key_hash, sealed) in keys {
            let hex = key_hash.to_hex();
            if existing.get(&hex).map(Vec::as_slice) != Some(sealed.as_slice()) {
                upsert
                    .execute(params![slot_key, hex, sealed.as_slice()])
                    .map_err(write_err_sql)?;
            }
        }
    }
    Ok(())
}

fn sync_pending_invites(
    tx: &Transaction<'_>,
    slot_key: &str,
    invites: &[SavedInvite],
) -> Result<(), GroupStoreError> {
    let mut existing: BTreeMap<String, (String, i64, Option<String>)> = BTreeMap::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT invite_id, invite_json, used, issuer
                 FROM pending_invites WHERE slot_key = ?1",
            )
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ),
                ))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (id, val) = row.map_err(read_err_sql)?;
            existing.insert(id, val);
        }
    }
    let mut wanted = BTreeSet::new();
    for saved in invites {
        let id = InviteId::of(&saved.invite).0;
        let id_hex = ContentHash(id).to_hex();
        if !wanted.insert(id_hex.clone()) {
            continue;
        }
        let invite_json = serde_json::to_string(saved).map_err(write_err_json)?;
        let used = i64::from(saved.used);
        let issuer = saved.issuer.as_ref().map(DeviceId::to_hex);
        let current = (invite_json, used, issuer);
        if existing.get(&id_hex) != Some(&current) {
            tx.execute(
                "INSERT INTO pending_invites (slot_key, invite_id, invite_json, used, issuer)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(slot_key, invite_id) DO UPDATE SET
                     invite_json = excluded.invite_json,
                     used = excluded.used,
                     issuer = excluded.issuer",
                params![slot_key, id_hex, current.0, current.1, current.2],
            )
            .map_err(write_err_sql)?;
        }
    }
    for stale in existing.keys().filter(|id| !wanted.contains(*id)) {
        tx.execute(
            "DELETE FROM pending_invites WHERE slot_key = ?1 AND invite_id = ?2",
            params![slot_key, stale],
        )
        .map_err(write_err_sql)?;
    }
    Ok(())
}

fn sync_peer_addresses(
    tx: &Transaction<'_>,
    slot_key: &str,
    addresses: &[PeerAddress],
) -> Result<(), GroupStoreError> {
    let mut existing: BTreeMap<String, (i64, String)> = BTreeMap::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT device_id, position, address_json FROM peer_addresses WHERE slot_key = ?1",
            )
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (row.get::<_, i64>(1)?, row.get::<_, String>(2)?),
                ))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (id, val) = row.map_err(read_err_sql)?;
            existing.insert(id, val);
        }
    }
    let mut wanted = BTreeMap::new();
    for (index, address) in addresses.iter().enumerate() {
        let pos = i64::try_from(index)
            .map_err(|_| GroupStoreError::Write("address position overflow".into()))?;
        let json = serde_json::to_string(address).map_err(write_err_json)?;
        wanted.insert(address.device.to_hex(), (pos, json));
    }
    for stale in existing.keys().filter(|id| !wanted.contains_key(*id)) {
        tx.execute(
            "DELETE FROM peer_addresses WHERE slot_key = ?1 AND device_id = ?2",
            params![slot_key, stale],
        )
        .map_err(write_err_sql)?;
    }
    for (device_id, current) in wanted {
        if existing.get(&device_id) != Some(&current) {
            tx.execute(
                "INSERT INTO peer_addresses (slot_key, device_id, position, address_json)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(slot_key, device_id) DO UPDATE SET
                     position = excluded.position,
                     address_json = excluded.address_json",
                params![slot_key, device_id, current.0, current.1],
            )
            .map_err(write_err_sql)?;
        }
    }
    Ok(())
}

fn sync_audit_table(
    tx: &Transaction<'_>,
    table: &str,
    slot_key: &str,
    entries: &[LedgerEntry],
) -> Result<(), GroupStoreError> {
    let mut existing: BTreeMap<String, i64> = BTreeMap::new();
    {
        let sql = format!("SELECT entry_hash, position FROM {table} WHERE slot_key = ?1");
        let mut stmt = tx.prepare_cached(&sql).map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (hash, pos) = row.map_err(read_err_sql)?;
            existing.insert(hash, pos);
        }
    }

    let mut wanted = BTreeSet::new();
    let mut to_insert = Vec::new();
    let mut to_move = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let hash = entry.hash().to_hex();
        if !wanted.insert(hash.clone()) {
            continue;
        }
        let pos = i64::try_from(index)
            .map_err(|_| GroupStoreError::Write("audit entry position overflow".into()))?;
        match existing.get(&hash) {
            None => to_insert.push((hash, pos, entry)),
            Some(old_pos) if *old_pos != pos => to_move.push((hash, pos)),
            Some(_) => {}
        }
    }

    for stale in existing.keys().filter(|hash| !wanted.contains(*hash)) {
        let sql = format!("DELETE FROM {table} WHERE slot_key = ?1 AND entry_hash = ?2");
        tx.execute(&sql, params![slot_key, stale])
            .map_err(write_err_sql)?;
    }

    if !to_insert.is_empty() {
        let sql = format!(
            "INSERT OR IGNORE INTO {table} (
                 slot_key, entry_hash, author, seq, position, entry_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
        );
        let mut insert = tx.prepare_cached(&sql).map_err(write_err_sql)?;
        for (hash, pos, entry) in to_insert {
            let seq = i64::try_from(entry.body.seq)
                .map_err(|_| GroupStoreError::Write("audit sequence overflow".into()))?;
            let json = serde_json::to_string(entry).map_err(write_err_json)?;
            insert
                .execute(params![
                    slot_key,
                    hash,
                    entry.body.author.to_hex(),
                    seq,
                    pos,
                    json
                ])
                .map_err(write_err_sql)?;
        }
    }

    if !to_move.is_empty() {
        let sql =
            format!("UPDATE {table} SET position = ?3 WHERE slot_key = ?1 AND entry_hash = ?2");
        let mut update = tx.prepare_cached(&sql).map_err(write_err_sql)?;
        for (hash, pos) in to_move {
            update
                .execute(params![slot_key, hash, pos])
                .map_err(write_err_sql)?;
        }
    }
    Ok(())
}

fn sync_audit_witnesses(
    tx: &Transaction<'_>,
    slot_key: &str,
    witnesses: &[WitnessMark],
) -> Result<(), GroupStoreError> {
    let mut existing: BTreeMap<(String, i64), String> = BTreeMap::new();
    {
        let mut stmt = tx
            .prepare("SELECT witness, size, mark_json FROM audit_witnesses WHERE slot_key = ?1")
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((
                    (row.get::<_, String>(0)?, row.get::<_, i64>(1)?),
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (key, val) = row.map_err(read_err_sql)?;
            existing.insert(key, val);
        }
    }
    let mut wanted = BTreeSet::new();
    for mark in witnesses {
        let size = i64::try_from(mark.size)
            .map_err(|_| GroupStoreError::Write("witness size overflow".into()))?;
        let key = (mark.witness.to_hex(), size);
        if !wanted.insert(key.clone()) {
            continue;
        }
        let json = serde_json::to_string(mark).map_err(write_err_json)?;
        if existing.get(&key) != Some(&json) {
            tx.execute(
                "INSERT INTO audit_witnesses (slot_key, witness, size, mark_json)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(slot_key, witness, size) DO UPDATE SET
                     mark_json = excluded.mark_json",
                params![slot_key, key.0, key.1, json],
            )
            .map_err(write_err_sql)?;
        }
    }
    for stale in existing.keys().filter(|key| !wanted.contains(*key)) {
        tx.execute(
            "DELETE FROM audit_witnesses WHERE slot_key = ?1 AND witness = ?2 AND size = ?3",
            params![slot_key, stale.0, stale.1],
        )
        .map_err(write_err_sql)?;
    }
    Ok(())
}

fn sync_audit_forked(
    tx: &Transaction<'_>,
    slot_key: &str,
    forked: &BTreeSet<DeviceId>,
) -> Result<(), GroupStoreError> {
    let mut existing = BTreeSet::new();
    {
        let mut stmt = tx
            .prepare("SELECT device_id FROM audit_forked WHERE slot_key = ?1")
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| row.get::<_, String>(0))
            .map_err(read_err_sql)?;
        for row in rows {
            existing.insert(row.map_err(read_err_sql)?);
        }
    }
    let wanted: BTreeSet<String> = forked.iter().map(DeviceId::to_hex).collect();
    for stale in existing.difference(&wanted) {
        tx.execute(
            "DELETE FROM audit_forked WHERE slot_key = ?1 AND device_id = ?2",
            params![slot_key, stale],
        )
        .map_err(write_err_sql)?;
    }
    for added in wanted.difference(&existing) {
        tx.execute(
            "INSERT OR IGNORE INTO audit_forked (slot_key, device_id) VALUES (?1, ?2)",
            params![slot_key, added],
        )
        .map_err(write_err_sql)?;
    }
    Ok(())
}

fn verify_counts_in_tx(
    tx: &Transaction<'_>,
    slot_key: &str,
    record: &GroupRecord,
) -> Result<(), GroupStoreError> {
    let unique_membership: BTreeSet<OpHash> =
        record.membership.iter().map(MembershipOp::hash).collect();
    let unique_knowledge: BTreeSet<OpHash> =
        record.knowledge.iter().map(KnowledgeOp::hash).collect();
    let unique_invites: BTreeSet<[u8; 32]> = record
        .invites
        .iter()
        .map(|i| InviteId::of(&i.invite).0)
        .collect();
    let unique_addrs: BTreeSet<DeviceId> = record.addresses.iter().map(|a| a.device).collect();
    let unique_audit: BTreeSet<ContentHash> = record.audit.iter().map(LedgerEntry::hash).collect();
    let unique_peer_audit: BTreeSet<ContentHash> =
        record.peer_audit.iter().map(LedgerEntry::hash).collect();
    let unique_witnesses: BTreeSet<(DeviceId, u64)> = record
        .audit_witnesses
        .iter()
        .map(|w| (w.witness, w.size))
        .collect();

    let checks = [
        ("membership_ops", unique_membership.len()),
        ("knowledge_ops", unique_knowledge.len()),
        ("lane_keys", record.lane_keys.len()),
        ("pending_invites", unique_invites.len()),
        ("peer_addresses", unique_addrs.len()),
        ("audit_entries", unique_audit.len()),
        ("peer_audit_entries", unique_peer_audit.len()),
        ("audit_witnesses", unique_witnesses.len()),
        ("audit_forked", record.audit_forked.len()),
    ];
    for (table, expected) in checks {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE slot_key = ?1");
        let actual: i64 = tx
            .query_row(&sql, [slot_key], |row| row.get(0))
            .map_err(read_err_sql)?;
        let expected_i64 = i64::try_from(expected)
            .map_err(|_| GroupStoreError::Write("expected count overflow".into()))?;
        if actual != expected_i64 {
            return Err(GroupStoreError::Write(format!(
                "migration count mismatch for {table}: expected {expected_i64}, found {actual}"
            )));
        }
    }
    Ok(())
}

fn load_in_conn(conn: &Connection, slot_key: &str) -> Result<GroupRecord, GroupStoreError> {
    let meta = conn
        .query_row(
            "SELECT group_id, person_id, person_name, computer_name,
                    shown_at, federated_json, asks_json, work_json, help_train, training_help
             FROM groups_meta WHERE slot_key = ?1",
            [slot_key],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, i64>(8)? != 0,
                    row.get::<_, i64>(9)? != 0,
                ))
            },
        )
        .optional()
        .map_err(read_err_sql)?;

    let Some((
        group_id,
        person_id,
        person_name,
        computer_name,
        shown_at,
        federated_json,
        asks_json,
        work_json,
        help_train,
        training_help,
    )) = meta
    else {
        return Ok(GroupRecord::default());
    };

    let group = group_id
        .as_deref()
        .map(GroupId::from_hex)
        .transpose()
        .map_err(|error| GroupStoreError::Read(error.to_string()))?;
    let person = person_id
        .as_deref()
        .map(PersonId::from_hex)
        .transpose()
        .map_err(|error| GroupStoreError::Read(error.to_string()))?;
    let federated: FederatedSettings =
        serde_json::from_str(&federated_json).map_err(read_err_json)?;
    let asks: Vec<AskRecord> = serde_json::from_str(&asks_json).map_err(read_err_json)?;
    let work: WorkSettings = serde_json::from_str(&work_json).map_err(read_err_json)?;

    let membership = load_json_vec::<MembershipOp>(
        conn,
        "SELECT op_json FROM membership_ops WHERE slot_key = ?1 ORDER BY seq_inserted ASC",
        slot_key,
    )?;
    let knowledge = load_json_vec::<KnowledgeOp>(
        conn,
        "SELECT header_json FROM knowledge_ops WHERE slot_key = ?1 ORDER BY seq_inserted ASC",
        slot_key,
    )?;
    let invites = load_json_vec::<SavedInvite>(
        conn,
        "SELECT invite_json FROM pending_invites WHERE slot_key = ?1 ORDER BY invite_id ASC",
        slot_key,
    )?;
    let addresses = load_json_vec::<PeerAddress>(
        conn,
        "SELECT address_json FROM peer_addresses WHERE slot_key = ?1 ORDER BY position ASC",
        slot_key,
    )?;
    let audit = load_json_vec::<LedgerEntry>(
        conn,
        "SELECT entry_json FROM audit_entries WHERE slot_key = ?1 ORDER BY position ASC",
        slot_key,
    )?;
    let peer_audit = load_json_vec::<LedgerEntry>(
        conn,
        "SELECT entry_json FROM peer_audit_entries WHERE slot_key = ?1 ORDER BY position ASC",
        slot_key,
    )?;
    let audit_witnesses = load_json_vec::<WitnessMark>(
        conn,
        "SELECT mark_json FROM audit_witnesses WHERE slot_key = ?1 ORDER BY witness ASC, size ASC",
        slot_key,
    )?;

    let mut lane_keys = BTreeMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT key_hash, sealed_bytes FROM lane_keys WHERE slot_key = ?1")
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(read_err_sql)?;
        for row in rows {
            let (hex, bytes) = row.map_err(read_err_sql)?;
            let key_hash =
                OpHash::from_hex(&hex).map_err(|error| GroupStoreError::Read(error.to_string()))?;
            lane_keys.insert(key_hash, Bytes::from(bytes));
        }
    }

    let mut audit_forked = BTreeSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT device_id FROM audit_forked WHERE slot_key = ?1")
            .map_err(read_err_sql)?;
        let rows = stmt
            .query_map([slot_key], |row| row.get::<_, String>(0))
            .map_err(read_err_sql)?;
        for row in rows {
            let hex = row.map_err(read_err_sql)?;
            let device = DeviceId::from_hex(&hex)
                .map_err(|error| GroupStoreError::Read(error.to_string()))?;
            audit_forked.insert(device);
        }
    }

    Ok(GroupRecord {
        person,
        person_name,
        computer_name,
        group,
        membership,
        knowledge,
        addresses,
        shown_at: shown_at.map(Timestamp),
        invites,
        federated,
        asks,
        work,
        training_help,
        help_train,
        audit,
        peer_audit,
        audit_witnesses,
        audit_forked,
        lane_keys,
    })
}

fn load_json_vec<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    sql: &str,
    slot_key: &str,
) -> Result<Vec<T>, GroupStoreError> {
    let mut stmt = conn.prepare(sql).map_err(read_err_sql)?;
    let rows = stmt
        .query_map([slot_key], |row| row.get::<_, String>(0))
        .map_err(read_err_sql)?;
    let mut out = Vec::new();
    for row in rows {
        let json = row.map_err(read_err_sql)?;
        out.push(serde_json::from_str(&json).map_err(read_err_json)?);
    }
    Ok(out)
}

fn ensure_asks_column(conn: &Connection) -> Result<(), GroupStoreError> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(groups_meta)")
        .map_err(read_err_sql)?;
    let has_asks = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(read_err_sql)?
        .filter_map(Result::ok)
        .any(|name| name == "asks_json");
    drop(stmt);
    if !has_asks {
        conn.execute(
            "ALTER TABLE groups_meta ADD COLUMN asks_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .map_err(write_err_sql)?;
    }
    Ok(())
}

fn ensure_owner_only_file(path: &Path) -> Result<(), GroupStoreError> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let _ = options.open(path).map_err(write_err)?;
    #[cfg(unix)]
    set_file_mode(path);
    Ok(())
}

fn wal_sidecar_exists(db_path: &Path) -> bool {
    let mut name = db_path.as_os_str().to_os_string();
    name.push("-wal");
    PathBuf::from(name).exists()
}

fn restrict_db_files(db_path: &Path) {
    #[cfg(unix)]
    {
        set_file_mode(db_path);
        for suffix in ["-wal", "-shm"] {
            let mut name = db_path.as_os_str().to_os_string();
            name.push(suffix);
            let sidecar = PathBuf::from(name);
            if sidecar.exists() {
                set_file_mode(&sidecar);
            }
        }
    }
    #[cfg(not(unix))]
    let _ = db_path;
}

#[cfg(unix)]
fn set_file_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(unix)]
fn set_dir_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as map_err function pointers"
)]
fn read_err(error: std::io::Error) -> GroupStoreError {
    GroupStoreError::Read(error.to_string())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as map_err function pointers"
)]
fn write_err(error: std::io::Error) -> GroupStoreError {
    GroupStoreError::Write(error.to_string())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as map_err function pointers"
)]
fn read_err_sql(error: rusqlite::Error) -> GroupStoreError {
    GroupStoreError::Read(error.to_string())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as map_err function pointers"
)]
fn write_err_sql(error: rusqlite::Error) -> GroupStoreError {
    GroupStoreError::Write(error.to_string())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as map_err function pointers"
)]
fn read_err_json(error: serde_json::Error) -> GroupStoreError {
    GroupStoreError::Read(error.to_string())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as map_err function pointers"
)]
fn write_err_json(error: serde_json::Error) -> GroupStoreError {
    GroupStoreError::Write(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::FileGroupStore;
    use sovra_core::group::{
        KnowledgeBody, MembershipBody, Role, Signature, UnsignedKnowledge, UnsignedOp,
    };

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sovra-mesh-sqlite-{tag}-{}-{}",
            std::process::id(),
            NEXT_BLOB_TMP.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creates temp dir");
        dir
    }

    fn make_membership(
        group: GroupId,
        author: DeviceId,
        person: PersonId,
        seq: u64,
    ) -> MembershipOp {
        UnsignedOp {
            group,
            author,
            seq,
            prev: None,
            deps: Vec::new(),
            at: Timestamp(i64::try_from(seq).expect("small")),
            body: MembershipBody::Genesis {
                name: "Home".into(),
                nonce: [u8::try_from(seq % 250).expect("fits"); 16],
                founder: person,
                founder_name: "Mum".into(),
                device_name: "Laptop".into(),
            },
        }
        .sign(Signature([u8::try_from(seq % 250).expect("fits"); 64]))
    }

    fn make_knowledge(
        group: GroupId,
        author: DeviceId,
        seq: u64,
        text: &str,
        replaces: Vec<OpHash>,
    ) -> KnowledgeOp {
        let lane = sovra_core::group::LaneId::whole_group(&group);
        UnsignedKnowledge {
            group,
            lane,
            author,
            seq,
            prev: None,
            deps: Vec::new(),
            at: Timestamp(i64::try_from(seq).expect("small")),
            membership_heads: Vec::new(),
            payload_hash: None,
            body: KnowledgeBody::Share {
                text: text.into(),
                about: vec!["home".into()],
                valid_at: None,
                replaces,
            },
        }
        .sign(Signature(
            [u8::try_from((seq + 10) % 250).expect("fits"); 64],
        ))
    }

    #[tokio::test]
    async fn migrates_legacy_primary_and_additional_json_records_without_loss() {
        let dir = temp_dir("migrate");
        let group_a = GroupId([11; 32]);
        let group_b = GroupId([22; 32]);
        let device = DeviceId([33; 32]);
        let person = PersonId([44; 32]);

        let invite = sovra_core::group::Invite::new(
            group_a,
            sovra_core::group::InviteKind::Person {
                name: "Dad".into(),
                role: Role::Member,
            },
            [5; 16],
            Timestamp(100),
        );
        let audit_entry = sovra_core::swarm::ledger::UnsignedEntry {
            origin: "home/audit".into(),
            author: device,
            seq: 1,
            prev: None,
            at: Timestamp(10),
            event: sovra_core::swarm::ledger::AuditEvent::Stored {
                item: ContentHash::of(b"doc"),
                kind: sovra_core::swarm::ledger::ItemKind::Document,
                department: sovra_core::swarm::department::DepartmentId::new("general")
                    .expect("valid"),
                device,
            },
        }
        .sign_with(Signature([9; 64]));
        let mut lane_keys = BTreeMap::new();
        lane_keys.insert(OpHash([77; 32]), Bytes::from(vec![1, 2, 3, 4]));
        let mut audit_forked = BTreeSet::new();
        audit_forked.insert(DeviceId([88; 32]));

        let primary_record = GroupRecord {
            person: Some(person),
            person_name: "Mum".into(),
            computer_name: "Kitchen Mac".into(),
            group: Some(group_a),
            membership: vec![make_membership(group_a, device, person, 1)],
            knowledge: vec![make_knowledge(
                group_a,
                device,
                1,
                "boiler serviced",
                vec![],
            )],
            addresses: vec![PeerAddress {
                device,
                relay: Some("https://relay.example/".into()),
                addrs: vec!["127.0.0.1:1234".into()],
            }],
            shown_at: Some(Timestamp(500)),
            invites: vec![SavedInvite {
                invite,
                used: false,
                issuer: None,
            }],
            audit: vec![audit_entry.clone()],
            peer_audit: vec![audit_entry],
            audit_witnesses: vec![WitnessMark {
                witness: DeviceId([66; 32]),
                size: 1,
                signature: Signature([7; 64]),
            }],
            audit_forked,
            lane_keys,
            ..GroupRecord::default()
        };
        FileGroupStore::new(&dir)
            .save(&primary_record)
            .await
            .expect("writes legacy primary");

        let extra_name = "group-0123456789abcdef0123456789abcdef.json";
        let extra_record = GroupRecord {
            person: Some(person),
            person_name: "Mum".into(),
            computer_name: "Kitchen Mac".into(),
            group: Some(group_b),
            membership: vec![make_membership(group_b, device, person, 2)],
            knowledge: vec![make_knowledge(group_b, device, 2, "club schedule", vec![])],
            ..GroupRecord::default()
        };
        let extra_bytes = serde_json::to_vec(&extra_record).expect("encodes extra");
        fs::write(dir.join(extra_name), extra_bytes).expect("writes legacy extra");

        // Opening SqliteGroupStore triggers automatic zero-loss migration.
        let store = SqliteGroupStore::new(&dir).expect("opens sqlite store");
        let loaded = store.load().await.expect("loads migrated primary");
        assert_eq!(loaded, primary_record);
        assert!(!dir.join("group.json").exists());
        assert!(dir.join("group.json.migrated.bak").exists());
        assert!(!dir.join(extra_name).exists());
        assert!(dir.join(format!("{extra_name}.migrated.bak")).exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let dir_mode = fs::metadata(&dir).expect("dir exists").permissions().mode();
            assert_eq!(dir_mode & 0o777, 0o700, "groups/ must be 0700");
            let blobs_mode = fs::metadata(dir.join(BLOBS_DIR))
                .expect("blobs dir exists")
                .permissions()
                .mode();
            assert_eq!(blobs_mode & 0o777, 0o700, "groups/blobs/ must be 0700");
            let mode = fs::metadata(dir.join(DB_FILE))
                .expect("db exists")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let stores = SqliteGroupStores::new(&dir).expect("opens sqlite stores");
        let existing = stores.existing().await;
        assert_eq!(existing.len(), 1);
        assert_eq!(existing[0].load().await.expect("loads extra"), extra_record);

        // Removing the extra slot leaves primary intact and ignores .migrated.bak.
        existing[0].remove().await.expect("removes extra");
        assert!(stores.existing().await.is_empty());
        assert_eq!(store.load().await.expect("primary intact"), primary_record);

        fs::remove_dir_all(&dir).expect("cleans up");
    }

    #[tokio::test]
    async fn shown_at_update_does_not_rewrite_op_rows_and_delete_blob_removes_file() {
        let dir = temp_dir("incremental");
        let group = GroupId([1; 32]);
        let device = DeviceId([2; 32]);
        let person = PersonId([3; 32]);
        let store = SqliteGroupStore::new(&dir).expect("opens sqlite store");

        let mut record = GroupRecord {
            person: Some(person),
            person_name: "Alex".into(),
            computer_name: "Desk".into(),
            group: Some(group),
            membership: vec![make_membership(group, device, person, 1)],
            knowledge: vec![
                make_knowledge(group, device, 1, "first note", vec![]),
                make_knowledge(group, device, 2, "second note", vec![]),
            ],
            shown_at: Some(Timestamp(10)),
            ..GroupRecord::default()
        };
        store.save(&record).await.expect("initial save");

        // Install triggers to prove shown_at never touches op tables.
        {
            let conn = store.shared.conn.lock().expect("not poisoned");
            conn.execute_batch(
                "CREATE TABLE write_audit (tbl TEXT NOT NULL, op TEXT NOT NULL);
                 CREATE TRIGGER m_ins AFTER INSERT ON membership_ops BEGIN
                     INSERT INTO write_audit VALUES ('membership_ops', 'insert');
                 END;
                 CREATE TRIGGER m_upd AFTER UPDATE ON membership_ops BEGIN
                     INSERT INTO write_audit VALUES ('membership_ops', 'update');
                 END;
                 CREATE TRIGGER m_del AFTER DELETE ON membership_ops BEGIN
                     INSERT INTO write_audit VALUES ('membership_ops', 'delete');
                 END;
                 CREATE TRIGGER k_ins AFTER INSERT ON knowledge_ops BEGIN
                     INSERT INTO write_audit VALUES ('knowledge_ops', 'insert');
                 END;
                 CREATE TRIGGER k_upd AFTER UPDATE ON knowledge_ops BEGIN
                     INSERT INTO write_audit VALUES ('knowledge_ops', 'update');
                 END;
                 CREATE TRIGGER k_del AFTER DELETE ON knowledge_ops BEGIN
                     INSERT INTO write_audit VALUES ('knowledge_ops', 'delete');
                 END;",
            )
            .expect("creates audit triggers");
        }

        record.shown_at = Some(Timestamp(200));
        store.save(&record).await.expect("shown_at save");
        let events_after_shown: i64 = store
            .shared
            .conn
            .lock()
            .expect("not poisoned")
            .query_row("SELECT COUNT(*) FROM write_audit", [], |row| row.get(0))
            .expect("counts audit rows");
        assert_eq!(
            events_after_shown, 0,
            "shown_at must not rewrite any op row"
        );

        // Adding one knowledge op inserts exactly one row with zero updates/deletes.
        record
            .knowledge
            .push(make_knowledge(group, device, 3, "third note", vec![]));
        store.save(&record).await.expect("append op save");
        let ops: Vec<(String, String)> = {
            let conn = store.shared.conn.lock().expect("not poisoned");
            let mut stmt = conn
                .prepare("SELECT tbl, op FROM write_audit")
                .expect("prepares");
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .expect("queries")
                .map(|r| r.expect("row"))
                .collect()
        };
        assert_eq!(ops, vec![("knowledge_ops".into(), "insert".into())]);
        assert_eq!(store.load().await.expect("reloads"), record);

        // Detached blob put/get/hash-check/delete round trip.
        let payload = b"encrypted chunk bytes";
        let hash = ContentHash::of(payload);
        let wrong = ContentHash([0xaa; 32]);
        assert!(store.put_blob(&wrong, payload).is_err());
        store.put_blob(&hash, payload).expect("puts blob");
        let blob_path = store.shared.blob_path(&hash);
        assert!(blob_path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&blob_path)
                .expect("blob exists")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(
            store.get_blob(&hash).expect("reads blob").as_deref(),
            Some(payload.as_slice())
        );

        // Corrupting the file on disk is caught by BLAKE3 verification.
        fs::write(&blob_path, b"corrupted bytes!!!!!!").expect("corrupts");
        assert!(store.get_blob(&hash).is_err());

        // delete_blob physically removes <hash>.bin from disk.
        store.delete_blob(&hash).expect("deletes blob");
        assert!(!blob_path.exists());
        assert_eq!(store.get_blob(&hash).expect("missing blob"), None);

        fs::remove_dir_all(&dir).expect("cleans up");
    }

    struct XorCipher(u8);

    impl sovra_core::vault::VaultCipher for XorCipher {
        fn encrypt(
            &self,
            _domain: &str,
            _aad: &[u8],
            plaintext: &[u8],
        ) -> Result<Vec<u8>, sovra_core::vault::VaultError> {
            let mut out = sovra_core::vault::SVE1_MAGIC.to_vec();
            out.extend(plaintext.iter().map(|byte| byte ^ self.0));
            Ok(out)
        }

        fn decrypt(
            &self,
            _domain: &str,
            _aad: &[u8],
            ciphertext: &[u8],
        ) -> Result<Vec<u8>, sovra_core::vault::VaultError> {
            let body = ciphertext
                .strip_prefix(sovra_core::vault::SVE1_MAGIC)
                .ok_or(sovra_core::vault::VaultError::InvalidCiphertext)?;
            Ok(body.iter().map(|byte| byte ^ self.0).collect())
        }
    }

    fn database_bytes(dir: &Path) -> Vec<u8> {
        let mut all = Vec::new();
        for name in ["groups.db", "groups.db-wal", "groups.db-shm"] {
            if let Ok(bytes) = fs::read(dir.join(name)) {
                all.extend(bytes);
            }
        }
        all
    }

    #[tokio::test]
    async fn local_encryption_seals_group_records_and_round_trips() {
        let dir = temp_dir("sealed");
        let vault = SharedVaultCipher::unlocked(Arc::new(XorCipher(0x5a)));
        let store = SqliteGroupStore::open(&dir, vault).expect("opens sealed store");
        let record = GroupRecord {
            person_name: "Mum".into(),
            computer_name: "Kitchen".into(),
            federated: FederatedSettings {
                details: [sovra_core::FactId("ticked-dentist".into())].into(),
                ..FederatedSettings::default()
            },
            ..GroupRecord::default()
        };
        store.save(&record).await.expect("saves sealed record");
        assert!(
            !database_bytes(&dir)
                .windows(14)
                .any(|window| window == b"ticked-dentist"),
            "a sealed database must not say which details were ticked"
        );
        assert!(
            !database_bytes(&dir)
                .windows(3)
                .any(|window| window == b"Mum"),
            "a sealed database must not keep the person name in the clear"
        );
        assert_eq!(store.load().await.expect("loads sealed record"), record);

        store
            .stores()
            .migrate_vault(false)
            .expect("writes the record back in the clear");
        assert!(
            database_bytes(&dir)
                .windows(3)
                .any(|window| window == b"Mum")
        );
        assert!(
            database_bytes(&dir)
                .windows(14)
                .any(|window| window == b"ticked-dentist"),
            "the check above looks for what is really written"
        );
        assert_eq!(store.load().await.expect("loads clear record"), record);

        store
            .stores()
            .migrate_vault(true)
            .expect("seals the record again");
        assert!(
            !database_bytes(&dir)
                .windows(3)
                .any(|window| window == b"Mum")
        );
        assert_eq!(store.load().await.expect("loads resealed record"), record);

        fs::remove_dir_all(&dir).expect("cleans up");
    }

    #[tokio::test]
    async fn persists_asks_audit_log_and_federated_policy_across_reopen() {
        let dir = temp_dir("asks-roundtrip");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
                .expect("sets permissive dir");
        }
        let store = SqliteGroupStore::new(&dir).expect("opens sqlite store");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&dir).expect("dir exists").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "SqliteGroupStore must tighten dir to 0700");
        }
        let record = GroupRecord {
            federated: FederatedSettings {
                answer: true,
                ask: true,
                allowed_topics: vec!["dentist".into(), "school".into()],
                redact_secrets: true,
                details: [
                    sovra_core::FactId("fact-dentist".into()),
                    sovra_core::FactId("fact-school".into()),
                ]
                .into(),
                details_explained: true,
            },
            asks: vec![AskRecord {
                asked_by: "Dad".into(),
                computer: "Desktop".into(),
                question: "who is the dentist".into(),
                answered: 1,
                at: Timestamp(42_000),
            }],
            ..GroupRecord::default()
        };
        store.save(&record).await.expect("saves record with asks");
        drop(store);

        let reopened = SqliteGroupStore::new(&dir).expect("reopens sqlite store");
        let loaded = reopened.load().await.expect("loads record");
        assert_eq!(loaded.asks, record.asks);
        assert_eq!(loaded.federated, record.federated);

        fs::remove_dir_all(&dir).expect("cleans up");
    }
}
