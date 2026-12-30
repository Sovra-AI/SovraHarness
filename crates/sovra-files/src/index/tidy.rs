//! Brings rows saved by older versions into today's smaller form, a little at a time.
//!
//! A note of several hundred kilobytes used to be saved with each file, version, history
//! entry and scan notice. It is now short and saved with the version only. Automatic
//! claims held two copies of each passage they cite, and word forms were saved as if
//! they said something about a file. Going through a large index takes many short
//! transactions, and a restart carries on in between.
//!
//! What a removed folder leaves in the claims goes the same way.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension as _, params};
use sovra_core::{file_index::IndexError, knowledge_analysis::FindingKind};

use super::{BatchWrites as _, db_error, derived::json, graph, writing};
use crate::notes::{MAX_NOTE_BYTES, shortened};

/// Rows looked at, and long notes rewritten, by one step.
const LOOKED_AT: i64 = 20_000;
const REWRITTEN: usize = 32;
/// Records of claims, and findings, that one step deletes or rewrites.
const RECORDS: usize = 512;
const FINDINGS: i64 = 4_000;

/// The names these tasks are saved under.
const CLAIMS: &str = "claims";
const WORD_FORMS: &str = "word forms";

/// Where a long note is saved. Copies go first, while the version's own note can still
/// be compared with them.
struct Notes {
    task: &'static str,
    table: &'static str,
    column: &'static str,
    /// The version's note, which the copy may simply refer to.
    original: &'static str,
    /// What is saved in place of a copy.
    referred: Option<&'static str>,
    /// Rows that must keep their exact note.
    keep: &'static str,
}

const NOTES: &[Notes] = &[
    Notes {
        task: "notices",
        table: "index_scan_notices",
        column: "message",
        original: "(SELECT v.note FROM index_files f JOIN index_versions v ON v.id=f.current_version WHERE f.root_id=t.root_id AND f.path=t.path)",
        referred: Some(""),
        keep: "0",
    },
    Notes {
        task: "observations",
        table: "index_observations",
        column: "note",
        original: "(SELECT note FROM index_versions WHERE id=t.version_id)",
        referred: None,
        keep: "0",
    },
    Notes {
        task: "files",
        table: "index_files",
        column: "detail",
        original: "(SELECT note FROM index_versions WHERE id=t.current_version)",
        referred: None,
        keep: "0",
    },
    Notes {
        task: "versions",
        table: "index_versions",
        column: "note",
        original: "NULL",
        referred: None,
        // The note is part of what a paid summary was made from. Changing it would ask
        // for that summary to be made, and paid for, again.
        keep: "EXISTS(SELECT 1 FROM index_summary_sources WHERE version_id=t.id)",
    },
];

