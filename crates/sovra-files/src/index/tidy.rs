//! Brings rows saved by older versions into today's smaller form, a little at a time.
//!
//! A note of several hundred kilobytes used to be saved with each file, version, history
//! entry and scan notice. It is now short and saved with the version only. Going through
//! a large index takes many short transactions, and a restart carries on in between.

use rusqlite::{Connection, OptionalExtension as _, params};
use sovra_core::file_index::IndexError;

use super::{BatchWrites as _, db_error, writing};
use crate::notes::{MAX_NOTE_BYTES, shortened};

/// Rows looked at, and long notes rewritten, by one step.
const LOOKED_AT: i64 = 20_000;
const REWRITTEN: usize = 32;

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
    for notes in NOTES {
        let position: Option<i64> = db
            .query_row(
                "SELECT position FROM index_tidy WHERE task=?1",
                [notes.task],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| db_error(&e))?;
        if let Some(position) = position {
            shorten(db, notes, position)?;
            return Ok(true);
        }
    }
    Ok(false)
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
        return db
            .execute("DELETE FROM index_tidy WHERE task=?1", [task])
            .map(|_| ())
            .map_err(|e| db_error(&e));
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
    let reached = if long.len() < REWRITTEN {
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
    tx.execute(
        "UPDATE index_tidy SET position=?2 WHERE task=?1",
        params![task, reached],
    )
    .map_err(|e| db_error(&e))?;
    tx.commit().map_err(|e| db_error(&e))
}
