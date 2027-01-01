//! Persistent, local, read-only folder ingestion. SQLite owns the derived index;
//! capability directory handles bound source reads to explicitly granted roots.

mod answers;
mod automatic;
mod catalogue;
mod derived;
mod graph;
mod history;
mod map;
mod matching;
mod mounts;
mod readings;
mod report;
mod scan;
mod semantic;
mod summary;
#[cfg(test)]
mod tests;
mod tidy;
mod unwanted;
mod watch;

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cap_std::fs::Dir;
use rusqlite::{Connection, OptionalExtension as _, params};
use sha2::{Digest as _, Sha256};
use sovra_core::file_index::{
    CatalogPage, CatalogQuery, FileIndex, IndexError, IndexPassage, IndexProgress, IndexQuery,
    IndexStatus, IndexedRoot, PassageRef, ScanCancellation, ScanObserver,
};

/// Batch writers reuse compiled SQL as each file passes through the same few
/// catalogue, history and chunk updates. Statements return to the connection
/// cache before the next transaction commits.
trait BatchWrites {
    fn execute_cached(&self, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<usize>;
}
impl BatchWrites for Connection {
    fn execute_cached(&self, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<usize> {
        self.prepare_cached(sql)?.execute(args)
    }
}

/// The count and notification walks need only a type hint. Some filesystems
/// omit it from directory entries, so fall back to no-follow entry metadata.
fn entry_type(entry: &cap_std::fs::DirEntry) -> std::io::Result<cap_std::fs::FileType> {
    let kind = entry.file_type()?;
    if kind.is_file() || kind.is_dir() || kind.is_symlink() {
        Ok(kind)
    } else {
        entry.metadata().map(|metadata| metadata.file_type())
    }
}

const SCHEMA_VERSION: i64 = 23;

/// Removing a folder rebuilds the search indexes once when the folder holds at least
/// one part in this many of all indexed passages; below that, row-by-row is cheaper.
const REBUILD_SHARE: i64 = 4;

/// How long one search may spend preparing a language's word-stem index.
const LANGUAGE_FILL_BUDGET: Duration = Duration::from_secs(2);

/// Maximum idle SQLite connections kept warm per `LocalFileIndex`.
const MAX_POOLED_CONNECTIONS: usize = 4;

/// Default busy timeout restored whenever a pooled connection is returned.
const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
struct ConnectionPool {
    conns: Mutex<Vec<Connection>>,
    /// True once the database file on disk has been opened and migrated for the current epoch.
    /// Cleared (along with `conns`) whenever corrupt-DB recovery replaces the file.
    schema_ready: AtomicBool,
}

impl ConnectionPool {
    fn reset(&self) {
        self.schema_ready.store(false, Ordering::Release);
        self.conns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

#[derive(Debug)]
pub struct LocalFileIndex {
    directory: PathBuf,
    /// Held by a scan from its beginning to its end, and by other long changes.
    writes: Mutex<()>,
    /// When large files were last read.
    readings: readings::Readings,
    /// How far the preparation of search by meaning has come.
    meaning: semantic::Progress,
    /// Warm SQLite connections kept ready across calls (page cache + prepared statements).
    pool: std::sync::Arc<ConnectionPool>,
}

/// Borrowed SQLite connection returned to [`LocalFileIndex::pool`] on drop.
pub(super) struct PooledConnection {
    pool: std::sync::Arc<ConnectionPool>,
    conn: Option<Connection>,
}

impl Deref for PooledConnection {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.conn
            .as_ref()
            .expect("pooled connection present until drop")
    }
}

impl DerefMut for PooledConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.conn
            .as_mut()
            .expect("pooled connection present until drop")
    }
}

impl Drop for PooledConnection {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        // Never leak a per-call timeout handler or extended busy_timeout to the next borrower.
        let _ = conn.progress_handler(0, None::<fn() -> bool>);
        let _ = conn.busy_timeout(DEFAULT_BUSY_TIMEOUT);
        if !conn.is_autocommit() || !self.pool.schema_ready.load(Ordering::Acquire) {
            return;
        }
        let mut pool = self
            .pool
            .conns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Re-check under the pool lock so a concurrent corrupt-DB recovery cannot
        // have a stale connection slipped back in after draining the pool.
        if self.pool.schema_ready.load(Ordering::Acquire) && pool.len() < MAX_POOLED_CONNECTIONS {
            pool.push(conn);
        }
    }
}

