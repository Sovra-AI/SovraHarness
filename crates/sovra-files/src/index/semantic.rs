//! Derived vectors are scoped to a revocable destination and current source chunks.
//!
//! How much of a folder has vectors is counted once after its files changed and kept up
//! with every saved batch. Both that count and the look for passages without a vector go
//! through a large folder in short parts, and neither starts while nothing changed.

use std::collections::{BTreeMap, BinaryHeap};
use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use super::{BatchWrites as _, LocalFileIndex, PASSAGES, db_error, get_root, passage, writing};
use rusqlite::{Connection, OptionalExtension as _, params};
use sovra_core::file_index::{
    IndexError, IndexPassage, IndexQuery,
    semantic::{
        EMBEDDING_BATCH, EmbeddingInput, EmbeddingVector, FolderSearchHelper, PendingCursor,
        SemanticIndex, SemanticSetting, SemanticStatus, dot_le_blob_normalized,
    },
};

const MAX_VECTORS: i64 = 20_000;
/// How long one part of a count or of a look may take.
const PART: Duration = Duration::from_millis(200);
/// Going through a folder that took this long is not repeated at once when its files
/// change again: it then rests for [`REST`] times as long, about 5% of one processor.
const LONG: Duration = Duration::from_secs(1);
const REST: u32 = 20;
/// Files counted, and vectors checked, before the time is looked at again.
const COUNTED_FILES: i64 = 100;
const CHECKED_VECTORS: i64 = 1_000;

/// Where the work on each setting stands. Lost when Sovra closes, which costs one more
/// look through the folder; the results are saved.
#[derive(Debug)]
pub(super) struct Progress {
    works: Mutex<BTreeMap<u64, Work>>,
    pub(super) part: Duration,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            works: Mutex::default(),
            part: PART,
        }
    }
}

#[derive(Debug, Default)]
struct Work {
    count: Option<Count>,
    count_again: Option<Instant>,
    look: Option<Look>,
    look_again: Option<Instant>,
    /// Folder `change` counter for which `drop_left_over` already finished.
    cleaned_change: Option<i64>,
    /// Cached resume cursor when a caller repeatedly calls `pending(setting)` (`after = None`)
    /// while the folder's `change` counter has not moved. The `bool` is `true` once a
    /// wrap-around verification pass from the beginning is already in progress.
    next_pending: Option<(i64, PendingCursor, bool)>,
}

/// A count of a folder's passages that has reached the file at `path`.
#[derive(Debug)]
struct Count {
    /// Which state of the folder it began with.
    change: i64,
    path: String,
    total: i64,
    embedded: i64,
    spent: Duration,
}

/// A look for passages without a vector that began at the first file.
#[derive(Debug)]
struct Look {
    change: i64,
    /// Vectors after this passage are still to be checked for having left the folder.
    unchecked: Option<String>,
    found: bool,
    spent: Duration,
}

/// When a walk through the folder that took this long may be repeated.
fn rest(spent: Duration) -> Option<Instant> {
    (spent >= LONG).then(|| Instant::now() + spent * REST)
}

fn resting(until: Option<Instant>) -> bool {
    until.is_some_and(|until| Instant::now() < until)
}

/// The number of times a folder's current files changed.
fn changes(db: &Connection, root_id: &str) -> Result<i64, IndexError> {
    db.query_row(
        "SELECT coalesce((SELECT n FROM index_semantic_changes WHERE root_id=?1),0)",
        [root_id],
        |row| row.get(0),
    )
    .map_err(|e| db_error(&e))
}

/// What is saved about a setting: passages, passages with a vector, and the states of
/// the folder in which they were counted and in which none was without a vector.
#[derive(Default)]
struct Saved {
    total: i64,
    embedded: i64,
    counted: Option<i64>,
    settled: Option<i64>,
}

fn saved(db: &Connection, setting: i64) -> Result<Saved, IndexError> {
    db.query_row(
        "SELECT total,embedded,counted,settled FROM index_semantic_counts WHERE setting_id=?1",
        [setting],
        |row| {
            Ok(Saved {
                total: row.get(0)?,
                embedded: row.get(1)?,
                counted: row.get(2)?,
                settled: row.get(3)?,
            })
        },
    )
    .optional()
    .map(Option::unwrap_or_default)
    .map_err(|e| db_error(&e))
}

fn bounded(db: &mut Connection) -> Result<(), IndexError> {
    let started = Instant::now();
    db.progress_handler(
        1000,
        Some(move || started.elapsed() > Duration::from_secs(5)),
    )
    .map_err(|e| db_error(&e))
}

struct RankedHit {
    digest: String,
    score: f64,
    file: String,
    version: String,
    ordinal: u32,
}

