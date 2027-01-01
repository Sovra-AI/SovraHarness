//! The other programs' own databases, read without getting in their way, and only
//! when somebody wrote to them.
use super::stamp::Stamp;
use rusqlite::{Connection, OpenFlags, config::DbConfig, limits::Limit};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// How long reading one database may take.
const LIMIT: Duration = Duration::from_millis(100);
/// A change is in a database's files a moment before its readers see it. Only the
/// answer of one that nobody wrote to for this long is used again.
const STILL: Duration = Duration::from_secs(30);

// Private databases can be large and in use. No migrations, no credentials,
// no provider event payloads and no time spent waiting for a writer.
pub(super) fn database(path: &Path) -> Option<Connection> {
    let info = fs::symlink_metadata(path).ok()?;
    if !info.is_file() {
        return None;
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::uid(&info) != nix::unistd::Uid::effective().as_raw() {
        return None;
    }
    #[cfg(test)]
    super::testing::file_opened();
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .ok()?;
    db.busy_timeout(Duration::ZERO).ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        .ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)
        .ok()?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0).ok()?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 4 * 1024 * 1024)
        .ok()?;
    let stop = Instant::now() + LIMIT;
    db.progress_handler(1000, Some(move || Instant::now() >= stop))
        .ok()?;
    Some(db)
}

/// The last answer from each database, for as long as its files stay as they are.
/// A person can have thousands of saved conversations, and between two looks nearly
/// always none of them changed.
pub(super) struct Answers<Q, A>(Mutex<HashMap<PathBuf, Kept<Q, A>>>);

struct Kept<Q, A> {
    files: [Option<Stamp>; 3],
    question: Q,
    answer: A,
}

impl<Q, A> Default for Answers<Q, A> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

impl<Q: Clone + PartialEq, A: Clone> Answers<Q, A> {
    /// What `read` finds in the database at `path`, where `question` is all that
    /// this depends on besides the database. `None` when it cannot be opened.
    pub(super) fn get(
        &self,
        path: &Path,
        question: &Q,
        read: impl FnOnce(&Connection) -> A,
    ) -> Option<A> {
        let files = files(path);
        let still = files.iter().flatten().all(|file| file.still_for(STILL));
        if still
            && let Some(kept) = self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(path)
            && kept.files == files
            && kept.question == *question
        {
            return Some(kept.answer.clone());
        }
        let start = Instant::now();
        let db = database(path)?;
        // Once this has read something, no writer can make the rest of it fail.
        let held = db
            .execute_batch("BEGIN; SELECT 1 FROM sqlite_schema LIMIT 1")
            .is_ok();
        let answer = read(&db);
        // An answer that was refused or cut short is not the answer.
        if still && held && start.elapsed() < LIMIT {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    path.to_owned(),
                    Kept {
                        files,
                        question: question.clone(),
                        answer: answer.clone(),
                    },
                );
        }
        Some(answer)
    }
}

/// SQLite writes a change to one of these before it is in the database itself.
fn files(path: &Path) -> [Option<Stamp>; 3] {
    ["", "-wal", "-journal"].map(|end| {
        let mut file = path.as_os_str().to_owned();
        file.push(end);
        fs::symlink_metadata(file).ok().as_ref().map(Stamp::new)
    })
}

#[cfg(test)]
mod tests {
    use super::{
        super::testing::{age, files as opened},
        *,
    };

    fn notes(db: &Connection) -> Vec<String> {
        let Ok(mut query) = db.prepare("SELECT text FROM notes ORDER BY rowid") else {
            return Vec::new();
        };
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.flatten().collect()
    }

    #[test]
    fn a_database_is_read_again_only_once_somebody_wrote_to_it() {
        for mode in ["wal", "delete"] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("notes.db");
            let writer = Connection::open(&path).unwrap();
            writer
                .execute_batch(&format!(
                    "PRAGMA journal_mode={mode}; CREATE TABLE notes(text); INSERT INTO notes VALUES ('one')"
                ))
                .unwrap();
            let answers = Answers::default();
            let look = |question: &u8| answers.get(&path, question, notes).unwrap();

            // Written a moment ago, so what it says is not relied on yet.
            opened();
            assert_eq!(look(&1), ["one"]);
            assert_eq!(look(&1), ["one"]);
            assert_eq!(opened(), 2, "{mode}");
            age(folder.path());
            assert_eq!(look(&1), ["one"]);
            assert_eq!(opened(), 1, "{mode}");
            for _ in 0..5 {
                assert_eq!(look(&1), ["one"]);
            }
            assert_eq!(opened(), 0, "{mode}");
            assert_eq!(look(&2), ["one"]);
            assert_eq!(opened(), 1, "{mode}");

            writer
                .execute("INSERT INTO notes VALUES ('two')", [])
                .unwrap();
            assert_eq!(look(&2), ["one", "two"], "{mode}");
        }
    }

    #[test]
    fn an_answer_that_was_refused_is_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("notes.db");
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch("CREATE TABLE notes(text); INSERT INTO notes VALUES ('one')")
            .unwrap();
        age(folder.path());
        let answers = Answers::default();
        // Another program holds the database for itself and then writes nothing.
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert_eq!(
            answers.get(&path, &(), notes).unwrap(),
            Vec::<String>::new()
        );
        writer.execute_batch("ROLLBACK").unwrap();
        assert_eq!(answers.get(&path, &(), notes).unwrap(), ["one"]);
    }
}