impl LocalFileIndex {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            writes: Mutex::new(()),
            readings: readings::Readings::default(),
            meaning: semantic::Progress::default(),
            pool: std::sync::Arc::new(ConnectionPool::default()),
        }
    }

    /// The word-stem table to search for a language, or `None` while it is still
    /// being filled. Filling is skipped while a scan or another writer is at work,
    /// and is bounded so one search never waits for a whole index to be stemmed.
    fn language_table(
        &self,
        db: &Connection,
        language: sovra_core::knowledge_analysis::Language,
    ) -> Result<Option<String>, IndexError> {
        if let Some(table) = matching::language_ready(db, language).map_err(|e| db_error(&e))? {
            return Ok(Some(table));
        }
        let _guard = match self.writes.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(guard)) => guard.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(None),
        };
        let deadline = std::time::Instant::now() + LANGUAGE_FILL_BUDGET;
        match matching::language_fill(db, language, deadline) {
            Ok(true) => matching::language_ready(db, language).map_err(|e| db_error(&e)),
            Ok(false) => Ok(None),
            Err(error) if matching::busy(&error) => Ok(None),
            Err(error) => Err(db_error(&error)),
        }
    }

    fn connect_pooled(&self) -> Result<PooledConnection, IndexError> {
        if std::fs::symlink_metadata(&self.directory).is_ok_and(|m| m.is_symlink()) {
            return Err(IndexError(
                "The index storage folder cannot be a symbolic link.".into(),
            ));
        }
        let path = self.directory.join("files.sqlite3");
        if self.pool.schema_ready.load(Ordering::Acquire) {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if !meta.is_file() || meta.is_symlink() => {
                    return Err(IndexError(
                        "The index database must be a regular file.".into(),
                    ));
                }
                Ok(_) => {
                    let pooled = self
                        .pool
                        .conns
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .pop();
                    if let Some(conn) = pooled {
                        return Ok(PooledConnection {
                            pool: std::sync::Arc::clone(&self.pool),
                            conn: Some(conn),
                        });
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    self.pool.reset();
                }
                Err(error) => return Err(io_error(&error)),
            }
        }
        let db = self.open_fresh(&path)?;
        Ok(PooledConnection {
            pool: std::sync::Arc::clone(&self.pool),
            conn: Some(db),
        })
    }

    fn connect(&self) -> Result<Connection, IndexError> {
        if std::fs::symlink_metadata(&self.directory).is_ok_and(|m| m.is_symlink()) {
            return Err(IndexError(
                "The index storage folder cannot be a symbolic link.".into(),
            ));
        }
        let path = self.directory.join("files.sqlite3");
        self.open_fresh(&path)
    }

    fn open_fresh(&self, path: &Path) -> Result<Connection, IndexError> {
        crate::private_directory(&self.directory).map_err(|e| IndexError(e.to_string()))?;
        for attempt in 0..2 {
            ensure_index_file(path)?;
            match open_and_configure(path) {
                Ok(db) => {
                    self.pool.schema_ready.store(true, Ordering::Release);
                    return Ok(db);
                }
                Err(OpenError::Corrupt(error)) if attempt == 0 => {
                    self.pool.reset();
                    quarantine_corrupt_db(path, &error)?;
                }
                Err(OpenError::Corrupt(error)) => return Err(db_error(&error)),
                Err(OpenError::Index(error)) => return Err(error),
            }
        }
        Err(IndexError(
            "What Sovra read from your folders could not be opened.".into(),
        ))
    }
}

enum OpenError {
    Corrupt(rusqlite::Error),
    Index(IndexError),
}

fn ensure_index_file(path: &Path) -> Result<(), IndexError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || meta.is_symlink() => {
            return Err(IndexError(
                "The index database must be a regular file.".into(),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            match options.open(path) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io_error(&error)),
            }
        }
        Err(error) => return Err(io_error(&error)),
        Ok(_) => {}
    }
    Ok(())
}

fn is_corrupt_db_error(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
    )
}

fn map_open_err(error: rusqlite::Error) -> OpenError {
    if is_corrupt_db_error(&error) {
        OpenError::Corrupt(error)
    } else {
        OpenError::Index(db_error(&error))
    }
}

fn open_and_configure(path: &Path) -> Result<Connection, OpenError> {
    let mut db = Connection::open(path).map_err(map_open_err)?;
    db.set_prepared_statement_cache_capacity(32);
    matching::register(&db).map_err(map_open_err)?;
    db.busy_timeout(DEFAULT_BUSY_TIMEOUT)
        .map_err(map_open_err)?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(map_open_err)?;
    if version > SCHEMA_VERSION {
        return Err(OpenError::Index(IndexError(
            "What was read from your folders was saved by a newer Sovra. Update Sovra to use it."
                .into(),
        )));
    }
    // `synchronous` belongs to the connection, not the file: set only by the
    // connection that created the database, every later one synced the log on
    // each commit. The index is derived data and stays consistent without that.
    db.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-16384; PRAGMA temp_store=MEMORY; PRAGMA mmap_size=268435456;",
    )
    .map_err(map_open_err)?;
    let journal_mode: String = db
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .map_err(map_open_err)?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        db.execute_batch("PRAGMA journal_mode=WAL;")
            .map_err(map_open_err)?;
    }
    if version < SCHEMA_VERSION {
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(map_open_err)?;
        // Another reader may have initialized this database while this
        // connection waited for the migration lock.
        let current: i64 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(map_open_err)?;
        if current > SCHEMA_VERSION {
            return Err(OpenError::Index(IndexError(
                "What was read from your folders was saved by a newer Sovra. Update Sovra to use it.".into(),
            )));
        }
        migrate(&tx, current, SCHEMA_VERSION).map_err(OpenError::Index)?;
        tx.commit().map_err(map_open_err)?;
    }
    Ok(db)
}

fn quarantine_corrupt_db(path: &Path, error: &rusqlite::Error) -> Result<(), IndexError> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let quarantine = path.with_file_name(format!("files.sqlite3.corrupt-{stamp}"));
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", path.display()));
        let to = PathBuf::from(format!("{}{suffix}.corrupt-{stamp}", path.display()));
        match std::fs::rename(&from, &to) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(io_error(&err)),
        }
    }
    tracing::warn!(
        path = %path.display(),
        quarantine = %quarantine.display(),
        error = %error,
        "quarantined corrupt file index database; recreating a fresh index"
    );
    Ok(())
}

/// Brings a database from the version it was saved with up to `target`, one step at a
/// time. A step must stay quick on an index of any size: anything that has to visit
/// many rows belongs in the background, in small parts, as [`unwanted`] does.
fn migrate(tx: &Connection, current: i64, target: i64) -> Result<(), IndexError> {
    for step in current + 1..=target {
        let sql = match step {
            1 => include_str!("schema.sql"),
            2 => include_str!("catalogue_v2.sql"),
            3 => {
                "CREATE INDEX IF NOT EXISTS file_catalogue_version ON index_files(current_version) WHERE available=1; PRAGMA user_version=3;"
            }
            // Creates its tables itself, then imports what was indexed before them.
            4 => "",
            5 => include_str!("history_indexes_v5.sql"),
            6 => include_str!("semantic_v6.sql"),
            7 => include_str!("knowledge_v7.sql"),
            8 => include_str!("summary_v8.sql"),
            9 => include_str!("report_v9.sql"),
            10 => include_str!("partial_v10.sql"),
            11 => include_str!("knowledge_v11.sql"),
            12 => include_str!("word_forms_v12.sql"),
            13 => include_str!("answers_v13.sql"),
            14 => include_str!("mask_v14.sql"),
            15 => {
                "CREATE INDEX IF NOT EXISTS knowledge_property_id ON index_knowledge_relations(json_extract(kind,'$.property.id')); PRAGMA user_version=15;"
            }
            16 => include_str!("automatic_v16.sql"),
            17 => include_str!("semantic_v17.sql"),
            18 => include_str!("unwanted_v18.sql"),
            19 => include_str!("tidy_v19.sql"),
            20 => include_str!("tidy_v20.sql"),
            21 => include_str!("semantic_v21.sql"),
            22 => include_str!("mounts_v22.sql"),
            23 => include_str!("undecoded_v23.sql"),
            _ => unreachable!("every version up to the current one has a step"),
        };
        tx.execute_batch(sql).map_err(|e| db_error(&e))?;
        match step {
            2 => name_catalogued_files(tx)?,
            4 => history::migrate(tx)?,
            18 => unwanted::find_kernel_files(tx)?,
            _ => {}
        }
    }
    Ok(())
}