/// Best score first; equal scores in file and passage order, so results never
/// depend on the order rows were read in.
fn ranked_order(
    a_score: f64,
    a_file: &str,
    a_ordinal: u32,
    b_score: f64,
    b_file: &str,
    b_ordinal: u32,
) -> std::cmp::Ordering {
    b_score
        .total_cmp(&a_score)
        .then_with(|| (a_file, a_ordinal).cmp(&(b_file, b_ordinal)))
}

fn replace_hit(
    slot: &mut RankedHit,
    digest: &str,
    score: f64,
    file: &str,
    version: &str,
    ordinal: u32,
) {
    slot.digest.clear();
    slot.digest.push_str(digest);
    slot.score = score;
    slot.file.clear();
    slot.file.push_str(file);
    slot.version.clear();
    slot.version.push_str(version);
    slot.ordinal = ordinal;
}

fn bubble_left(top: &mut [RankedHit], mut idx: usize) {
    while idx > 0
        && ranked_order(
            top[idx].score,
            &top[idx].file,
            top[idx].ordinal,
            top[idx - 1].score,
            &top[idx - 1].file,
            top[idx - 1].ordinal,
        ) == std::cmp::Ordering::Less
    {
        top.swap(idx, idx - 1);
        idx -= 1;
    }
}

/// Puts a passage where it belongs among the best ones, one for each file digest so a
/// long document cannot crowd out every other match.
fn offer(
    top: &mut Vec<RankedHit>,
    limit: usize,
    score: f64,
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<()> {
    let file = row.get_ref(0)?.as_str()?;
    let version = row.get_ref(1)?.as_str()?;
    let ordinal: u32 = row.get(2)?;
    let digest = row.get_ref(3)?.as_str()?;
    let better_than = |hit: &RankedHit| {
        ranked_order(score, file, ordinal, hit.score, &hit.file, hit.ordinal)
            == std::cmp::Ordering::Less
    };
    let place = if let Some(same) = top.iter().position(|hit| hit.digest == digest) {
        if !better_than(&top[same]) {
            return Ok(());
        }
        same
    } else if top.len() < limit {
        top.push(RankedHit {
            digest: String::new(),
            score,
            file: String::new(),
            version: String::new(),
            ordinal,
        });
        top.len() - 1
    } else {
        if !better_than(&top[limit - 1]) {
            return Ok(());
        }
        limit - 1
    };
    replace_hit(&mut top[place], digest, score, file, version, ordinal);
    bubble_left(top, place);
    Ok(())
}

/// How alike a saved vector is to the question, and the row it is in.
struct Alike {
    score: f64,
    row: i64,
}

impl Ord for Alike {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.score.total_cmp(&other.score)).then_with(|| self.row.cmp(&other.row))
    }
}

