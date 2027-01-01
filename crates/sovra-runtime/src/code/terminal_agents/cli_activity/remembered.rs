//! What each small provider file said when it was last read.
//!
//! A scan runs every few seconds over hundreds of saved sessions, and almost none
//! of them has changed since the last one. One look at the file's size and times
//! replaces opening, reading and parsing it again. Only the few checked fields a
//! caller keeps are held here, never a line of a conversation.
use super::{super::stamp::Stamp, File, Path, Uid, file, fs};
use std::{
    collections::HashMap,
    ffi::OsString,
    os::unix::fs::MetadataExt as _,
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// More files than one scan looks at, so a scan never pushes out its own entries.
const MOST: usize = 8192;
/// How long an entry nobody asks for stays once the store is full.
const UNUSED: Duration = Duration::from_secs(60);

struct Kept<T> {
    stamp: Stamp,
    used: Instant,
    value: Option<T>,
}

struct Files<T> {
    /// By the letters of the path: a `Path` is taken apart each time it is looked up.
    kept: HashMap<OsString, Kept<T>>,
    /// When entries nobody asks for were last looked for.
    swept: Option<Instant>,
}

pub(in crate::code::terminal_agents) struct Remembered<T>(Mutex<Files<T>>);

impl<T> Default for Remembered<T> {
    fn default() -> Self {
        Self(Mutex::new(Files {
            kept: HashMap::new(),
            swept: None,
        }))
    }
}

impl<T: Clone> Remembered<T> {
    /// What `read` makes of the person's own regular file at `path`, called again
    /// only once the file has changed. A file that says nothing is remembered too.
    pub(super) fn get(&self, path: &Path, read: impl FnOnce(File) -> Option<T>) -> Option<T> {
        self.get_opened(path, file, read)
    }

    /// The same for a file that `open` looks at more closely than [`file`] does. A
    /// file that could not be opened is tried again next time.
    pub(in crate::code::terminal_agents) fn get_opened(
        &self,
        path: &Path,
        open: impl FnOnce(&Path) -> Option<File>,
        read: impl FnOnce(File) -> Option<T>,
    ) -> Option<T> {
        self.look(path, false, || open(path).map(read))
    }

    /// `read` says nothing at all when it has to be asked again next time.
    fn look(
        &self,
        path: &Path,
        folder: bool,
        read: impl FnOnce() -> Option<Option<T>>,
    ) -> Option<T> {
        let info = fs::symlink_metadata(path).ok()?;
        let right = if folder {
            info.is_dir()
        } else {
            info.is_file()
        };
        if !right || info.uid() != Uid::effective().as_raw() {
            return None;
        }
        let stamp = Stamp::new(&info);
        let settled = stamp.settled();
        let now = Instant::now();
        if let Some(kept) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kept
            .get_mut(path.as_os_str())
            && kept.stamp == stamp
        {
            kept.used = now;
            return kept.value.clone();
        }
        // Read without the lock: a slow disk must not hold up another scan.
        let value = read()?;
        let mut files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !settled {
            files.kept.remove(path.as_os_str());
            return value;
        }
        if files.kept.len() >= MOST
            && !files.kept.contains_key(path.as_os_str())
            && files
                .swept
                .is_none_or(|at| now.duration_since(at) >= UNUSED)
        {
            files.swept = Some(now);
            files
                .kept
                .retain(|_, kept| now.duration_since(kept.used) < UNUSED);
        }
        if files.kept.len() < MOST || files.kept.contains_key(path.as_os_str()) {
            files.kept.insert(
                path.as_os_str().to_owned(),
                Kept {
                    stamp,
                    used: now,
                    value: value.clone(),
                },
            );
        }
        value
    }
}

/// The most names that are taken from one folder.
const NAMES: usize = 4096;

/// The names in the person's own folder at `path`, in the order of the disk. They are
/// listed again only once one came or went: that is what a folder's times say.
pub(super) fn names(path: &Path) -> Arc<Vec<OsString>> {
    static FOLDERS: LazyLock<Remembered<Arc<Vec<OsString>>>> = LazyLock::new(Remembered::default);
    FOLDERS
        .look(path, true, || {
            let entries = fs::read_dir(path).ok()?;
            let names = entries.take(NAMES).flatten().map(|entry| entry.file_name());
            Some(Some(Arc::new(names.collect())))
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read as _, Write as _},
        time::SystemTime,
    };

    fn text(mut file: File) -> Option<String> {
        let mut text = String::new();
        file.read_to_string(&mut text).ok()?;
        (!text.is_empty()).then_some(text)
    }

    fn age(path: &Path, seconds: u64) {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn a_file_is_read_again_only_once_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one.json");
        fs::write(&path, "first").unwrap();
        age(&path, 60);
        let kept = Remembered::default();
        assert_eq!(kept.get(&path, text).as_deref(), Some("first"));
        assert_eq!(
            kept.get(&path, |_| panic!("an unchanged file was read again")),
            Some("first".to_owned())
        );
        File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b" and more")
            .unwrap();
        assert_eq!(kept.get(&path, text).as_deref(), Some("first and more"));
    }

    #[test]
    fn a_folder_is_listed_again_once_a_name_came_or_went() {
        let dir = tempfile::tempdir().unwrap();
        let listed = || {
            let mut found = names(dir.path()).to_vec();
            found.sort();
            found
        };
        assert_eq!(listed(), Vec::<OsString>::new());
        for name in ["a", "b"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        assert_eq!(listed(), ["a", "b"]);
        File::open(dir.path())
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        let first = names(dir.path());
        assert!(Arc::ptr_eq(&first, &names(dir.path())));
        fs::rename(dir.path().join("b"), dir.path().join("c")).unwrap();
        assert_eq!(listed(), ["a", "c"]);
        fs::remove_file(dir.path().join("a")).unwrap();
        assert_eq!(listed(), ["c"]);
        assert!(names(&dir.path().join("c")).is_empty());
    }

    #[test]
    fn a_file_still_being_written_is_never_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("busy.json");
        fs::write(&path, "now").unwrap();
        let kept = Remembered::default();
        assert_eq!(kept.get(&path, text).as_deref(), Some("now"));
        // Same length, within the same tick of the file system's clock.
        fs::write(&path, "new").unwrap();
        assert_eq!(kept.get(&path, text).as_deref(), Some("new"));
    }

    #[test]
    fn a_file_that_could_not_be_opened_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one.json");
        fs::write(&path, "here").unwrap();
        age(&path, 60);
        let kept = Remembered::default();
        assert_eq!(kept.get_opened(&path, |_| None, text), None);
        assert_eq!(kept.get(&path, text).as_deref(), Some("here"));
    }

    #[test]
    fn a_file_that_says_nothing_is_remembered_and_links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.json");
        fs::write(&path, "").unwrap();
        age(&path, 60);
        let kept = Remembered::default();
        assert_eq!(kept.get(&path, text), None);
        assert_eq!(
            kept.get(&path, |_| panic!("an empty file was read again")),
            None::<String>
        );
        let link = dir.path().join("link.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(kept.get(&link, |_| panic!("a link was followed")), None);
        fs::remove_file(&path).unwrap();
        assert_eq!(kept.get(&path, |_| panic!("a missing file was read")), None);
    }
}