fn name_catalogued_files(tx: &Connection) -> Result<(), IndexError> {
    let mut statement = tx
        .prepare("SELECT id,path FROM index_files")
        .map_err(|e| db_error(&e))?;
    let rows = statement
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| db_error(&e))?;
    for row in rows {
        let (id, path) = row.map_err(|e| db_error(&e))?;
        let (name, directory, extension) = catalogue::path_parts(&path);
        tx.execute(
            "UPDATE index_files SET filename=?2,directory=?3,extension=?4 WHERE id=?1",
            params![id, name, directory, extension],
        )
        .map_err(|e| db_error(&e))?;
    }
    Ok(())
}

impl FileIndex for LocalFileIndex {
    fn table_wording(&self, reference: &PassageRef) -> Result<Option<String>, IndexError> {
        let db = self.connect_pooled()?;
        let mut stmt = db.prepare("SELECT c.body,vc.start_line,vc.end_line FROM index_files f JOIN index_version_chunks vc ON vc.version_id=f.current_version JOIN index_chunks c ON c.id=vc.chunk_id WHERE f.root_id=?1 AND f.id=?2 AND f.current_version=?3 AND f.available=1 ORDER BY vc.ordinal").map_err(|e|db_error(&e))?;
        let mut rows = stmt
            .query(params![
                reference.root_id,
                reference.file_id,
                reference.version_id
            ])
            .map_err(|e| db_error(&e))?;
        let mut whole = String::new();
        let mut prev_end_line: Option<u32> = None;
        while let Some(row) = rows.next().map_err(|e| db_error(&e))? {
            let text: String = row.get(0).map_err(|e| db_error(&e))?;
            let start_line: u32 = row.get(1).map_err(|e| db_error(&e))?;
            let end_line: u32 = row.get(2).map_err(|e| db_error(&e))?;
            let mut body = sovra_core::file_index::passage_wording(&text);
            if let Some(prev_end) = prev_end_line {
                let skip = overlap_prefix_len(&whole, prev_end, body, start_line);
                body = &body[skip..];
            }
            prev_end_line = Some(end_line);
            if whole.len() + body.len() > sovra_core::knowledge_analysis::MAX_ANALYSIS_BYTES {
                return Ok(None);
            }
            whole.push_str(body);
        }
        Ok((!whole.is_empty()).then_some(whole))
    }
    fn binary_mask(
        &self,
        r: &PassageRef,
    ) -> Result<Option<sovra_core::knowledge_analysis::mask::Mask>, IndexError> {
        let db = self.connect_pooled()?;
        let row:Option<(u16,u16,Vec<u8>)>=db.query_row("SELECT m.width,m.height,m.bits FROM index_masks m JOIN index_files f ON f.current_version=m.version_id JOIN index_version_chunks vc ON vc.version_id=m.version_id WHERE f.root_id=?1 AND f.id=?2 AND f.current_version=?3 AND f.available=1 AND vc.ordinal=?4",params![r.root_id,r.file_id,r.version_id,r.ordinal],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).optional().map_err(|e|db_error(&e))?;
        row.map(|(w, h, b)| {
            sovra_core::knowledge_analysis::mask::Mask::unpack(w.into(), h.into(), &b)
                .ok_or_else(|| IndexError("The saved binary image is incomplete.".into()))
        })
        .transpose()
    }
    fn save_answer(
        &self,
        reference: &PassageRef,
    ) -> Result<sovra_core::file_index::DatedAnswer, IndexError> {
        self.store_answer(reference)
    }
    fn remove_answer(&self, reference: &PassageRef) -> Result<(), IndexError> {
        self.forget_answer(reference)
    }
    fn saved_answers(
        &self,
        before: Option<u64>,
    ) -> Result<sovra_core::file_index::SavedAnswerPage, IndexError> {
        self.answer_page(before)
    }
    fn report(
        &self,
        query: &sovra_core::file_index::NoticeQuery,
    ) -> Result<sovra_core::file_index::NoticePage, IndexError> {
        let mut db = self.connect_pooled()?;
        report::query(&mut db, query)
    }
    fn summaries(&self) -> Option<&dyn sovra_core::file_index::summary::SummaryIndex> {
        Some(self)
    }
    fn automatic(&self) -> Option<&dyn sovra_core::file_index::automatic::AutomaticIndex> {
        Some(self)
    }
    fn knowledge(&self) -> Option<&dyn sovra_core::file_index::graph::FileKnowledge> {
        Some(self)
    }
    fn semantic(&self) -> Option<&dyn sovra_core::file_index::semantic::SemanticIndex> {
        Some(self)
    }
    fn history(
        &self,
        query: &sovra_core::file_index::FileHistoryQuery,
    ) -> Result<sovra_core::file_index::FileHistory, IndexError> {
        let mut db = self.connect_pooled()?;
        history::query(&mut db, query)
    }
    fn read_history(
        &self,
        reference: &sovra_core::file_index::HistoryPassageRef,
    ) -> Result<sovra_core::file_index::HistoricalPassage, IndexError> {
        let mut db = self.connect_pooled()?;
        history::read(&mut db, reference)
    }
    fn map_folder(
        &self,
        root: &str,
        after: &str,
        history: bool,
    ) -> Result<sovra_core::knowledge_map::MapPage, IndexError> {
        let db = self.connect_pooled()?;
        map::folder_page(&db, root, after, history)
    }
    fn catalogue(&self, query: &CatalogQuery) -> Result<CatalogPage, IndexError> {
        let mut db = self.connect_pooled()?;
        catalogue::query(&mut db, query)
    }
    fn list(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        let db = self.connect_pooled()?;
        let mut query = db
            .prepare("SELECT details FROM index_roots ORDER BY path")
            .map_err(|error| db_error(&error))?;
        query
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| db_error(&error))?
            .map(|row| decode(&row.map_err(|error| db_error(&error))?))
            .collect()
    }

    fn recover(&self) -> Result<(), IndexError> {
        let _guard = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let db = self.connect_pooled()?;
        history::recover(&db)?;
        for mut root in self.list()? {
            if root.status == IndexStatus::Scanning {
                root.status = IndexStatus::Interrupted;
                root.issues.push(
                    "Reading was cut short the last time. Read the folder again to finish.".into(),
                );
                save_root(&db, &root)?;
            }
        }
        Ok(())
    }

    fn add_root(&self, path: &Path) -> Result<IndexedRoot, IndexError> {
        let _guard = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = std::fs::canonicalize(path).map_err(|e| io_error(&e))?;
        let display = path
            .to_str()
            .ok_or_else(|| IndexError("Choose a folder with a Unicode path.".into()))?;
        let dir =
            Dir::open_ambient_dir(&path, cap_std::ambient_authority()).map_err(|e| io_error(&e))?;
        if mounts::is_kernel(&dir) {
            return Err(IndexError(mounts::REFUSED.into()));
        }
        let identity = scan::identity(&dir.dir_metadata().map_err(|e| io_error(&e))?);
        let db = self.connect_pooled()?;
        if let Some(details) = db
            .query_row(
                "SELECT details FROM index_roots WHERE path=?1",
                [display],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|error| db_error(&error))?
        {
            return decode(&details);
        }
        let root = IndexedRoot {
            id: digest(display.as_bytes()),
            path: path.clone(),
            status: IndexStatus::Pending,
            progress: IndexProgress::default(),
            issues: vec![],
            completed_at: None,
            auto_refresh: true,
            scan_options: sovra_core::file_index::ScanOptions::default(),
            train_ok: false,
        };
        db.execute(
            "INSERT INTO index_roots(id,path,identity,details) VALUES(?1,?2,?3,?4)",
            params![root.id, display, identity, encode(&root)?],
        )
        .map_err(|error| db_error(&error))?;
        Ok(root)
    }

    fn scan(&self, root_id: &str, observer: &dyn ScanObserver) -> Result<IndexedRoot, IndexError> {
        let _guard = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut db = self.connect_pooled()?;
        let mut root = get_root(&db, root_id)?;
        // The last walk's total, unless the settings changed what belongs to the folder.
        let expected = (matches!(root.status, IndexStatus::Ready | IndexStatus::Failed)
            && root.progress.walk_complete)
            .then_some(root.progress.discovered);
        root.status = IndexStatus::Scanning;
        root.progress = IndexProgress::default();
        root.issues.clear();
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        save_root(&tx, &root)?;
        let activity = history::begin(&tx, root_id)?;
        let mut report = report::Report::begin(&tx, root_id, activity)?;
        tx.commit().map_err(|e| db_error(&e))?;
        let started = std::time::Instant::now();
        observer.progress(&root);
        let start = scan::Start {
            activity,
            report: &mut report,
            expected,
            readings: &self.readings,
        };
        let result = scan::run(&mut db, &mut root, &self.directory, observer, start);
        if observer.cancellation().is_some() || result.is_err() {
            self.readings.forget(root_id);
        }
        // One slow final file may finish between progress samples.
        root.progress.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match (observer.cancellation(), result) {
            (Some(ScanCancellation::Requested), _) => {
                root.status = IndexStatus::Cancelled;
                root.auto_refresh = false;
            }
            (Some(ScanCancellation::Interrupted), _) => root.status = IndexStatus::Interrupted,
            (None, Ok(scan::Completion::Complete)) => {
                root.status = IndexStatus::Ready;
                root.completed_at = Some(now());
            }
            (None, Ok(scan::Completion::Incomplete)) => root.status = IndexStatus::Failed,
            (None, Err(error)) => {
                root.status = IndexStatus::Failed;
                root.progress.failed += 1;
                report.append(
                    &mut db,
                    &[report::PendingNotice {
                        kind: sovra_core::file_index::NoticeKind::Failed,
                        path: ".".into(),
                        message: Some(error.to_string()),
                    }],
                )?;
                scan::issue(&mut root, &error.to_string());
            }
        }
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        save_root(&tx, &root)?;
        report.finish(&tx)?;
        history::finish(&tx, activity, root.status)?;
        tx.commit().map_err(|e| db_error(&e))?;
        let _ = db.execute_batch("PRAGMA optimize;");
        observer.progress(&root);
        Ok(root)
    }

    fn set_auto_refresh(&self, root_id: &str, enabled: bool) -> Result<(), IndexError> {
        let _guard = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let db = self.connect_pooled()?;
        let mut root = get_root(&db, root_id)?;
        root.auto_refresh = enabled;
        save_root(&db, &root)
    }

    fn set_train_ok(&self, root_id: &str, enabled: bool) -> Result<(), IndexError> {
        // Not behind `writes`: a scan holds that for as long as it runs, and
        // `save_root` keeps whatever mark is stored when the scan saves.
        let db = self.connect_pooled()?;
        set_train_mark(&db, root_id, enabled)
    }

    fn training_size(&self, root_id: &str) -> Result<u64, IndexError> {
        let db = self.connect_pooled()?;
        training_size(&db, root_id)
    }

    fn training_text(&self, root_id: &str, max_bytes: usize) -> Result<Vec<String>, IndexError> {
        let db = self.connect_pooled()?;
        training_text(&db, root_id, max_bytes)
    }

    fn set_scan_options(
        &self,
        root_id: &str,
        options: sovra_core::file_index::ScanOptions,
    ) -> Result<(), IndexError> {
        let _guard = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut db = self.connect_pooled()?;
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        let mut root = get_root(&tx, root_id)?;
        if root.scan_options == options {
            return Ok(());
        }
        // Publish the new policy and remove excluded files from current retrieval
        // together; cancellation of the following scan cannot restore them.
        if root.scan_options.include_hidden != options.include_hidden
            || root.scan_options.include_generated != options.include_generated
        {
            let mut after = String::new();
            loop {
                let rows = {
                    let mut statement = tx.prepare("SELECT id,path FROM index_files WHERE root_id=?1 AND path>?2 AND available=1 ORDER BY path LIMIT 256").map_err(|e| db_error(&e))?;
                    statement
                        .query_map(params![root_id, after], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                        })
                        .map_err(|e| db_error(&e))?
                        .collect::<rusqlite::Result<Vec<_>>>()
                        .map_err(|e| db_error(&e))?
                };
                if rows.is_empty() {
                    break;
                }
                for (id, path) in rows {
                    if path
                        .split('/')
                        .any(|name| options.exclusion_reason(name).is_some())
                    {
                        tx.execute("UPDATE index_files SET available=0 WHERE id=?1", [&id])
                            .map_err(|e| db_error(&e))?;
                    }
                    after = path;
                }
            }
        }
        root.scan_options = options;
        root.status = IndexStatus::Pending;
        save_root(&tx, &root)?;
        tx.commit().map_err(|e| db_error(&e))
    }

    fn watch(
        &self,
        root: &IndexedRoot,
        changes: std::sync::Arc<dyn sovra_core::file_index::IndexChanges>,
    ) -> Result<Box<dyn sovra_core::file_index::IndexWatch>, IndexError> {
        watch::start(root, &self.directory, changes)
    }

    fn remove(&self, root_id: &str) -> Result<(), IndexError> {
        let _guard = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut db = self.connect_pooled()?;
        let tx = db.transaction().map_err(|error| db_error(&error))?;
        // A home-directory grant can hold hundreds of thousands of files and
        // millions of chunks. Per-file catalogue updates and per-chunk search
        // index deletes make that removal look stuck. Suspend those row
        // triggers, delete the grant, then rebuild search once. Grant-level
        // triggers stay so saved quotations, summaries and pending reviews
        // still follow the folder.
        //
        // The rebuild reads every chunk that remains, so it only pays when the
        // folder is a large share of the index. A small folder beside a large one
        // is deleted row by row instead.
        let (leaving, total): (i64, i64) = tx
            .query_row(
                "SELECT (SELECT count(*) FROM index_files f JOIN index_versions v ON v.file_id=f.id JOIN index_version_chunks vc ON vc.version_id=v.id WHERE f.root_id=?1),(SELECT count(*) FROM index_chunks)",
                [root_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|error| db_error(&error))?;
        let rebuild = leaving.saturating_mul(REBUILD_SHARE) >= total;
        let triggers = if rebuild {
            // Contentless language stem tables cannot run FTS5 rebuild; drop them before
            // suspending triggers so they refill cleanly on the next search in that language.
            matching::forget_languages(&tx).map_err(|error| db_error(&error))?;
            // Invalidate any summaries referencing files from this folder before
            // suspending `summary_deleted_source`.
            tx.execute(
                "UPDATE index_summaries SET invalidated=CAST(strftime('%s','now') AS INTEGER),reason='\"source_changed\"'
                 WHERE invalidated IS NULL AND id IN (SELECT s.summary_id FROM index_summary_sources s JOIN index_files f ON f.id=s.file_id WHERE f.root_id=?1)",
                [root_id],
            )
            .map_err(|error| db_error(&error))?;
            suspend_row_triggers(&tx)?
        } else {
            Vec::new()
        };
        // Hidden with the folder at once, and deleted in the background.
        let claims: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM index_knowledge_evidence WHERE root_id=?1)",
                [root_id],
                |row| row.get(0),
            )
            .map_err(|error| db_error(&error))?;
        if claims {
            tidy::recheck_claims(&tx)?;
        }
        tx.execute("DELETE FROM index_files WHERE root_id=?1", [root_id])
            .map_err(|error| db_error(&error))?;
        tx.execute("DELETE FROM index_chunks WHERE NOT EXISTS (SELECT 1 FROM index_version_chunks vc WHERE vc.chunk_id=index_chunks.id)", []).map_err(|error| db_error(&error))?;
        if rebuild {
            tx.execute_batch(
                "INSERT INTO index_fts(index_fts) VALUES('rebuild');
                 INSERT INTO index_word_forms(index_word_forms) VALUES('rebuild');
                 DELETE FROM index_auto_counts;
                 INSERT INTO index_auto_counts(facet,label,n)
                     SELECT 'kind',kind,count(*) FROM index_auto_files WHERE kind IS NOT NULL GROUP BY kind;
                 INSERT INTO index_auto_counts(facet,label,n)
                     SELECT 'area',area,count(*) FROM index_auto_files WHERE area IS NOT NULL GROUP BY area;
                 INSERT INTO index_auto_counts(facet,label,n)
                     SELECT 'finding',category,count(*) FROM index_auto_findings GROUP BY category;
                 INSERT INTO index_auto_counts(facet,label,n)
                     SELECT facet,label,count(*) FROM index_auto_terms GROUP BY facet,label;",
            )
            .map_err(|error| db_error(&error))?;
        }
        restore_row_triggers(&tx, &triggers)?;
        tx.execute("DELETE FROM index_roots WHERE id=?1", [root_id])
            .map_err(|error| db_error(&error))?;
        // What is on screen about the files is counted again, also when little
        // or nothing went with the folder.
        tx.execute("UPDATE index_auto_state SET revision=revision+1", [])
            .map_err(|error| db_error(&error))?;
        tx.commit().map_err(|error| db_error(&error))?;
        let _ = db.execute_batch("PRAGMA optimize;");
        Ok(())
    }

    fn search(&self, query: &IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        self.search_language(query, sovra_core::knowledge_analysis::Language::English)
    }
    fn search_language(
        &self,
        query: &IndexQuery,
        language: sovra_core::knowledge_analysis::Language,
    ) -> Result<Vec<IndexPassage>, IndexError> {
        query.validate()?;
        // Literal phrases, never file- or model-provided SQL/FTS operators.
        let terms = sovra_core::file_index::lexical_match(&query.text);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut root_json = None;
        let single_root = if query.roots.len() == 1 {
            Some(query.roots[0].as_str())
        } else if !query.roots.is_empty() {
            root_json = Some(
                serde_json::to_string(&query.roots)
                    .map_err(|_| IndexError("Invalid folder filter.".into()))?,
            );
            None
        } else {
            None
        };
        let prefix = query
            .path_prefix
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(|p| {
                p.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
                    + "%"
            });
        let db = self.connect_pooled()?;
        // Identifiers, paths and explicitly quoted searches keep their literal tokens.
        // Trailing sentence punctuation (e.g. "Find running costs.") does not disable stemming.
        let literal = query_needs_literal(&query.text);
        let stemmed;
        let mut source = query.text.as_str();
        let (table, terms) = if literal {
            ("index_fts".to_owned(), terms)
        } else if language != sovra_core::knowledge_analysis::Language::English {
            if let Some(table) = self.language_table(&db, language)? {
                stemmed = language.stem_text(&query.text);
                source = &stemmed;
                (table, sovra_core::file_index::lexical_match(source))
            } else {
                // Still being prepared: exact words are found meanwhile.
                ("index_fts".into(), terms)
            }
        } else if query
            .text
            .chars()
            .any(|c| c.is_alphabetic() && !c.is_ascii())
        {
            ("index_fts".into(), terms)
        } else {
            ("index_word_forms".into(), terms)
        };
        let started = std::time::Instant::now();
        db.progress_handler(
            1000,
            Some(move || started.elapsed() > Duration::from_secs(5)),
        )
        .map_err(|error| db_error(&error))?;
        let mut sql = format!(
            "SELECT f.root_id,f.id,v.id,vc.ordinal,f.path,c.body,vc.start_line,vc.end_line,v.mime,v.note,v.observed,v.modified,v.digest FROM {table} CROSS JOIN index_chunks c ON c.rowid={table}.rowid CROSS JOIN index_version_chunks vc ON vc.chunk_id=c.id CROSS JOIN index_versions v ON v.id=vc.version_id CROSS JOIN index_files f ON f.id=v.file_id WHERE {table} MATCH ?1 AND f.available=1 AND f.current_version=v.id"
        );
        {
            use std::fmt::Write as _;
            let mut next_param = 3_usize;
            if single_root.is_some() {
                let _ = write!(sql, " AND f.root_id=?{next_param}");
                next_param += 1;
            } else if root_json.is_some() {
                let _ = write!(
                    sql,
                    " AND f.root_id IN (SELECT value FROM json_each(?{next_param}))"
                );
                next_param += 1;
            }
            if prefix.is_some() {
                let _ = write!(sql, " AND f.path LIKE ?{next_param} ESCAPE '\\'");
            }
            let _ = write!(
                sql,
                " ORDER BY bm25({table}),f.root_id,f.path,vc.ordinal LIMIT ?2"
            );
        }
        let mut stmt = db.prepare_cached(&sql).map_err(|error| db_error(&error))?;
        let limit = i64::try_from(query.limit).expect("validated result limit fits i64");
        let mut run = |terms: &str| {
            let mut args: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(4);
            args.push(&terms);
            args.push(&limit);
            if let Some(root) = &single_root {
                args.push(root);
            } else if let Some(json) = &root_json {
                args.push(json);
            }
            if let Some(prefix) = &prefix {
                args.push(prefix);
            }
            stmt.query_map(rusqlite::params_from_iter(args), passage)
                .map_err(|error| db_error(&error))?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|error| db_error(&error))
        };
        let found = run(&terms)?;
        // A helper often searches with a phrase such as "Sam's weight changes
        // and latest reading"; requiring every word then finds nothing. Fall back
        // to any distinctive word, still ranked so passages matching more come first.
        match sovra_core::file_index::lexical_any(source) {
            Some(any) if found.is_empty() && any != terms => run(&any),
            _ => Ok(found),
        }
    }

    fn read_distinct(&self, references: &[PassageRef]) -> Result<Vec<IndexPassage>, IndexError> {
        let db = self.connect_pooled()?;
        let sql = format!(
            "{PASSAGES} WHERE f.root_id=?1 AND f.id=?2 AND v.id=?3 AND vc.ordinal=?4 AND f.available=1 AND f.current_version=v.id"
        );
        let mut statement = db.prepare_cached(&sql).map_err(|error| db_error(&error))?;
        let mut seen = std::collections::BTreeSet::new();
        let mut passages = Vec::new();
        for reference in references {
            let found = statement
                .query_row(
                    params![
                        reference.root_id,
                        reference.file_id,
                        reference.version_id,
                        reference.ordinal
                    ],
                    |row| Ok((passage(row)?, row.get::<_, String>(12)?)),
                )
                .optional()
                .map_err(|error| db_error(&error))?;
            if let Some((passage, digest)) = found {
                // Two different extraction budgets may cut the same file into
                // different passages. Keep those distinct, with current grants.
                if seen.insert((
                    digest,
                    passage.start_line,
                    passage.end_line,
                    sovra_core::file_index::passage_wording(&passage.text).to_owned(),
                )) {
                    passages.push(passage);
                }
            }
        }
        Ok(passages)
    }

    /// One connection and one compiled statement for the whole list, instead of
    /// opening the database once per passage.
    fn read_many(&self, references: &[PassageRef]) -> Vec<Result<IndexPassage, IndexError>> {
        let gone = || {
            IndexError(
                "The file has changed since, or its folder was removed. Search again.".into(),
            )
        };
        let sql = format!(
            "{PASSAGES} WHERE f.root_id=?1 AND f.id=?2 AND v.id=?3 AND vc.ordinal=?4 AND f.available=1 AND f.current_version=v.id"
        );
        let db = match self.connect_pooled() {
            Ok(db) => db,
            Err(error) => return references.iter().map(|_| Err(error.clone())).collect(),
        };
        let mut statement = match db.prepare_cached(&sql) {
            Ok(statement) => statement,
            Err(error) => return references.iter().map(|_| Err(db_error(&error))).collect(),
        };
        references
            .iter()
            .map(|reference| {
                statement
                    .query_row(
                        params![
                            reference.root_id,
                            reference.file_id,
                            reference.version_id,
                            reference.ordinal
                        ],
                        passage,
                    )
                    .optional()
                    .map_err(|error| db_error(&error))?
                    .ok_or_else(gone)
            })
            .collect()
    }

    fn read(&self, reference: &PassageRef) -> Result<IndexPassage, IndexError> {
        let db = self.connect_pooled()?;
        let sql = format!(
            "{PASSAGES} WHERE f.root_id=?1 AND f.id=?2 AND v.id=?3 AND vc.ordinal=?4 AND f.available=1 AND f.current_version=v.id"
        );
        let mut statement = db.prepare_cached(&sql).map_err(|error| db_error(&error))?;
        statement
            .query_row(
                params![
                    reference.root_id,
                    reference.file_id,
                    reference.version_id,
                    reference.ordinal
                ],
                passage,
            )
            .optional()
            .map_err(|error| db_error(&error))?
            .ok_or_else(|| {
                IndexError(
                    "The file has changed since, or its folder was removed. Search again.".into(),
                )
            })
    }
}

