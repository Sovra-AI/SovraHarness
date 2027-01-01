//! What the index already holds about a folder's files. A file that did not change is
//! neither opened nor written about: the walk compares its listing with the saved row,
//! and the scan remembers in memory that it was there.

use std::path::Path;
use std::time::Duration;

use cap_std::fs::Metadata;
use rusqlite::{Connection, OpenFlags, OptionalExtension as _, ToSql, params};
use sovra_core::file_index::{DocumentBudget, ExtractionState, IndexError};

use super::identity;
use crate::index::readings::Readings;
use crate::index::{BatchWrites as _, db_error};

/// The rows of files this scan met and had no reason to write, one bit for each.
#[derive(Debug, Default)]
pub(super) struct Seen(Vec<u64>);

impl Seen {
    fn place(row: i64) -> Option<(usize, u64)> {
        let row = usize::try_from(row).ok()?;
        Some((row / 64, 1 << (row % 64)))
    }

    pub(super) fn insert(&mut self, row: i64) {
        if let Some((word, bit)) = Self::place(row) {
            if self.0.len() <= word {
                self.0.resize(word + 1, 0);
            }
            self.0[word] |= bit;
        }
    }

    pub(super) fn contains(&self, row: i64) -> bool {
        Self::place(row).is_some_and(|(word, bit)| self.0.get(word).is_some_and(|w| w & bit != 0))
    }
}

/// How long contents that could not be decoded are left alone. Something else, such as
/// too little memory, may have been in the way.
const TRY_AGAIN: i64 = 24 * 60 * 60;

/// A file that is as it was when it was last read.
pub(in crate::index) struct Unchanged {
    pub row: i64,
    pub path: String,
    pub media_type: Option<String>,
    pub state: ExtractionState,
    /// Why some or all of it could not be read; nothing for a file read in full.
    pub note: Option<String>,
}

/// What names a file and its state: folder, path, identity, size and time of change.
type Place<'a> = [&'a dyn ToSql; 5];

/// Looks files up without writing.
pub(super) struct Known<'a> {
    db: Connection,
    root_id: &'a str,
    budget: DocumentBudget,
    readings: &'a Readings,
}

impl<'a> Known<'a> {
    /// Without a connection every file counts as changed. That costs time only.
    pub(super) fn open(
        database: &Path,
        root_id: &'a str,
        budget: DocumentBudget,
        readings: &'a Readings,
    ) -> Option<Self> {
        let db = open_reader(database).ok()?;
        Some(Self {
            db,
            root_id,
            budget,
            readings,
        })
    }

    /// Notes that a file that changed is being read now.
    pub(super) fn reading(&self, path: &str, found: &Metadata) {
        self.readings.begin(self.root_id, path, found.len());
    }

    /// The last reading of a large file that changed and was read not long ago, and how
    /// long it is still to be left alone.
    pub(super) fn resting(&self, path: &str, found: &Metadata) -> Option<(Unchanged, Duration)> {
        let rest = self.readings.rest(self.root_id, path, found.len())?;
        let file = kept(&self.db, self.root_id, path, self.budget)?;
        Some((file, rest))
    }

    /// The saved reading of a file that provably did not change since, so it need not be
    /// read again (the incremental check git, Baloo and Spotlight rely on).
    ///
    /// Same path, filesystem identity, size and modification second, a non-failed reading
    /// by the current extractor with the folder's current document budget — and, as git's
    /// "racy timestamp" guard, a modification second strictly before the reading, so an
    /// edit made in the same second as the previous scan is never missed.
    ///
    /// Contents that could not be decoded are not tried again for a day either.
    pub(super) fn unchanged(&self, path: &str, found: &Metadata) -> Option<Unchanged> {
        let modified = found
            .modified()
            .ok()
            .and_then(|t| t.into_std().duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|t| i64::try_from(t.as_secs()).ok())?;
        let size = i64::try_from(found.len()).ok()?;
        let identity = identity(found);
        let place: Place<'_> = [&self.root_id, &path, &identity, &size, &modified];
        saved(&self.db, path, self.budget, place).or_else(|| self.undecoded(path, place))
    }

