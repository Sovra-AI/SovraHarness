//! Latest-scan diagnostics, persisted without an example cap and read in bounded pages.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher as _;

use super::{BatchWrites as _, db_error, digest, get_root};
use rusqlite::{Connection, OptionalExtension as _, params};
use sovra_core::file_index::{
    IndexError, IndexStatus, NoticeCursor, NoticeKind, NoticePage, NoticeQuery, ScanNotice,
};

pub(super) struct PendingNotice {
    pub(super) kind: NoticeKind,
    pub(super) path: String,
    /// `None` refers to the note saved with the file at that path.
    pub(super) message: Option<String>,
}

/// Notices with their text. An empty message stands for the file's own note.
const NOTICES: &str = "index_scan_notices n
    LEFT JOIN index_files f ON n.message='' AND f.root_id=n.root_id AND f.path=n.path
    LEFT JOIN index_versions v ON v.id=f.current_version";
const MESSAGE: &str = "CASE n.message WHEN '' THEN coalesce(f.detail,v.note,'') ELSE n.message END";

/// The notices of one scan. One that the last scan had too stays where it is, so a folder
/// that did not change has none to write. Until the scan ends, those of the last scan that
/// were not met again are still listed.
pub(super) struct Report {
    root: String,
    hasher: RandomState,
    /// Notices of the last scan that were not met again yet, by what they say.
    earlier: HashMap<u64, i64>,
    /// Further ones that say the same.
    repeated: Vec<i64>,
}

impl Report {
    pub(super) fn begin(db: &Connection, root: &str, scan: i64) -> Result<Self, IndexError> {
        db.execute(
            "INSERT INTO index_scan_reports(root_id,scan_id) VALUES(?1,?2)
             ON CONFLICT(root_id) DO UPDATE SET scan_id=excluded.scan_id",
            params![root, scan],
        )
        .map_err(|e| db_error(&e))?;
        let mut report = Self {
            root: root.to_owned(),
            hasher: RandomState::new(),
            earlier: HashMap::new(),
            repeated: Vec::new(),
        };
        let mut statement = db
            .prepare("SELECT sequence,kind,path,message FROM index_scan_notices WHERE root_id=?1")
            .map_err(|e| db_error(&e))?;
        let mut rows = statement.query([root]).map_err(|e| db_error(&e))?;
        while let Some(row) = rows.next().map_err(|e| db_error(&e))? {
            let (sequence, says) = (|| {
                let text = |index| -> rusqlite::Result<&str> { Ok(row.get_ref(index)?.as_str()?) };
                let says = report
                    .hasher
                    .hash_one((row.get::<_, i64>(1)?, text(2)?, text(3)?));
                rusqlite::Result::Ok((row.get(0)?, says))
            })()
            .map_err(|e| db_error(&e))?;
            if let Some(same) = report.earlier.insert(says, sequence) {
                report.repeated.push(same);
            }
        }
        Ok(report)
    }

    pub(super) fn append(
        &mut self,
        db: &mut Connection,
        notices: &[PendingNotice],
    ) -> Result<(), IndexError> {
        let new: Vec<_> = notices
            .iter()
            .map(|notice| {
                (
                    kind_key(notice.kind),
                    notice.path.as_str(),
                    notice.message.as_deref().unwrap_or_default(),
                )
            })
            .filter(|notice| self.earlier.remove(&self.hasher.hash_one(notice)).is_none())
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let tx = db.transaction().map_err(|e| db_error(&e))?;
        for (kind, path, message) in new {
            tx.execute_cached(
                "INSERT INTO index_scan_notices(root_id,kind,path,message) VALUES(?1,?2,?3,?4)",
                params![self.root, kind, path, message],
            )
            .map_err(|e| db_error(&e))?;
        }
        tx.commit().map_err(|e| db_error(&e))
    }

    /// Drops what the last scan said and this one did not.
    pub(super) fn finish(self, db: &Connection) -> Result<(), IndexError> {
        for sequence in self.earlier.into_values().chain(self.repeated) {
            db.execute_cached(
                "DELETE FROM index_scan_notices WHERE sequence=?1",
                [sequence],
            )
            .map_err(|e| db_error(&e))?;
        }
        Ok(())
    }
}