impl PartialOrd for Alike {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Alike {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Alike {}

/// How alike the question and the vector in this column are.
fn likeness(question: &[f32], row: &rusqlite::Row<'_>, column: usize) -> Result<f64, IndexError> {
    let vector = row
        .get_ref(column)
        .and_then(|value| Ok(value.as_blob()?))
        .map_err(|e| db_error(&e))?;
    dot_le_blob_normalized(question, vector)
        .map(f64::from)
        .ok_or_else(|| {
            IndexError("An embedding is corrupt. Re-enable semantic search to rebuild it.".into())
        })
}

/// Compares the question with every saved vector of a setting. Only the vectors are read:
/// whose they are is looked up for the best ones.
fn compared(
    db: &Connection,
    setting: i64,
    question: &[f32],
    floor: f64,
    in_time: impl Fn(usize) -> Result<(), IndexError>,
) -> Result<BinaryHeap<Alike>, IndexError> {
    let mut statement = db
        .prepare_cached("SELECT rowid,vector FROM index_embeddings WHERE setting_id=?1")
        .map_err(|e| db_error(&e))?;
    let mut rows = statement.query([setting]).map_err(|e| db_error(&e))?;
    let mut alike = Vec::new();
    let mut done = 0;
    while let Some(row) = rows.next().map_err(|e| db_error(&e))? {
        done += 1;
        in_time(done)?;
        let score = likeness(question, row, 1)?;
        if score >= floor {
            let row = row.get(0).map_err(|e| db_error(&e))?;
            alike.push(Alike { score, row });
        }
    }
    Ok(alike.into())
}

/// Where the passage of a saved vector stands now. Nowhere, when it left the folder and
/// its vector was not dropped yet.
const PLACES: &str = "SELECT f.id,f.current_version,vc.ordinal,v.digest FROM index_embeddings e CROSS JOIN index_version_chunks vc ON vc.chunk_id=e.chunk_id CROSS JOIN index_files f ON f.current_version=vc.version_id CROSS JOIN index_versions v ON v.id=f.current_version WHERE e.rowid=?1 AND f.root_id=?2 AND f.available=1";

/// The passages of the files from a path on, in the order of their paths, with their
/// vectors. The index on the paths leads right to the first one.
const BELOW: &str = "SELECT f.id,f.current_version,vc.ordinal,v.digest,f.path,e.vector FROM index_files f CROSS JOIN index_versions v ON v.id=f.current_version CROSS JOIN index_version_chunks vc ON vc.version_id=f.current_version CROSS JOIN index_embeddings e ON e.setting_id=?1 AND e.chunk_id=vc.chunk_id WHERE f.root_id=?2 AND f.available=1 AND f.path>=?3 ORDER BY f.path";

fn sql_id(id: u64) -> Result<i64, IndexError> {
    i64::try_from(id).map_err(|_| IndexError("Invalid semantic generation.".into()))
}

fn approved(db: &Connection, setting: &SemanticSetting) -> Result<(), IndexError> {
    let target: Option<String> = db
        .query_row(
            "SELECT target FROM index_semantic_settings WHERE id=?1 AND root_id=?2",
            params![sql_id(setting.id)?, setting.root_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| db_error(&e))?;
    if target
        .as_deref()
        .and_then(|s| serde_json::from_str::<FolderSearchHelper>(s).ok())
        .as_ref()
        != Some(&setting.target)
    {
        return Err(IndexError(
            "Semantic search permission changed. Search again after choosing a model.".into(),
        ));
    }
    Ok(())
}

/// The folder's current passages in file then passage order, after the place given, and
/// whether each has a vector. The order is the one the two indexes already hold
/// (`index_files(root_id,path)` and the passages of a version), so the rows are read as
/// they are needed and nothing is sorted or gathered first.
pub(super) const PENDING_AFTER: &str = "SELECT vc.chunk_id,f.path,vc.ordinal,EXISTS(SELECT 1 FROM index_embeddings e WHERE e.setting_id=?2 AND e.chunk_id=vc.chunk_id) FROM index_files f JOIN index_version_chunks vc ON vc.version_id=f.current_version WHERE f.root_id=?1 AND f.available=1 AND f.path>=?3 AND (f.path>?3 OR vc.ordinal>?4) ORDER BY f.path,vc.ordinal";

/// Whether a passage is still in one of the folder's current files.
const IN_FOLDER: &str = "EXISTS(SELECT 1 FROM index_version_chunks vc JOIN index_files f ON f.current_version=vc.version_id WHERE vc.chunk_id=e.chunk_id AND f.root_id=?1 AND f.available=1)";

/// Drops vectors of passages that left the folder. Returns whether all were checked.
fn drop_left_over(
    db: &mut Connection,
    setting: &SemanticSetting,
    look: &mut Look,
    deadline: Instant,
) -> Result<bool, IndexError> {
    let id = sql_id(setting.id)?;
    while let Some(after) = &look.unchecked {
        let checked: Vec<(String, bool)> = db
            .prepare_cached(&format!(
                "SELECT e.chunk_id,{IN_FOLDER} FROM index_embeddings e WHERE e.setting_id=?2 AND e.chunk_id>?3 ORDER BY e.chunk_id LIMIT ?4"
            ))
            .and_then(|mut statement| {
                statement
                    .query_map(params![setting.root_id, id, after, CHECKED_VECTORS], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?
                    .collect::<rusqlite::Result<_>>()
            })
            .map_err(|e| db_error(&e))?;
        if checked.iter().any(|(_, used)| !used) {
            let tx = writing(db)?;
            for (chunk, _) in checked.iter().filter(|(_, used)| !used) {
                tx.execute_cached(
                    &format!("DELETE FROM index_embeddings AS e WHERE e.setting_id=?2 AND e.chunk_id=?3 AND NOT {IN_FOLDER}"),
                    params![setting.root_id, id, chunk],
                )
                .map_err(|e| db_error(&e))?;
            }
            tx.commit().map_err(|e| db_error(&e))?;
        }
        let more = i64::try_from(checked.len()).is_ok_and(|n| n == CHECKED_VECTORS);
        look.unchecked = checked
            .into_iter()
            .last()
            .map(|(id, _)| id)
            .filter(|_| more);
        if more && Instant::now() > deadline {
            return Ok(false);
        }
    }
    Ok(true)
}

impl LocalFileIndex {
    /// Counts one part of a folder whose files changed since it was last counted.
    /// Returns whether there is more to count now.
    fn count_part(
        &self,
        db: &mut Connection,
        setting: &SemanticSetting,
    ) -> Result<bool, IndexError> {
        let mut works = match self.meaning.works.try_lock() {
            Ok(works) => works,
            Err(TryLockError::Poisoned(works)) => works.into_inner(),
            // Somebody else is at it.
            Err(TryLockError::WouldBlock) => return Ok(false),
        };
        let work = works.entry(setting.id).or_default();
        let id = sql_id(setting.id)?;
        let started = Instant::now();
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        approved(&tx, setting)?;
        let count = if let Some(count) = &mut work.count {
            count
        } else {
            let change = changes(&tx, &setting.root_id)?;
            if saved(&tx, id)?.counted == Some(change) || resting(work.count_again) {
                return Ok(false);
            }
            work.count.insert(Count {
                change,
                path: String::new(),
                total: 0,
                embedded: 0,
                spent: Duration::ZERO,
            })
        };
        loop {
            let (files, path, total, embedded): (i64, Option<String>, i64, i64) = tx
                .prepare_cached(
                    "SELECT count(*),max(path),coalesce(sum(total),0),coalesce(sum(embedded),0) FROM (
                        SELECT f.path,
                            (SELECT count(*) FROM index_version_chunks vc WHERE vc.version_id=f.current_version) AS total,
                            (SELECT count(*) FROM index_version_chunks vc JOIN index_embeddings e ON e.setting_id=?2 AND e.chunk_id=vc.chunk_id
                             WHERE vc.version_id=f.current_version) AS embedded
                        FROM index_files f WHERE f.root_id=?1 AND f.path>?3 AND f.available=1 ORDER BY f.path LIMIT ?4)",
                )
                .and_then(|mut statement| {
                    statement.query_row(
                        params![setting.root_id, id, count.path, COUNTED_FILES],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                })
                .map_err(|e| db_error(&e))?;
            count.total += total;
            count.embedded += embedded;
            if let Some(path) = path {
                count.path = path;
            }
            if files < COUNTED_FILES {
                break;
            }
            if started.elapsed() > self.meaning.part {
                count.spent += started.elapsed();
                return Ok(true);
            }
        }
        drop(tx);
        let tx = writing(db)?;
        tx.execute(
            "INSERT INTO index_semantic_counts(setting_id,total,embedded,counted)
             SELECT id,?2,?3,?4 FROM index_semantic_settings WHERE id=?1
             ON CONFLICT DO UPDATE SET total=excluded.total,embedded=excluded.embedded,counted=excluded.counted",
            params![id, count.total, count.embedded, count.change],
        )
        .map_err(|e| db_error(&e))?;
        tx.commit().map_err(|e| db_error(&e))?;
        work.count_again = rest(count.spent + started.elapsed());
        work.count = None;
        Ok(false)
    }
}

impl SemanticIndex for LocalFileIndex {
    fn initialize_built_in(&self, model: &str) -> Result<(), IndexError> {
        let mut db = self.connect_pooled()?;
        let json = serde_json::to_string(&FolderSearchHelper::BuiltIn {
            model: model.to_owned(),
        })
        .map_err(|_| IndexError("Invalid local search helper.".into()))?;
        // Asked again and again. Nothing to do must not cost a turn at writing.
        let needed: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM index_semantic_settings WHERE json_extract(target,'$.built_in') IS NOT NULL AND target<>?1)
                 OR EXISTS(SELECT 1 FROM index_roots WHERE id NOT IN (SELECT root_id FROM index_semantic_settings) AND id NOT IN (SELECT root_id FROM index_semantic_disabled))",
                [&json],
                |row| row.get(0),
            )
            .map_err(|e| db_error(&e))?;
        if !needed {
            return Ok(());
        }
        let tx = writing(&mut db)?;
        // Changing the model invalidates its vectors atomically. Service choices
        // and explicit off marks are never replaced by this default.
        tx.execute("DELETE FROM index_semantic_settings WHERE json_extract(target,'$.built_in') IS NOT NULL AND target<>?1", [&json]).map_err(|e| db_error(&e))?;
        tx.execute("INSERT INTO index_semantic_settings(root_id,target) SELECT id,?1 FROM index_roots WHERE id NOT IN (SELECT root_id FROM index_semantic_settings) AND id NOT IN (SELECT root_id FROM index_semantic_disabled)", [&json]).map_err(|e| db_error(&e))?;
        tx.commit().map_err(|e| db_error(&e))
    }

    fn settings(&self) -> Result<Vec<SemanticSetting>, IndexError> {
        let db = self.connect_pooled()?;
        let mut statement = db
            .prepare("SELECT id,root_id,target FROM index_semantic_settings ORDER BY id")
            .map_err(|e| db_error(&e))?;
        let rows = statement
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| db_error(&e))?;
        rows.map(|row| {
            let (id, root_id, json) = row.map_err(|e| db_error(&e))?;
            let id =
                u64::try_from(id).map_err(|_| IndexError("Invalid semantic generation.".into()))?;
            let target = serde_json::from_str(&json)
                .map_err(|_| IndexError("Saved embedding settings could not be read.".into()))?;
            Ok(SemanticSetting {
                id,
                root_id,
                target,
            })
        })
        .collect()
    }