const PASSAGES: &str = "SELECT f.root_id,f.id,v.id,vc.ordinal,f.path,c.body,vc.start_line,vc.end_line,v.mime,v.note,v.observed,v.modified,v.digest FROM index_files f JOIN index_versions v ON v.file_id=f.id JOIN index_version_chunks vc ON vc.version_id=v.id JOIN index_chunks c ON c.id=vc.chunk_id";

fn passage(row: &rusqlite::Row<'_>) -> rusqlite::Result<IndexPassage> {
    Ok(IndexPassage {
        reference: PassageRef {
            root_id: row.get(0)?,
            file_id: row.get(1)?,
            version_id: row.get(2)?,
            ordinal: row.get(3)?,
        },
        path: row.get(4)?,
        text: row.get(5)?,
        start_line: row.get(6)?,
        end_line: row.get(7)?,
        mime_type: row.get(8)?,
        note: row.get(9)?,
        observed_at: u64::try_from(row.get::<_, i64>(10)?).unwrap_or_default(),
        modified_at: row
            .get::<_, Option<i64>>(11)?
            .and_then(|v| u64::try_from(v).ok()),
    })
}

fn get_root(db: &Connection, id: &str) -> Result<IndexedRoot, IndexError> {
    let value = db
        .query_row("SELECT details FROM index_roots WHERE id=?1", [id], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(|error| db_error(&error))?
        .ok_or_else(|| IndexError("Sovra no longer uses this folder. Add it again.".into()))?;
    decode(&value)
}

/// Saves everything but the training mark, which only [`set_train_mark`]
/// writes: a scan holds its copy of the folder for minutes, and saving that
/// copy must not undo a mark changed meanwhile.
fn save_root(db: &Connection, root: &IndexedRoot) -> Result<(), IndexError> {
    db.execute(
        "UPDATE index_roots SET details=json_set(?2,'$.train_ok',json(CASE WHEN json_extract(details,'$.train_ok') THEN 'true' ELSE 'false' END)) WHERE id=?1",
        params![root.id, encode(root)?],
    )
    .map_err(|error| db_error(&error))?;
    Ok(())
}

fn set_train_mark(db: &Connection, id: &str, enabled: bool) -> Result<(), IndexError> {
    let changed = db
        .execute(
            "UPDATE index_roots SET details=json_set(details,'$.train_ok',json(?2)) WHERE id=?1",
            params![id, if enabled { "true" } else { "false" }],
        )
        .map_err(|error| db_error(&error))?;
    if changed == 0 {
        return Err(IndexError(
            "Sovra no longer uses this folder. Add it again.".into(),
        ));
    }
    Ok(())
}

/// Current text of a folder's files in path order, one string per file, with
/// the search headers taken off. Consecutive chunks may carry a small overlap
/// between boundaries, which is stripped here so each file comes back intact.
fn training_text(
    db: &Connection,
    root_id: &str,
    max_bytes: usize,
) -> Result<Vec<String>, IndexError> {
    let mut statement = db
        .prepare(
            "SELECT f.id,c.body,vc.start_line,vc.end_line FROM index_files f JOIN index_version_chunks vc ON vc.version_id=f.current_version JOIN index_chunks c ON c.id=vc.chunk_id WHERE f.root_id=?1 AND f.available=1 ORDER BY f.path,vc.ordinal",
        )
        .map_err(|error| db_error(&error))?;
    let mut rows = statement
        .query([root_id])
        .map_err(|error| db_error(&error))?;
    let mut files: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    let mut prev_end_line: Option<u32> = None;
    let mut total = 0usize;
    while total < max_bytes
        && let Some(row) = rows.next().map_err(|error| db_error(&error))?
    {
        let file: String = row.get(0).map_err(|error| db_error(&error))?;
        let body: String = row.get(1).map_err(|error| db_error(&error))?;
        let start_line: u32 = row.get(2).map_err(|error| db_error(&error))?;
        let end_line: u32 = row.get(3).map_err(|error| db_error(&error))?;
        let mut wording = sovra_core::file_index::passage_wording(&body);
        if current.as_deref() != Some(file.as_str()) {
            current = Some(file);
            files.push(String::new());
        } else if let Some(prev_end) = prev_end_line
            && let Some(text) = files.last()
        {
            let matched = overlap_prefix_len(text, prev_end, wording, start_line);
            wording = &wording[matched..];
        }
        prev_end_line = Some(end_line);
        let wording = &wording[..wording.floor_char_boundary(max_bytes - total)];
        total += wording.len();
        if let Some(text) = files.last_mut() {
            text.push_str(wording);
        }
    }
    files.retain(|text| !text.trim().is_empty());
    Ok(files)
}

fn training_size(db: &Connection, root_id: &str) -> Result<u64, IndexError> {
    db.query_row(
        "SELECT COALESCE(SUM(length(CAST(c.body AS BLOB))),0) FROM index_files f JOIN index_version_chunks vc ON vc.version_id=f.current_version JOIN index_chunks c ON c.id=vc.chunk_id WHERE f.root_id=?1 AND f.available=1",
        [root_id],
        |row| row.get::<_, i64>(0),
    )
    .map(|bytes| u64::try_from(bytes).unwrap_or_default())
    .map_err(|error| db_error(&error))
}

fn encode(root: &IndexedRoot) -> Result<String, IndexError> {
    serde_json::to_string(root)
        .map_err(|_| IndexError("How far the folder was read could not be saved.".into()))
}

fn decode(value: &str) -> Result<IndexedRoot, IndexError> {
    serde_json::from_str(value).map_err(|_| {
        IndexError("What was saved about this folder cannot be used. Stop using it here, then add it again.".into())
    })
}

fn digest(bytes: &[u8]) -> String {
    {
        use std::fmt::Write as _;
        let mut encoded = String::with_capacity(64);
        for byte in Sha256::digest(bytes) {
            let _ = write!(encoded, "{byte:02x}");
        }
        encoded
    }
}

/// Returns the byte length of the overlapping prefix between consecutive chunks when
/// `next_start_line <= prev_end_line`, bounded by `scan::CHUNK_OVERLAP_BYTES`.
pub(super) fn overlap_prefix_len(
    prev: &str,
    prev_end_line: u32,
    next: &str,
    next_start_line: u32,
) -> usize {
    if next_start_line > prev_end_line {
        return 0;
    }
    let max_ov = scan::CHUNK_OVERLAP_BYTES.min(prev.len()).min(next.len());
    for len in (1..=max_ov).rev() {
        if next.is_char_boundary(len)
            && prev.is_char_boundary(prev.len() - len)
            && prev.ends_with(&next[..len])
        {
            return len;
        }
    }
    0
}

/// Returns `true` when a search query contains identifiers, paths, numbers, or quotes
/// that should bypass Porter stemming. Trailing sentence punctuation is ignored so
/// natural sentences like `"Find running costs."` still benefit from stemming.
pub(super) fn query_needs_literal(text: &str) -> bool {
    text.split_whitespace().any(|token| {
        let token = token.trim_end_matches(['.', ',', ';', '!', '?']);
        token
            .chars()
            .any(|c| c.is_numeric() || matches!(c, '-' | '_' | '/' | '.' | '"' | ':' | '\\'))
    })
}

/// Suspend all row-level triggers on files, chunks, derived auto tables, and stem tables
/// so bulk folder removal doesn't pay per-row FTS and count maintenance.
/// Grant-level triggers on `index_roots` stay active.
fn suspend_row_triggers(tx: &rusqlite::Transaction<'_>) -> Result<Vec<String>, IndexError> {
    let mut statement = tx
        .prepare(
            "SELECT name, sql FROM sqlite_master
             WHERE type='trigger'
               AND sql IS NOT NULL
               AND (
                   tbl_name IN ('index_files', 'index_chunks', 'index_auto_files', 'index_auto_findings', 'index_auto_terms')
                   OR tbl_name GLOB 'index_stems_*'
               )
             ORDER BY name",
        )
        .map_err(|error| db_error(&error))?;
    let rows: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|error| db_error(&error))?
        .collect::<rusqlite::Result<_>>()
        .map_err(|error| db_error(&error))?;
    let mut saved = Vec::with_capacity(rows.len());
    for (name, sql) in rows {
        let quoted = name.replace('"', "\"\"");
        tx.execute(&format!("DROP TRIGGER \"{quoted}\""), [])
            .map_err(|error| db_error(&error))?;
        saved.push(sql);
    }
    Ok(saved)
}

fn restore_row_triggers(
    tx: &rusqlite::Transaction<'_>,
    triggers: &[String],
) -> Result<(), IndexError> {
    for sql in triggers {
        tx.execute(sql, []).map_err(|error| db_error(&error))?;
    }
    Ok(())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn io_error(error: &std::io::Error) -> IndexError {
    IndexError(format!(
        "A file could not be opened ({}). Check that Sovra may read it and that the disk has room, then read the folder again.",
        error.kind()
    ))
}
const DB_ERROR: &str = "What Sovra read could not be saved: ";

/// Starts a transaction that will write, waiting for its turn. One that reads
/// first and writes later is refused at once, without waiting, when another
/// connection wrote in between.
fn writing(db: &mut Connection) -> Result<rusqlite::Transaction<'_>, IndexError> {
    db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| db_error(&error))
}

fn db_error(error: &rusqlite::Error) -> IndexError {
    IndexError(format!(
        "{DB_ERROR}{error}. Check that the disk has room, then try again."
    ))
}

/// Whether an error came from the database (busy, full, damaged) and not from the
/// content being worked on.
fn is_db_error(error: &IndexError) -> bool {
    error.0.starts_with(DB_ERROR)
}