/// Does one small part. Returns whether there may be more to do.
pub(super) fn step(db: &mut Connection) -> Result<bool, IndexError> {
    let tasks: BTreeMap<String, i64> = db
        .prepare("SELECT task,position FROM index_tidy")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(|e| db_error(&e))?;
    if let Some(position) = tasks.get(CLAIMS) {
        claims(db, *position)?;
    } else if let Some(position) = tasks.get(WORD_FORMS) {
        word_forms(db, *position)?;
    } else if let Some((notes, position)) = NOTES
        .iter()
        .find_map(|notes| Some((notes, tasks.get(notes.task)?)))
    {
        shorten(db, notes, *position)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// Has the claims gone through again, after files they were read from were deleted.
pub(super) fn recheck_claims(db: &Connection) -> Result<(), IndexError> {
    db.execute(
        "INSERT INTO index_tidy VALUES(?1,0) ON CONFLICT DO UPDATE SET position=0",
        [CLAIMS],
    )
    .map(|_| ())
    .map_err(|e| db_error(&e))
}

/// Saves how far a task came, or that it is done.
fn reached(db: &Connection, task: &str, position: Option<i64>) -> Result<(), IndexError> {
    match position {
        Some(position) => db.execute(
            "UPDATE index_tidy SET position=?2 WHERE task=?1",
            params![task, position],
        ),
        None => db.execute("DELETE FROM index_tidy WHERE task=?1", [task]),
    }
    .map(|_| ())
    .map_err(|e| db_error(&e))
}

fn claims(db: &mut Connection, position: i64) -> Result<(), IndexError> {
    let tx = writing(db)?;
    let position = graph::forget::sweep(&tx, position, LOOKED_AT, RECORDS)?;
    reached(&tx, CLAIMS, position)?;
    tx.commit().map_err(|e| db_error(&e))
}

fn word_forms(db: &mut Connection, position: i64) -> Result<(), IndexError> {
    let category = json(&FindingKind::Morphology)?;
    let tx = writing(db)?;
    let end: Option<i64> = tx
        .query_row(
            "SELECT max(id) FROM (SELECT id FROM index_auto_findings WHERE category=?1 AND id>?2 ORDER BY id LIMIT ?3)",
            params![category, position, FINDINGS],
            |row| row.get(0),
        )
        .map_err(|e| db_error(&e))?;
    if let Some(end) = end {
        // The shapes of pictures are saved under the same category, and stay.
        tx.execute(
            "DELETE FROM index_auto_findings WHERE category=?1 AND id>?2 AND id<=?3
             AND instr(detail,', so a search f')>0",
            params![category, position, end],
        )
        .map_err(|e| db_error(&e))?;
    } else {
        // What is on screen counts the findings again.
        tx.execute("UPDATE index_auto_state SET revision=revision+1", [])
            .map_err(|e| db_error(&e))?;
    }
    reached(&tx, WORD_FORMS, end)?;
    tx.commit().map_err(|e| db_error(&e))
}

fn shorten(db: &mut Connection, notes: &Notes, position: i64) -> Result<(), IndexError> {
    let Notes {
        task,
        table,
        column,
        original,
        referred,
        keep,
    } = notes;
    let end: Option<i64> = db
        .query_row(
            &format!("SELECT max(rowid) FROM (SELECT rowid FROM {table} WHERE rowid>?1 ORDER BY rowid LIMIT ?2)"),
            [position, LOOKED_AT],
            |row| row.get(0),
        )
        .map_err(|e| db_error(&e))?;
    let Some(end) = end else {
        return reached(db, task, None);
    };
    // Asking for the length does not load the note.
    let long: Vec<i64> = db
        .prepare(&format!(
            "SELECT t.rowid FROM {table} t WHERE t.rowid>?1 AND t.rowid<=?2 AND octet_length(t.{column})>?3 AND NOT {keep} ORDER BY t.rowid LIMIT ?4"
        ))
        .and_then(|mut statement| {
            statement
                .query_map(
                    params![
                        position,
                        end,
                        i64::try_from(MAX_NOTE_BYTES).expect("a small number"),
                        i64::try_from(REWRITTEN).expect("a small number")
                    ],
                    |row| row.get(0),
                )?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(|e| db_error(&e))?;
    let position = if long.len() < REWRITTEN {
        end
    } else {
        long.last().copied().unwrap_or(end)
    };
    let tx = writing(db)?;
    for row in long {
        let found: Option<(String, bool)> = tx
            .prepare_cached(&format!(
                "SELECT t.{column},t.{column} IS {original} FROM {table} t WHERE t.rowid=?1"
            ))
            .and_then(|mut statement| {
                statement
                    .query_row([row], |row| Ok((row.get(0)?, row.get(1)?)))
                    .optional()
            })
            .map_err(|e| db_error(&e))?;
        // A scan may have replaced the row since it was listed.
        let Some((note, copied)) = found else {
            continue;
        };
        let saved = if copied {
            referred.map(str::to_owned)
        } else {
            shortened(&note)
        };
        tx.execute_cached(
            &format!("UPDATE {table} SET {column}=?2 WHERE rowid=?1"),
            params![row, saved],
        )
        .map_err(|e| db_error(&e))?;
    }
    reached(&tx, task, Some(position))?;
    tx.commit().map_err(|e| db_error(&e))
}