    fn configure(
        &self,
        root_id: &str,
        target: Option<&FolderSearchHelper>,
    ) -> Result<(), IndexError> {
        let mut db = self.connect_pooled()?;
        let tx = writing(&mut db)?;
        get_root(&tx, root_id)?;
        let old_ids: Vec<u64> = tx
            .prepare_cached("SELECT id FROM index_semantic_settings WHERE root_id=?1")
            .and_then(|mut stmt| {
                stmt.query_map([root_id], |r| r.get::<_, i64>(0))?
                    .filter_map(|id| id.map(|v| u64::try_from(v).ok()).transpose())
                    .collect::<rusqlite::Result<_>>()
            })
            .map_err(|e| db_error(&e))?;
        tx.execute(
            "DELETE FROM index_semantic_settings WHERE root_id=?1",
            [root_id],
        )
        .map_err(|e| db_error(&e))?;
        tx.execute(
            "DELETE FROM index_semantic_disabled WHERE root_id=?1",
            [root_id],
        )
        .map_err(|e| db_error(&e))?;
        if target.is_none() {
            tx.execute(
                "INSERT INTO index_semantic_disabled(root_id) VALUES(?1)",
                [root_id],
            )
            .map_err(|e| db_error(&e))?;
        }
        if let Some(target) = target {
            let json = serde_json::to_string(target)
                .map_err(|_| IndexError("Invalid embedding destination.".into()))?;
            tx.execute(
                "INSERT INTO index_semantic_settings(root_id,target) VALUES(?1,?2)",
                params![root_id, json],
            )
            .map_err(|e| db_error(&e))?;
        }
        tx.commit().map_err(|e| db_error(&e))?;
        if !old_ids.is_empty() {
            let mut works = self
                .meaning
                .works
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for old_id in old_ids {
                works.remove(&old_id);
            }
        }
        Ok(())
    }