pub(super) fn query(db: &mut Connection, query: &NoticeQuery) -> Result<NoticePage, IndexError> {
    query.validate()?;
    let started = std::time::Instant::now();
    db.progress_handler(
        1_000,
        Some(move || started.elapsed() > std::time::Duration::from_secs(5)),
    )
    .map_err(|e| db_error(&e))?;
    let tx = db.transaction().map_err(|e| db_error(&e))?;
    let root = get_root(&tx, &query.root_id)?;
    let header: Option<(u64, String)> = tx.query_row("SELECT s.id,s.status FROM index_scan_reports r JOIN index_scans s ON s.id=r.scan_id WHERE r.root_id=?1", [&query.root_id], |r| Ok((counted(r,0)?,r.get(1)?))).optional().map_err(|e| db_error(&e))?;
    let Some((scan_id, status)) = header else {
        return Ok(NoticePage {
            root_id: root.id,
            scan_id: None,
            status: root.status,
            total: 0,
            has_newer: false,
            counts: vec![],
            notices: vec![],
            next_cursor: None,
        });
    };
    let status: IndexStatus =
        serde_json::from_value(serde_json::Value::String(status)).map_err(|_| {
            IndexError(
                "How the last reading went could not be looked up. Read the folder again.".into(),
            )
        })?;
    let key = digest(
        &serde_json::to_vec(&(
            &query.root_id,
            query.kind,
            &query.contains,
            query.match_case,
        ))
        .map_err(|_| IndexError("Invalid report filter.".into()))?,
    );
    if query
        .cursor
        .as_ref()
        .is_some_and(|c| c.scan_id != scan_id || c.filter_key != key)
    {
        return Err(IndexError(
            "This list changed since it was made. Start from its beginning to see the latest."
                .into(),
        ));
    }
    let newest = tx
        .query_row(
            "SELECT coalesce(max(sequence),0) FROM index_scan_notices WHERE root_id=?1",
            [&query.root_id],
            |r| counted(r, 0),
        )
        .map_err(|e| db_error(&e))?;
    let through = query.cursor.as_ref().map_or(newest, |c| c.through);
    if through > newest {
        return Err(IndexError(
            "Start from the beginning of this list again.".into(),
        ));
    }
    let after = query.cursor.as_ref().map_or(0, |c| c.after);
    let through_sql = i64::try_from(through).expect("validated snapshot bound");
    let after_sql = i64::try_from(after).expect("validated cursor bound");
    let counts = {
        let mut statement = tx.prepare("SELECT kind,count(*) FROM index_scan_notices WHERE root_id=?1 AND sequence<=?2 GROUP BY kind ORDER BY kind").map_err(|e| db_error(&e))?;
        statement
            .query_map(params![query.root_id, through_sql], |r| {
                Ok((parse_kind(r.get(0)?)?, counted(r, 1)?))
            })
            .map_err(|e| db_error(&e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| db_error(&e))?
    };
    let kind = query.kind.map(kind_key);
    let contains = query.contains.as_ref().map(|text| {
        if query.match_case {
            text.clone()
        } else {
            super::matching::fold(text)
        }
    });
    let (path, message) = if query.match_case {
        ("n.path".to_owned(), MESSAGE.to_owned())
    } else {
        (
            "sovra_fold(n.path)".to_owned(),
            format!("sovra_fold({MESSAGE})"),
        )
    };
    let total = if contains.is_some() {
        tx.query_row(&format!("SELECT count(*) FROM {NOTICES} WHERE n.root_id=?1 AND n.sequence<=?2 AND (?3 IS NULL OR n.kind=?3) AND (instr({path},?4)>0 OR instr({message},?4)>0)"), params![query.root_id,through_sql,kind,contains], |r| counted(r,0)).map_err(|e| db_error(&e))?
    } else {
        counts
            .iter()
            .filter(|(of, _)| query.kind.is_none_or(|kind| kind == *of))
            .map(|(_, count)| count)
            .sum()
    };
    let mut notices = {
        let mut statement = tx.prepare(&format!("SELECT n.sequence,n.kind,n.path,{MESSAGE} FROM {NOTICES} WHERE n.root_id=?1 AND n.sequence>?2 AND n.sequence<=?3 AND (?4 IS NULL OR n.kind=?4) AND (?5 IS NULL OR instr({path},?5)>0 OR instr({message},?5)>0) ORDER BY n.sequence LIMIT ?6")).map_err(|e| db_error(&e))?;
        statement
            .query_map(
                params![
                    query.root_id,
                    after_sql,
                    through_sql,
                    kind,
                    contains,
                    i64::try_from(query.limit + 1).expect("bounded page")
                ],
                |r| {
                    Ok(ScanNotice {
                        sequence: counted(r, 0)?,
                        kind: parse_kind(r.get(1)?)?,
                        path: r.get(2)?,
                        message: r.get(3)?,
                    })
                },
            )
            .map_err(|e| db_error(&e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| db_error(&e))?
    };
    let more = notices.len() > query.limit;
    notices.truncate(query.limit);
    let next_cursor = more.then(|| NoticeCursor {
        scan_id,
        after: notices.last().expect("nonempty page").sequence,
        through,
        filter_key: key,
    });
    Ok(NoticePage {
        root_id: root.id,
        scan_id: Some(scan_id),
        status,
        total,
        has_newer: through < newest,
        counts,
        notices,
        next_cursor,
    })
}

fn kind_key(kind: NoticeKind) -> i64 {
    match kind {
        NoticeKind::Skipped => 0,
        NoticeKind::Unreadable => 1,
        NoticeKind::Failed => 2,
        NoticeKind::Partial => 3,
    }
}

fn parse_kind(kind: i64) -> rusqlite::Result<NoticeKind> {
    match kind {
        0 => Ok(NoticeKind::Skipped),
        1 => Ok(NoticeKind::Unreadable),
        2 => Ok(NoticeKind::Failed),
        3 => Ok(NoticeKind::Partial),
        _ => Err(rusqlite::Error::IntegralValueOutOfRange(1, kind)),
    }
}

fn counted(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}
