//! Sovra's own record of the file actions it has started and finished, one
//! small file for each key, kept in a private folder of Sovra's and never in
//! a folder a workflow names.
//!
//! A folder cannot be asked whether a key was already carried out. This
//! record can. It is written and on the disk **before** the first change a
//! call makes, and again when the call has finished, so afterwards there are
//! four things it can say:
//!
//! - nothing: no call with this key ever got as far as changing anything;
//! - writing: a call was writing a file under the working name that stands in
//!   the record, and nothing has the file's own name yet. All there can be is
//!   that part of a file;
//! - started: a call was about to change something, and the folder itself
//!   must be looked at to see how far it got;
//! - done: the call finished, and this is what it gave back.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sovra_core::Timestamp;
use sovra_core::workflow_files::record_may_go;
use sovra_core::workflows::{RepeatKey, Value};

use super::is_working_name;

/// How long ago the file at `path` was last written, in milliseconds before
/// `now`. `None` when the disk does not say.
fn age_ms(path: &Path, now: Timestamp) -> Option<i64> {
    let written = fs::metadata(path).ok()?.modified().ok()?;
    let written = i64::try_from(written.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()?;
    Some(now.0.saturating_sub(written))
}

/// The form this file writes. A record of any other form is not read.
const VERSION: u32 = 1;
/// Far more than a record holds: a name, a mark and a small result.
const MAX_RECORD_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stage {
    /// Written down before the first byte of a working file, with its name.
    Writing,
    Started,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Record {
    version: u32,
    /// The action the key was used for. A key is made from its step, so one
    /// that turns up under another action is not this call's record.
    pub(super) action: String,
    pub(super) stage: Stage,
    /// The mark of the file the call was working on, once it was known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fingerprint: Option<String>,
    /// The name of the file the call was writing, until it has the file's own
    /// name. Only what is named here is ever taken for this call's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) working: Option<String>,
    /// What the call gave back, once it had finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) result: Option<Value>,
}

impl Record {
    pub(super) fn writing(action: &str, working: &str) -> Self {
        Self {
            version: VERSION,
            action: action.to_owned(),
            stage: Stage::Writing,
            fingerprint: None,
            working: Some(working.to_owned()),
            result: None,
        }
    }

    pub(super) fn started(
        action: &str,
        fingerprint: Option<String>,
        working: Option<&str>,
    ) -> Self {
        Self {
            version: VERSION,
            action: action.to_owned(),
            stage: Stage::Started,
            fingerprint,
            working: working.map(str::to_owned),
            result: None,
        }
    }

    /// The same record, naming `working` as the file that was being written.
    pub(super) fn with_working(self, working: String) -> Self {
        Self {
            working: Some(working),
            ..self
        }
    }

    pub(super) fn done(action: &str, fingerprint: Option<String>, result: Value) -> Self {
        Self {
            version: VERSION,
            action: action.to_owned(),
            stage: Stage::Done,
            fingerprint,
            working: None,
            result: Some(result),
        }
    }
}

#[derive(Debug)]
pub(super) struct Records {
    folder: PathBuf,
}

impl Records {
    pub(super) const fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// Makes the folder when it is not there, for the person alone from the
    /// first moment.
    fn make_folder(&self) -> io::Result<()> {
        let mut folder = fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            folder.mode(0o700);
        }
        folder.create(&self.folder)
    }

    /// Lets nobody but the person into a folder that is there: which actions
    /// ran, and on what, is their own business. A folder that is not there is
    /// no fault.
    ///
    /// Windows is left as it is: a folder there has the rights of the one it
    /// is in, and Sovra's own is inside the person's.
    pub(super) fn keep_private(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            match fs::set_permissions(&self.folder, fs::Permissions::from_mode(0o700)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                set => set?,
            }
        }
        Ok(())
    }

    fn file(&self, key: &RepeatKey, ending: &str) -> PathBuf {
        // A key is a hash written in hex, so it is a safe name as it is.
        self.folder.join(format!("{key}.{ending}"))
    }

    /// The record for `key`, or `None` when no call with it ever got as far
    /// as changing anything. A record that is there and cannot be read is an
    /// error: it must never be taken for "nothing".
    pub(super) fn read(&self, key: &RepeatKey) -> io::Result<Option<Record>> {
        Self::read_at(&self.file(key, "json"))
    }

    fn read_at(path: &Path) -> io::Result<Option<Record>> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut text = String::new();
        file.take(MAX_RECORD_BYTES + 1).read_to_string(&mut text)?;
        let record: Record = serde_json::from_str(&text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if record.version != VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a record of another form",
            ));
        }
        // What stands here may be removed from a person's folder, so it is
        // never any name but one of Sovra's own.
        if record
            .working
            .as_deref()
            .is_some_and(|name| !is_working_name(name))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a working file with a name that is not Sovra's",
            ));
        }
        Ok(Some(record))
    }

    /// Writes `record` for `key` and waits until it is on the disk. The whole
    /// record replaces the one before in one step, so a crash leaves the old
    /// record or the new one.
    pub(super) fn write(&self, key: &RepeatKey, record: &Record) -> io::Result<()> {
        self.make_folder()?;
        self.keep_private()?;
        let text = serde_json::to_vec(record)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let working = self.file(key, "tmp");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let written = options.open(&working).and_then(|mut file| {
            file.write_all(&text)?;
            file.sync_all()
        });
        if let Err(error) = written.and_then(|()| fs::rename(&working, self.file(key, "json"))) {
            let _ = fs::remove_file(&working);
            return Err(error);
        }
        // The new name must outlast a power cut too, where a folder can be
        // asked for that.
        #[cfg(unix)]
        fs::File::open(&self.folder)?.sync_all()?;
        Ok(())
    }

    /// Clears away the records of calls that finished long ago, and says how
    /// many went. The rule is the core's ([`record_may_go`]): only a record
    /// marked done, and only once it is older than any run can be. A record
    /// of a call that was writing or had started and never said it finished
    /// is never cleared, nor is one that cannot be read: each may be the only
    /// sign that something was changed.
    ///
    /// A record's age is taken from when its file was last written, measured
    /// against `now`.
    pub(super) fn clear_old(&self, now: Timestamp) -> usize {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return 0;
        };
        let mut cleared = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ending| ending != "json") {
                continue;
            }
            let Some(age_ms) = age_ms(&path, now) else {
                continue;
            };
            let Ok(Some(record)) = Self::read_at(&path) else {
                continue;
            };
            if record_may_go(record.stage == Stage::Done, age_ms) && fs::remove_file(&path).is_ok()
            {
                cleared += 1;
            }
        }
        cleared
    }

    /// Removes the record for `key`: the call it was written for is known to
    /// have changed nothing.
    pub(super) fn forget(&self, key: &RepeatKey) -> io::Result<()> {
        match fs::remove_file(self.file(key, "json")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::group::ContentHash;

    use super::*;

    fn key(byte: u8) -> RepeatKey {
        RepeatKey(ContentHash([byte; 32]))
    }

    #[test]
    fn a_record_is_nothing_then_started_then_done_and_can_be_forgotten() {
        let scratch = tempfile::tempdir().unwrap();
        let records = Records::new(scratch.path().join("deep").join("records"));
        assert_eq!(records.read(&key(1)).unwrap(), None);

        let started = Record::started("files.copy", Some("b3-1-aa".to_owned()), None);
        records.write(&key(1), &started).unwrap();
        assert_eq!(records.read(&key(1)).unwrap(), Some(started));
        // Another key has its own record.
        assert_eq!(records.read(&key(2)).unwrap(), None);

        let done = Record::done(
            "files.copy",
            Some("b3-1-aa".to_owned()),
            Value::record([("file", Value::text("a.pdf"))]),
        );
        records.write(&key(1), &done).unwrap();
        assert_eq!(records.read(&key(1)).unwrap(), Some(done));
        // Nothing but the record itself is left in the folder.
        let names: Vec<String> = fs::read_dir(scratch.path().join("deep").join("records"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, [format!("{}.json", key(1))]);

        records.forget(&key(1)).unwrap();
        assert_eq!(records.read(&key(1)).unwrap(), None);
        // Forgetting what is not there is not an error.
        records.forget(&key(1)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_records_are_private_to_the_person() {
        use std::os::unix::fs::PermissionsExt as _;
        let scratch = tempfile::tempdir().unwrap();
        let folder = scratch.path().join("records");
        let records = Records::new(folder.clone());
        records
            .write(&key(3), &Record::started("files.move", None, None))
            .unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join(format!("{}.json", key(3)))), 0o600);

        // One that others could look into is closed to them again, when Sovra
        // starts and at the next record, whichever comes first.
        let open = || fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        open();
        records.keep_private().unwrap();
        assert_eq!(mode(&folder), 0o700);
        open();
        records
            .write(&key(4), &Record::started("files.move", None, None))
            .unwrap();
        assert_eq!(mode(&folder), 0o700);
        // Nothing is made just to be closed.
        let nowhere = scratch.path().join("nowhere");
        Records::new(nowhere.clone()).keep_private().unwrap();
        assert!(!nowhere.exists());
    }

    #[test]
    fn a_record_that_cannot_be_read_is_never_taken_for_no_record() {
        let scratch = tempfile::tempdir().unwrap();
        let records = Records::new(scratch.path().to_path_buf());
        let path = scratch.path().join(format!("{}.json", key(4)));
        for damaged in [
            "",
            "{",
            "{\"version\":2,\"action\":\"files.copy\",\"stage\":\"done\"}",
            "{\"version\":1,\"action\":\"files.copy\",\"stage\":\"half\"}",
            "{\"version\":1,\"action\":\"files.copy\",\"stage\":\"writing\",\
             \"working\":\"thesis.txt\"}",
        ] {
            fs::write(&path, damaged).unwrap();
            let error = records.read(&key(4)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{damaged:?}");
        }
    }
}