    fn status(&self, setting: &SemanticSetting) -> Result<SemanticStatus, IndexError> {
        let mut db = self.connect_pooled()?;
        bounded(&mut db)?;
        let unfinished = self.count_part(&mut db, setting)?;
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        approved(&tx, setting)?;
        let saved = saved(&tx, sql_id(setting.id)?)?;
        let (total, embedded) = if saved.counted.is_some() {
            (saved.total, saved.embedded.min(saved.total))
        } else {
            // Never counted to the end. One more than was seen, because a part must not
            // look like the whole folder.
            self.meaning
                .works
                .try_lock()
                .ok()
                .filter(|_| unfinished)
                .and_then(|works| {
                    let count = works.get(&setting.id)?.count.as_ref()?;
                    Some((count.total + 1, count.embedded))
                })
                .unwrap_or((1, 0))
        };
        Ok(SemanticStatus {
            setting: setting.clone(),
            total: u64::try_from(total).expect("SQL count is nonnegative"),
            embedded: u64::try_from(embedded).expect("SQL count is nonnegative"),
            message: None,
        })
    }

    fn recount(&self, setting: &SemanticSetting) -> Result<bool, IndexError> {
        let mut db = self.connect_pooled()?;
        bounded(&mut db)?;
        self.count_part(&mut db, setting)
    }

    fn pending(&self, setting: &SemanticSetting) -> Result<Vec<EmbeddingInput>, IndexError> {
        Ok(self.pending_after(setting, None)?.0)
    }

