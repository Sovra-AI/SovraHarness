//! Unicode matching for inventory and report filters; source paths remain unchanged.

use caseless::Caseless as _;
use rusqlite::{Connection, functions::FunctionFlags};
use unicode_normalization::UnicodeNormalization as _;

pub(super) fn fold(value: &str) -> String {
    // Canonical normalization also matches filenames supplied by filesystems
    // that represent accented letters with combining marks.
    value.nfd().default_case_fold().nfd().collect()
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    use sovra_core::knowledge_analysis::Language;
    db.create_scalar_function(
        "sovra_stems",
        2,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| {
            let raw = ctx.get::<String>(0)?;
            let language: Language =
                serde_json::from_value(serde_json::Value::String(ctx.get::<String>(1)?))
                    .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))?;
            Ok(language.stem_text(&raw))
        },
    )?;
    db.create_scalar_function(
        "sovra_fold",
        1,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_DIRECTONLY,
        |context| context.get::<String>(0).map(|value| fold(&value)),
    )
}

/// Chunks stemmed per transaction while a language index is being filled.
const BACKFILL_BATCH: i64 = 2_000;

/// The cursor value of a language index that covers every chunk.
const FILLED: i64 = i64::MAX;

fn language_table(language: sovra_core::knowledge_analysis::Language) -> String {
    format!("index_stems_{}", language.name())
}

fn table_exists(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1 AND type='table')",
        [name],
        |row| row.get(0),
    )
}

/// How far a language index has been filled: `None` when it does not exist, the
/// last stemmed chunk row otherwise. An index made before filling was resumable
/// has no saved position and is complete.
fn language_cursor(db: &Connection, table: &str) -> rusqlite::Result<Option<i64>> {
    if !table_exists(db, table)? {
        return Ok(None);
    }
    if !table_exists(db, "index_language_state")? {
        return Ok(Some(FILLED));
    }
    let cursor: Option<i64> = db
        .query_row(
            "SELECT position FROM index_language_state WHERE name=?1",
            [table],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    Ok(Some(cursor.unwrap_or(FILLED)))
}

/// The word-stem table for a language, once it covers every chunk. Read-only.
pub(super) fn language_ready(
    db: &Connection,
    language: sovra_core::knowledge_analysis::Language,
) -> rusqlite::Result<Option<String>> {
    let table = language_table(language);
    Ok((language_cursor(db, &table)? == Some(FILLED)).then_some(table))
}

/// Fills a language's word-stem table in short transactions until it is complete or
/// `deadline` passes, and says whether it is complete. One long transaction over every
/// chunk held the database's write lock for as long as stemming took, which failed a
/// scan running at the same time. The caller holds the index's write guard.
///
/// Triggers keep the filled part current from the first step: a chunk row at or below
/// the saved position is stemmed as it is written, a row above it is left to the fill.
/// All interpolated identifiers come from a closed enum.
pub(super) fn language_fill(
    db: &Connection,
    language: sovra_core::knowledge_analysis::Language,
    deadline: std::time::Instant,
) -> rusqlite::Result<bool> {
    language_fill_in(db, language, deadline, BACKFILL_BATCH)
}

pub(super) fn language_fill_in(
    db: &Connection,
    language: sovra_core::knowledge_analysis::Language,
    deadline: std::time::Instant,
    batch: i64,
) -> rusqlite::Result<bool> {
    let lang = language.name();
    let table = language_table(language);
    let begin =
        || rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate);
    if language_cursor(db, &table)?.is_none() {
        let tx = begin()?;
        if language_cursor(&tx, &table)?.is_none() {
            let position =
                format!("(SELECT position FROM index_language_state WHERE name='{table}')");
            tx.execute_batch(&format!("CREATE TABLE IF NOT EXISTS index_language_state (name TEXT PRIMARY KEY, position INTEGER NOT NULL);
                INSERT INTO index_language_state(name,position) VALUES('{table}',0);
                CREATE VIRTUAL TABLE {table} USING fts5(body,content='',contentless_delete=1);
                CREATE TRIGGER {table}_insert AFTER INSERT ON index_chunks WHEN new.rowid<={position} BEGIN
                    INSERT INTO {table}(rowid,body) VALUES(new.rowid,sovra_stems(new.body,'{lang}')); END;
                CREATE TRIGGER {table}_delete AFTER DELETE ON index_chunks WHEN old.rowid<={position} BEGIN
                    DELETE FROM {table} WHERE rowid=old.rowid; END;"))?;
        }
        tx.commit()?;
    }
    loop {
        let tx = begin()?;
        let Some(cursor) = language_cursor(&tx, &table)? else {
            return Ok(false);
        };
        if cursor == FILLED {
            return Ok(true);
        }
        if std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        let last: Option<i64> = tx.query_row(
            "SELECT max(rowid) FROM (SELECT rowid FROM index_chunks WHERE rowid>?1 ORDER BY rowid LIMIT ?2)",
            [cursor, batch],
            |row| row.get(0),
        )?;
        let position = if let Some(last) = last {
            tx.execute(
                &format!("INSERT INTO {table}(rowid,body) SELECT rowid,sovra_stems(body,'{lang}') FROM index_chunks WHERE rowid>?1 AND rowid<=?2"),
                [cursor, last],
            )?;
            last
        } else {
            FILLED
        };
        tx.execute(
            "UPDATE index_language_state SET position=?2 WHERE name=?1",
            rusqlite::params![table, position],
        )?;
        tx.commit()?;
    }
}

/// Drops every language's word-stem table. A later search in that language fills a
/// new one from the passages that are left.
pub(super) fn forget_languages(db: &Connection) -> rusqlite::Result<()> {
    let tables = db
        .prepare(
            "SELECT name FROM sqlite_schema WHERE name GLOB 'index_stems_*' AND sql LIKE 'CREATE VIRTUAL TABLE%'",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for table in tables {
        db.execute_batch(&format!(
            "DROP TRIGGER {table}_insert; DROP TRIGGER {table}_delete; DROP TABLE {table};"
        ))?;
    }
    if table_exists(db, "index_language_state")? {
        db.execute("DELETE FROM index_language_state", [])?;
    }
    Ok(())
}

/// Another connection holds the database; the work can be tried again later.
pub(super) fn busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}
