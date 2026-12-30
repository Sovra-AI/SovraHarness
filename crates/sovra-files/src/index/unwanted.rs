//! Deletes files that should never have been stored, for good.
//!
//! Sovra once read the kernel's own folders on its way through `/`. The environment of
//! a running program can hold passwords, so hiding those rows is not enough: they are
//! deleted, and their space in the database and in the search indexes is overwritten.
//!
//! The work runs in the background in short transactions. Scans and searches go on
//! meanwhile, and after a restart it carries on where it stopped. Only what a person
//! saved from such a file stays: accepted knowledge, paid summaries and saved answers.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension as _, params};
use sovra_core::file_index::IndexError;

use super::{BatchWrites as _, db_error, graph, matching, mounts, writing};

/// The most one transaction deletes, so that nobody waits long for the database.
const FILES: usize = 64;
const RECORDS: usize = 256;

/// The two search indexes that keep their own copy of every word.
const WORDS: &[&str] = &["index_fts", "index_word_forms"];
/// About how many pages of a search index one step writes again.
const PAGES: i64 = 500;

/// Queues what an earlier version stored from the kernel's folders.
pub(super) fn find_kernel_files(db: &Connection) -> Result<(), IndexError> {
    let mut statement = db
        .prepare("SELECT id,path FROM index_roots")
        .map_err(|e| db_error(&e))?;
    let roots = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| db_error(&e))?;
    for root in roots {
        let (id, listed) = root.map_err(|e| db_error(&e))?;
        for folder in mounts::kernel_folders_in(Path::new(&listed)) {
            queue(db, &id, &folder)?;
        }
    }
    Ok(())
}

/// Marks a folder, given relative to its listed folder, when files are stored from it.
pub(super) fn queue(db: &Connection, root_id: &str, path: &str) -> Result<(), IndexError> {
    if first_in(db, root_id, path)?.is_some() {
        db.execute(
            "INSERT INTO index_unwanted(root_id,path) VALUES(?1,?2)
             ON CONFLICT DO UPDATE SET finished=0",
            [root_id, path],
        )
        .map_err(|e| db_error(&e))?;
    }
    Ok(())
}

