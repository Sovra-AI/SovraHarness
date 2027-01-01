//! Takes files that are gone out of the search. Their history stays.
//!
//! A walk that came to its end has listed every folder except the ones it names as
//! unread. A file it did not meet is gone, unless it is inside one of those, or on a
//! disk that is not connected now.

use std::collections::BTreeSet;

use rusqlite::{OptionalExtension as _, params};
use sovra_core::file_index::{IndexError, NoticeKind, ScanObserver as _};

use super::{Completion, Scan, ScanPhase, Tally, count, note};
use crate::index::{BatchWrites as _, db_error, now, writing};

/// Rows changed in one transaction, at most.
const ROWS: usize = 256;

const NOT_CONNECTED: &str = "The disk that was here is not connected. What Sovra read from it before is kept and can still be found. Connect it and read the folder again to look for changes.";

/// Places whose files are kept although the walk did not meet them.
#[derive(Debug, Default)]
struct Kept(BTreeSet<String>);

impl Kept {
    /// Whether the path is one of the places or inside one.
    fn covers(&self, path: &str) -> bool {
        !self.0.is_empty()
            && (self.0.contains("")
                || self.0.contains(path)
                || path
                    .match_indices('/')
                    .any(|(end, _)| self.0.contains(&path[..end])))
    }
}

impl Scan<'_> {
    /// Retires unseen files after a walk that came to its end.
    pub(super) fn retire(
        &mut self,
        unread: Vec<String>,
        disks: &[String],
    ) -> Result<Completion, IndexError> {
        let _work = self.observer.working(0, ScanPhase::CheckingRemoved, None);
        let complete = unread.is_empty();
        let mut kept = Kept(unread.into_iter().collect());
        self.disconnected(disks, &mut kept)?;
        let mut after = String::new();
        loop {
            if self.observer.cancelled() {
                return Ok(Completion::Incomplete);
            }
            let (gone, reached) = self.unseen(&after, &kept)?;
            if gone.is_empty() {
                break;
            }
            let tx = writing(self.db)?;
            for id in &gone {
                tx.execute_cached(
                    "UPDATE index_files SET available=0,observed=?2 WHERE id=?1",
                    params![id, i64::try_from(now()).expect("Unix seconds fit i64")],
                )
                .map_err(|e| db_error(&e))?;
                crate::index::history::observe(&tx, id, self.activity)?;
            }
            tx.commit().map_err(|e| db_error(&e))?;
            self.root.progress.removed += gone.len() as u64;
            after = reached;
        }
        Ok(if complete {
            Completion::Complete
        } else {
            Completion::Incomplete
        })
    }

    /// The next files after a path that this scan did not meet, and the path it came to.
    fn unseen(&self, after: &str, kept: &Kept) -> Result<(Vec<String>, String), IndexError> {
        let mut gone = Vec::new();
        let mut reached = String::new();
        // Nearly every row was seen. The index over the paths is enough to pass those.
        let mut files = self
            .db
            .prepare_cached(
                "SELECT rowid,path FROM index_files WHERE root_id=?1 AND path>?2 ORDER BY path",
            )
            .map_err(|e| db_error(&e))?;
        let mut current = self
            .db
            .prepare_cached(
                "SELECT id FROM index_files WHERE rowid=?1 AND available=1 AND generation<>?2",
            )
            .map_err(|e| db_error(&e))?;
        let mut rows = files
            .query(params![self.root.id, after])
            .map_err(|e| db_error(&e))?;
        while let Some(row) = rows.next().map_err(|e| db_error(&e))? {
            let number: i64 = row.get(0).map_err(|e| db_error(&e))?;
            if self.seen.contains(number) {
                continue;
            }
            // Written by this scan, or gone already since an earlier one.
            let Some(id) = current
                .query_row(params![number, self.generation], |row| row.get(0))
                .optional()
                .map_err(|e| db_error(&e))?
            else {
                continue;
            };
            let path: String = row.get(1).map_err(|e| db_error(&e))?;
            if kept.covers(&path) {
                continue;
            }
            gone.push(id);
            reached = path;
            if gone.len() == ROWS || self.observer.cancelled() {
                break;
            }
        }
        Ok((gone, reached))
    }

    /// Remembers the disks inside the listed folder, and keeps the files of those that
    /// were read before and are not there now.
    fn disconnected(&mut self, disks: &[String], kept: &mut Kept) -> Result<(), IndexError> {
        let known: Vec<String> = self
            .db
            .prepare("SELECT path FROM index_mounts WHERE root_id=?1 ORDER BY path")
            .and_then(|mut statement| {
                statement
                    .query_map([&self.root.id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()
            })
            .map_err(|e| db_error(&e))?;
        for path in disks.iter().filter(|path| !known.contains(path)) {
            self.db
                .execute(
                    "INSERT OR IGNORE INTO index_mounts(root_id,path) VALUES(?1,?2)",
                    params![self.root.id, path],
                )
                .map_err(|e| db_error(&e))?;
        }
        for path in known {
            // Inside a folder that could not be read, or on another missing disk.
            if disks.contains(&path) || kept.covers(&path) {
                continue;
            }
            let holds_files: bool = self
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM index_files WHERE root_id=?1 AND path>?2||'/' AND path<?2||'0' AND available=1)",
                    params![self.root.id, path],
                    |row| row.get(0),
                )
                .map_err(|e| db_error(&e))?;
            if holds_files {
                count(self.root, Tally::Skipped);
                note(
                    self.root,
                    &mut self.notices,
                    NoticeKind::Skipped,
                    &path,
                    NOT_CONNECTED,
                );
                kept.0.insert(path);
            } else {
                // Nothing to keep, for example since a setting leaves the place out.
                self.db
                    .execute(
                        "DELETE FROM index_mounts WHERE root_id=?1 AND path=?2",
                        params![self.root.id, path],
                    )
                    .map_err(|e| db_error(&e))?;
            }
        }
        self.flush_notices()
    }
}

#[cfg(test)]
mod tests {
    use super::{Kept, NOT_CONNECTED};

    #[test]
    fn a_kept_place_covers_itself_and_what_is_inside_only() {
        let kept = |places: &[&str]| Kept(places.iter().map(|place| (*place).into()).collect());
        let some = kept(&["a/b", "c"]);
        for path in ["a/b", "a/b/x.txt", "a/b/x/y.txt", "c/z"] {
            assert!(some.covers(path), "{path}");
        }
        for path in ["a", "a/x.txt", "a/bc.txt", "a/b c/x.txt", "cc", "x/c"] {
            assert!(!some.covers(path), "{path}");
        }
        assert!(kept(&[""]).covers("any/file.txt"));
        assert!(!kept(&[]).covers("any/file.txt"));
    }

    /// Regression: it told a person to press a button that is not there any more.
    #[test]
    fn a_missing_disk_says_what_to_do_in_words_a_person_uses() {
        assert!(NOT_CONNECTED.contains("read the folder again"));
        assert!(!NOT_CONNECTED.to_lowercase().contains("refresh"));
    }
}