    fn undecoded(&self, path: &str, place: Place<'_>) -> Option<Unchanged> {
        let [root_id, saved_path, identity, size, modified] = place;
        let (reading, since) = (reading(self.budget), time() - TRY_AGAIN);
        self.db
            .prepare_cached(
                "SELECT f.rowid,f.detail FROM index_files f JOIN index_undecoded u ON u.file_id=f.id
                 WHERE f.root_id=?1 AND f.path=?2 AND f.identity=?3 AND f.available=1
                   AND f.byte_size=?4 AND f.modified=?5 AND f.extraction='failed'
                   AND u.reading=?6 AND u.tried>?5 AND u.tried>?7",
            )
            .ok()?
            .query_row(
                [root_id, saved_path, identity, size, modified, &reading, &since],
                |row| {
                    Ok(Unchanged {
                        row: row.get(0)?,
                        path: path.to_owned(),
                        media_type: None,
                        state: ExtractionState::Failed,
                        note: row.get(1)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }
}

/// The last reading of a file, whether or not the file changed since.
pub(super) fn kept(
    db: &Connection,
    root_id: &str,
    path: &str,
    budget: DocumentBudget,
) -> Option<Unchanged> {
    let any = rusqlite::types::Null;
    saved(db, path, budget, [&root_id, &path, &any, &any, &any])
}

/// What is saved of a readable file, if this extractor read it within this budget. A
/// place without an identity stands for the file in any state.
fn saved(
    db: &Connection,
    path: &str,
    budget: DocumentBudget,
    place: Place<'_>,
) -> Option<Unchanged> {
    let mut statement = db
        .prepare_cached(
            "SELECT f.rowid,f.id,f.current_version,f.extraction,v.digest,v.mime,v.extractor_revision,
                CASE f.extraction WHEN 'text' THEN NULL ELSE coalesce(f.detail,v.note) END
             FROM index_files f JOIN index_versions v ON v.id=f.current_version
             WHERE f.root_id=?1 AND f.path=?2 AND f.available=1 AND f.extraction<>'failed'
               AND (?3 IS NULL OR (f.identity=?3 AND f.byte_size=?4 AND f.modified=?5
                                   AND f.observed>?5))",
        )
        .ok()?;
    statement
        .query_row(place, |row| {
            let (file_id, digest): (String, String) = (row.get(1)?, row.get(4)?);
            // Attachment decoders depend on the folder budget. Streamed text has
            // its own revision and indexes the whole source for every budget.
            let current = match row.get_ref(6)?.as_str()? {
                crate::index::history::EXTRACTOR_REVISION => {
                    super::version_id(budget, &file_id, &digest)
                }
                super::stream_text::REVISION => super::stream_text::version_id(&file_id, &digest),
                _ => return Ok(None),
            };
            if row.get_ref(2)?.as_str()? != current {
                return Ok(None);
            }
            Ok(Some(Unchanged {
                row: row.get(0)?,
                path: path.to_owned(),
                media_type: row.get(5)?,
                state: crate::index::catalogue::extraction_state(row.get_ref(3)?.as_str()?)?,
                note: row.get(7)?,
            }))
        })
        .optional()
        .ok()
        .flatten()
        .flatten()
}

/// The way a document's contents are read: another one may succeed.
fn reading(budget: DocumentBudget) -> String {
    format!("{} {budget:?}", crate::index::history::EXTRACTOR_REVISION)
}

fn time() -> i64 {
    i64::try_from(crate::index::now()).expect("Unix seconds fit i64")
}

/// Notes that a file's present contents were tried and could not be decoded.
pub(super) fn remember_undecoded(
    db: &Connection,
    file_id: &str,
    budget: DocumentBudget,
) -> Result<(), IndexError> {
    db.execute_cached(
        "INSERT INTO index_undecoded(file_id,reading,tried) VALUES(?1,?2,?3)
         ON CONFLICT(file_id) DO UPDATE SET reading=excluded.reading,tried=excluded.tried",
        params![file_id, reading(budget), time()],
    )
    .map_err(|e| db_error(&e))?;
    Ok(())
}

pub(super) fn open_reader(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_secs(5))?;
    Ok(db)
}

/// Whether the listing alone shows that this account may read the file. If it does not,
/// the file is opened to find out: a person may have taken that right away since.
#[cfg(unix)]
pub(super) fn surely_readable(found: &Metadata) -> bool {
    use cap_std::fs::MetadataExt as _;
    let mode = found.mode();
    #[cfg(target_os = "linux")]
    if mode & 0o400 != 0 && found.uid() == nix::unistd::geteuid().as_raw() {
        return true;
    }
    mode & 0o444 == 0o444
}

#[cfg(not(unix))]
pub(super) fn surely_readable(_: &Metadata) -> bool {
    false
}

/// Whether two looks at a file, by listing it and by opening it, tell the same.
pub(super) fn same(one: &Metadata, other: &Metadata) -> bool {
    one.len() == other.len()
        && one.modified().ok() == other.modified().ok()
        && identity(one) == identity(other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_remembered_one_by_one() {
        let mut seen = Seen::default();
        assert!(!seen.contains(1));
        for row in [1, 63, 64, 4_000_000] {
            seen.insert(row);
        }
        for (row, expected) in [
            (0, false),
            (1, true),
            (2, false),
            (62, false),
            (63, true),
            (64, true),
            (65, false),
            (4_000_000, true),
            (4_000_001, false),
            (i64::MAX, false),
            (-1, false),
        ] {
            assert_eq!(seen.contains(row), expected, "{row}");
        }
    }

    /// Otherwise an unchanged file would be opened every time.
    #[cfg(unix)]
    #[test]
    fn listing_a_file_tells_the_same_as_opening_it() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.txt"), "text").unwrap();
        let dir = cap_std::fs::Dir::open_ambient_dir(folder.path(), cap_std::ambient_authority())
            .unwrap();
        let listed = dir.symlink_metadata("a.txt").unwrap();
        let opened = dir.open("a.txt").unwrap().metadata().unwrap();
        assert!(same(&listed, &opened));
        assert!(surely_readable(&listed));
    }
}