    fn pending_after(
        &self,
        setting: &SemanticSetting,
        after: Option<&PendingCursor>,
    ) -> Result<(Vec<EmbeddingInput>, Option<PendingCursor>), IndexError> {
        let started = Instant::now();
        let deadline = started + self.meaning.part;
        let id = sql_id(setting.id)?;
        let mut db = self.connect_pooled()?;
        bounded(&mut db)?;
        approved(&db, setting)?;
        let mut works = self
            .meaning
            .works
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let work = works.entry(setting.id).or_default();
        let current_change = if after.is_none() {
            let change = changes(&db, &setting.root_id)?;
            if saved(&db, id)?.settled == Some(change) || resting(work.look_again) {
                work.next_pending = None;
                return Ok((vec![], None));
            }
            if work.cleaned_change != Some(change) {
                work.next_pending = None;
                if work.look.as_ref().is_none_or(|look| look.change != change) {
                    work.look = Some(Look {
                        change,
                        unchecked: Some(String::new()),
                        found: false,
                        spent: Duration::ZERO,
                    });
                }
            } else if work.look.as_ref().is_none_or(|look| look.change != change) {
                work.look = Some(Look {
                    change,
                    unchecked: None,
                    found: false,
                    spent: Duration::ZERO,
                });
            }
            Some(change)
        } else {
            None
        };
        // Vectors of passages that left the folder go when a look starts from the
        // beginning, once per folder `change` state rather than once per batch.
        if let Some(look) = &mut work.look
            && look.unchecked.is_some()
        {
            if !drop_left_over(&mut db, setting, look, deadline)? {
                look.spent += started.elapsed();
                let beginning = PendingCursor {
                    path: String::new(),
                    ordinal: -1,
                };
                return Ok((vec![], Some(beginning)));
            }
            work.cleaned_change = Some(look.change);
        }
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        approved(&tx, setting)?;
        // Local preparation has no paid-service passage cap. Each batch and
        // query remains bounded; large folders can finish across many batches.
        let remaining = match &setting.target {
            FolderSearchHelper::BuiltIn { .. } => i64::MAX,
            FolderSearchHelper::Service(_) => {
                let count: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM index_embeddings WHERE setting_id=?1",
                        [id],
                        |r| r.get(0),
                    )
                    .map_err(|e| db_error(&e))?;
                MAX_VECTORS.saturating_sub(count)
            }
        };
        let limit = remaining.min(i64::try_from(EMBEDDING_BATCH).expect("batch fits i64"));
        let wanted = usize::try_from(limit.max(1)).expect("batch size fits usize");
        let cached = current_change.and_then(|change| {
            work.next_pending
                .as_ref()
                .filter(|(cached, _, _)| *cached == change)
                .map(|(_, cursor, full_pass)| (cursor.clone(), *full_pass))
        });
        let (cached_cursor, mut full_pass) = match cached {
            Some((cursor, full_pass)) => (Some(cursor), full_pass),
            None => (None, false),
        };
        let resumed = cached_cursor.is_some();
        let mut wrapped = false;
        let mut scan_from = after.cloned().or(cached_cursor);
        // The same passage can sit in several files; it is embedded once.
        let mut found: Vec<String> = Vec::with_capacity(wanted);
        let mut reached;
        loop {
            // No path sorts before the empty one and no passage is numbered below zero.
            let (path, ordinal) = scan_from
                .as_ref()
                .map_or(("", -1), |cursor| (cursor.path.as_str(), cursor.ordinal));
            let mut statement = tx.prepare_cached(PENDING_AFTER).map_err(|e| db_error(&e))?;
            let mut rows = statement
                .query(params![setting.root_id, id, path, ordinal])
                .map_err(|e| db_error(&e))?;
            let mut seen = 0_u32;
            reached = None;
            while found.len() < wanted {
                let Some(row) = rows.next().map_err(|e| db_error(&e))? else {
                    // Read to the end of the folder: the next look starts over.
                    reached = None;
                    break;
                };
                let place = |row: &rusqlite::Row<'_>| {
                    Ok(PendingCursor {
                        path: row.get(1)?,
                        ordinal: row.get(2)?,
                    })
                };
                seen += 1;
                if row.get(3).map_err(|e| db_error(&e))? {
                    // Most of a prepared folder. Its place only matters at the end.
                    if seen.is_multiple_of(64) && Instant::now() > deadline {
                        reached = Some(place(row).map_err(|e| db_error(&e))?);
                        break;
                    }
                    continue;
                }
                reached = Some(place(row).map_err(|e| db_error(&e))?);
                let chunk: String = row.get(0).map_err(|e| db_error(&e))?;
                if !found.contains(&chunk) {
                    found.push(chunk);
                }
            }
            drop(rows);
            drop(statement);
            // If resuming from a cached cursor reached the end without finding work,
            // wrap once from the beginning before concluding the folder is settled.
            if resumed && !full_pass && !wrapped && reached.is_none() && found.is_empty() {
                wrapped = true;
                full_pass = true;
                scan_from = None;
                continue;
            }
            break;
        }
        if limit == 0 && !found.is_empty() {
            return Err(IndexError("Semantic indexing reached 20,000 unique passages for this folder. Keyword search still covers its indexed text.".into()));
        }
        let inputs = found
            .into_iter()
            .map(|chunk_id| {
                let text = tx
                    .prepare_cached("SELECT body FROM index_chunks WHERE id=?1")
                    .and_then(|mut statement| statement.query_row([&chunk_id], |row| row.get(0)))
                    .map_err(|e| db_error(&e))?;
                Ok(EmbeddingInput { chunk_id, text })
            })
            .collect::<Result<Vec<_>, IndexError>>()?;
        drop(tx);
        if let Some(change) = current_change {
            work.next_pending = reached.clone().map(|cursor| (change, cursor, full_pass));
        } else if reached.is_none() {
            work.next_pending = None;
        }
        if let Some(look) = &mut work.look {
            look.found |= !inputs.is_empty();
            look.spent += started.elapsed();
        }
        let full_pass_done = reached.is_none() && (!resumed || full_pass);
        if full_pass_done && let Some(look) = work.look.take() {
            work.look_again = rest(look.spent);
            // Nothing to do until a file changes. A change since the look began has
            // moved the folder on, and then this says nothing.
            if !look.found || (full_pass && inputs.is_empty()) {
                writing(&mut db).and_then(|tx| {
                    tx.execute(
                        "INSERT INTO index_semantic_counts(setting_id,total,embedded,settled)
                             SELECT id,0,0,?2 FROM index_semantic_settings WHERE id=?1
                             ON CONFLICT DO UPDATE SET settled=excluded.settled",
                        [id, look.change],
                    )
                    .and_then(|_| tx.commit())
                    .map_err(|e| db_error(&e))
                })?;
            }
        }
        Ok((inputs, reached))
    }

    fn commit(
        &self,
        setting: &SemanticSetting,
        inputs: &[EmbeddingInput],
        vectors: &[EmbeddingVector],
    ) -> Result<(), IndexError> {
        if inputs.is_empty() || inputs.len() > EMBEDDING_BATCH || inputs.len() != vectors.len() {
            return Err(IndexError(
                "Embedding batch size does not match its source passages.".into(),
            ));
        }
        let mut works = self
            .meaning
            .works
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut db = self.connect_pooled()?;
        // The vectors may have been paid for, so wait longer for a scan that is saving.
        db.busy_timeout(Duration::from_secs(10))
            .map_err(|e| db_error(&e))?;
        bounded(&mut db)?;
        let id = sql_id(setting.id)?;
        let tx = writing(&mut db)?;
        approved(&tx, setting)?;
        let dimensions: Option<u16> = tx
            .prepare_cached("SELECT dimensions FROM index_semantic_settings WHERE id=?1")
            .and_then(|mut stmt| stmt.query_row([id], |r| r.get(0)))
            .map_err(|e| db_error(&e))?;
        let dimensions = dimensions.unwrap_or(
            u16::try_from(vectors[0].values().len()).expect("validated dimensions fit u16"),
        );
        if vectors
            .iter()
            .any(|v| v.values().len() != usize::from(dimensions))
        {
            return Err(IndexError("The embedding dimensions changed. Re-enable semantic search to rebuild this folder.".into()));
        }
        tx.execute_cached(
            "UPDATE index_semantic_settings SET dimensions=?2 WHERE id=?1",
            params![id, dimensions],
        )
        .map_err(|e| db_error(&e))?;
        let counting = works
            .get_mut(&setting.id)
            .and_then(|work| work.count.as_mut());
        let (mut embedded, mut behind) = (0, 0);
        {
            // Check the submitted chunk through the existing reverse indexes;
            // rebuilding the entire current-chunk set per vector is quadratic.
            // `c.id` is SHA-256(`c.body`), so matching on `c.id` alone avoids sending
            // multi-KiB chunk bodies back across the SQLite FFI boundary on every commit.
            let mut insert = tx.prepare_cached("INSERT OR IGNORE INTO index_embeddings(setting_id,chunk_id,vector) SELECT ?2,c.id,?4 FROM index_chunks c WHERE c.id=?3 AND EXISTS (SELECT 1 FROM index_version_chunks vc JOIN index_files f ON f.current_version=vc.version_id WHERE vc.chunk_id=c.id AND f.root_id=?1 AND f.available=1)").map_err(|e| db_error(&e))?;
            let mut bytes = Vec::with_capacity(usize::from(dimensions).saturating_mul(4));
            for (input, vector) in inputs.iter().zip(vectors) {
                bytes.clear();
                for &v in vector.values() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
                let added = insert
                    .execute(params![setting.root_id, id, input.chunk_id, &bytes])
                    .map_err(|e| db_error(&e))?;
                if added == 0 {
                    continue;
                }
                // Every place the passage stands in has its vector now. A count under
                // way comes to the files after its place by itself.
                if let Some(count) = counting.as_ref() {
                    let (places, passed): (i64, i64) = tx
                        .prepare_cached(
                            "SELECT count(*),coalesce(sum(f.path<=?3),0) FROM index_version_chunks vc JOIN index_files f ON f.current_version=vc.version_id
                             WHERE vc.chunk_id=?1 AND f.root_id=?2 AND f.available=1",
                        )
                        .and_then(|mut statement| {
                            statement.query_row(
                                params![input.chunk_id, setting.root_id, &count.path],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            )
                        })
                        .map_err(|e| db_error(&e))?;
                    embedded += places;
                    behind += passed;
                } else {
                    let places: i64 = tx
                        .prepare_cached(
                            "SELECT count(*) FROM index_version_chunks vc JOIN index_files f ON f.current_version=vc.version_id
                             WHERE vc.chunk_id=?1 AND f.root_id=?2 AND f.available=1",
                        )
                        .and_then(|mut statement| {
                            statement.query_row(
                                params![input.chunk_id, setting.root_id],
                                |row| row.get(0),
                            )
                        })
                        .map_err(|e| db_error(&e))?;
                    embedded += places;
                }
            }
        }
        tx.execute_cached(
            "UPDATE index_semantic_counts SET embedded=embedded+?2 WHERE setting_id=?1",
            params![id, embedded],
        )
        .map_err(|e| db_error(&e))?;
        tx.commit().map_err(|e| db_error(&e))?;
        if let Some(count) = counting {
            count.embedded += behind;
        }
        Ok(())
    }

    fn nearest(
        &self,
        setting: &SemanticSetting,
        query: &IndexQuery,
        vector: &EmbeddingVector,
    ) -> Result<Vec<IndexPassage>, IndexError> {
        query.validate()?;
        if query.limit == 0 {
            return Ok(vec![]);
        }
        if !query.roots.is_empty() && !query.roots.contains(&setting.root_id) {
            return Ok(vec![]);
        }
        let id = sql_id(setting.id)?;
        let mut db = self.connect_pooled()?;
        bounded(&mut db)?;
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        approved(&tx, setting)?;
        let prefix = query.path_prefix.as_deref().unwrap_or("");
        let started = Instant::now();
        let in_time = |done: usize| {
            if done.is_multiple_of(256) && started.elapsed() > Duration::from_secs(5) {
                return Err(IndexError(
                    "Searching by meaning took too long. Search in one folder only.".into(),
                ));
            }
            Ok(())
        };
        let floor = match setting.target {
            FolderSearchHelper::BuiltIn { .. } => sovra_core::BUILT_IN_SIMILARITY_FLOOR,
            FolderSearchHelper::Service(_) => f64::NEG_INFINITY,
        };
        // The best `limit` unique file digests, in ranked order.
        let limit = query.limit;
        let mut top = Vec::<RankedHit>::with_capacity(limit);
        if prefix.is_empty() {
            // Where a passage stands is looked up from the best one down, until no other
            // can get in: finding the file of every passage took most of the time.
            let mut alike = compared(&tx, id, vector.values(), floor, in_time)?;
            let mut places = tx.prepare_cached(PLACES).map_err(|e| db_error(&e))?;
            let mut looked_up = 0;
            while let Some(Alike { score, row }) = alike.pop() {
                // Equal scores are ranked by file and passage, so those are still looked up.
                let settled = top.len() == limit
                    && score.total_cmp(&top[limit - 1].score) == std::cmp::Ordering::Less;
                if settled
                    || top
                        .first()
                        .is_some_and(|best| !setting.target.admits(score, best.score))
                {
                    break;
                }
                looked_up += 1;
                in_time(looked_up)?;
                let mut rows = places
                    .query(params![row, setting.root_id])
                    .map_err(|e| db_error(&e))?;
                while let Some(row) = rows.next().map_err(|e| db_error(&e))? {
                    offer(&mut top, limit, score, row).map_err(|e| db_error(&e))?;
                }
            }
        } else {
            // A part of the folder: only its own files are looked at.
            let mut below = tx.prepare_cached(BELOW).map_err(|e| db_error(&e))?;
            let mut rows = below
                .query(params![id, setting.root_id, prefix])
                .map_err(|e| db_error(&e))?;
            let mut done = 0;
            while let Some(row) = rows.next().map_err(|e| db_error(&e))? {
                done += 1;
                in_time(done)?;
                let path = row.get_ref(4).and_then(|value| Ok(value.as_str()?));
                if !path.map_err(|e| db_error(&e))?.starts_with(prefix) {
                    break;
                }
                let score = likeness(vector.values(), row, 5)?;
                if score >= floor {
                    offer(&mut top, limit, score, row).map_err(|e| db_error(&e))?;
                }
            }
        }
        if let Some(best_score) = top.first().map(|hit| hit.score) {
            top.retain(|hit| setting.target.admits(hit.score, best_score));
        }
        let sql = format!(
            "{PASSAGES} WHERE f.root_id=?1 AND f.id=?2 AND v.id=?3 AND vc.ordinal=?4 AND f.available=1 AND f.current_version=v.id"
        );
        let mut fetch = tx.prepare_cached(&sql).map_err(|e| db_error(&e))?;
        top.into_iter()
            .map(|hit| {
                fetch
                    .query_row(
                        params![setting.root_id, hit.file, hit.version, hit.ordinal],
                        passage,
                    )
                    .map_err(|e| db_error(&e))
            })
            .collect()
    }
}