/// Every place of a listed folder that files were or are being deleted from.
pub(super) fn places(db: &Connection, root_id: &str) -> Result<Vec<String>, IndexError> {
    db.prepare("SELECT path FROM index_unwanted WHERE root_id=?1")
        .and_then(|mut statement| {
            statement
                .query_map([root_id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(|e| db_error(&e))
}

/// Deletes one small part. Returns whether there may be more to do.
pub(super) fn step(db: &mut Connection) -> Result<bool, IndexError> {
    let place: Option<(String, String)> = db
        .query_row(
            "SELECT root_id,path FROM index_unwanted WHERE finished=0 LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| db_error(&e))?;
    // Zeroes what is freed. The setting belongs to this connection only.
    db.pragma_update(None, "secure_delete", true)
        .map_err(|e| db_error(&e))?;
    let Some((root_id, path)) = place else {
        return forget_words(db);
    };
    let tx = writing(db)?;
    let mut budget = RECORDS;
    let mut empty = false;
    for _ in 0..FILES {
        let Some(id) = first_in(&tx, &root_id, &path)? else {
            empty = true;
            break;
        };
        if !delete(&tx, &id, &mut budget)? {
            break;
        }
    }
    graph::forget::withdraw_unsupported(&tx)?;
    if empty {
        tx.execute(
            "UPDATE index_unwanted SET finished=1 WHERE root_id=?1 AND path=?2",
            [&root_id, &path],
        )
        .map_err(|e| db_error(&e))?;
        for name in WORDS {
            tx.execute(
                "INSERT INTO index_unwanted_words(name) VALUES(?1) ON CONFLICT DO UPDATE SET begun=0",
                [name],
            )
            .map_err(|e| db_error(&e))?;
        }
    }
    tx.commit().map_err(|e| db_error(&e))?;
    Ok(true)
}

/// Writes a part of a search index again without the words of deleted files. Until
/// then a deleted word is only marked as gone. Taking the words out of the index with
/// each passage was tried too: 11 ms for one passage, where this way needs half a
/// millisecond in all.
fn forget_words(db: &mut Connection) -> Result<bool, IndexError> {
    let next: Option<(String, bool)> = db
        .query_row(
            "SELECT name,begun FROM index_unwanted_words LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| db_error(&e))?;
    let Some((name, begun)) = next else {
        return Ok(false);
    };
    let tx = writing(db)?;
    let before = tx.total_changes();
    // A negative number starts to merge the whole index into one part, and a positive
    // one carries on (https://www.sqlite.org/fts5.html#the_merge_command).
    tx.execute(
        &format!("INSERT INTO {name}({name},rank) VALUES('merge',?1)"),
        [if begun { PAGES } else { -PAGES }],
    )
    .map_err(|e| db_error(&e))?;
    // The command itself counts as one change; anything beyond it was work.
    let finished = tx.total_changes() - before < 2;
    let mut last = false;
    if finished {
        tx.execute("DELETE FROM index_unwanted_words WHERE name=?1", [&name])
            .map_err(|e| db_error(&e))?;
        last = !tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM index_unwanted_words)",
                [],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|e| db_error(&e))?;
        if last {
            // The word stems of other languages are a helper table of their own. It
            // goes, and the next search in that language prepares it again.
            matching::forget_languages(&tx).map_err(|e| db_error(&e))?;
        }
    } else if !begun {
        tx.execute(
            "UPDATE index_unwanted_words SET begun=1 WHERE name=?1",
            [&name],
        )
        .map_err(|e| db_error(&e))?;
    }
    tx.commit().map_err(|e| db_error(&e))?;
    if last {
        // The log still holds copies of the old pages. Best effort: a reader at work
        // keeps it, and then the log is reused and overwritten later.
        let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
    Ok(true)
}

/// The first stored file inside a folder. An empty path is the whole listed folder.
fn first_in(db: &Connection, root_id: &str, path: &str) -> Result<Option<String>, IndexError> {
    let inside = if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    };
    let first: Option<(String, String)> = db
        .prepare_cached(
            "SELECT id,path FROM index_files WHERE root_id=?1 AND path>=?2 ORDER BY path LIMIT 1",
        )
        .and_then(|mut statement| {
            statement
                .query_row([root_id, &inside], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()
        })
        .map_err(|e| db_error(&e))?;
    Ok(first.and_then(|(id, found)| found.starts_with(&inside).then_some(id)))
}

/// Deletes a file with its versions, text and automatic knowledge, spending at most
/// `budget` records. Returns whether the file is gone.
fn delete(db: &Connection, id: &str, budget: &mut usize) -> Result<bool, IndexError> {
    // A large file takes several steps; it leaves search and analysis at the first.
    db.execute_cached(
        "UPDATE index_files SET available=0 WHERE id=?1 AND available=1",
        [id],
    )
    .map_err(|e| db_error(&e))?;
    if !graph::forget::claims(db, id, budget)? {
        return Ok(false);
    }
    let passages = db
        .prepare_cached(
            "SELECT vc.version_id,vc.ordinal,vc.chunk_id FROM index_versions v
             JOIN index_version_chunks vc ON vc.version_id=v.id WHERE v.file_id=?1 LIMIT ?2",
        )
        .and_then(|mut statement| {
            statement
                .query_map(
                    params![id, i64::try_from(*budget).unwrap_or(i64::MAX)],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| db_error(&e))?;
    for (version, ordinal, chunk) in &passages {
        db.execute_cached(
            "DELETE FROM index_version_chunks WHERE version_id=?1 AND ordinal=?2",
            params![version, ordinal],
        )
        .map_err(|e| db_error(&e))?;
        db.execute_cached(
            "DELETE FROM index_chunks WHERE id=?1
             AND NOT EXISTS(SELECT 1 FROM index_version_chunks WHERE chunk_id=?1)",
            [chunk],
        )
        .map_err(|e| db_error(&e))?;
    }
    *budget -= passages.len();
    if *budget == 0 {
        return Ok(false);
    }
    graph::forget::quotations(db, id)?;
    db.execute_cached("DELETE FROM index_files WHERE id=?1", [id])
        .map_err(|e| db_error(&e))?;
    Ok(true)
}
