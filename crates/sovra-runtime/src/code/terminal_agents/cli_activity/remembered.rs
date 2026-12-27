//! What each small provider file said when it was last read.
//!
//! A scan runs every few seconds over hundreds of saved sessions, and almost none
//! of them has changed since the last one. One look at the file's size and times
//! replaces opening, reading and parsing it again. Only the few checked fields a
//! caller keeps are held here, never a line of a conversation.
use super::{File, Path, PathBuf, Uid, file, fs};
use std::{
    collections::HashMap,
    os::unix::fs::MetadataExt as _,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

/// More files than one scan looks at, so a scan never pushes out its own entries.
const MOST: usize = 8192;
/// How long an entry nobody asks for stays once the store is full.
const UNUSED: Duration = Duration::from_secs(60);
/// A file changed this recently may change again within one tick of its clock.
const SETTLED: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    length: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

struct Kept<T> {
    stamp: Stamp,
    used: Instant,
    value: Option<T>,
}

pub(super) struct Remembered<T>(Mutex<HashMap<PathBuf, Kept<T>>>);

impl<T> Default for Remembered<T> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

impl<T: Clone> Remembered<T> {
    /// What `read` makes of the person's own regular file at `path`, called again
    /// only once the file has changed. A file that says nothing is remembered too.
    pub(super) fn get(&self, path: &Path, read: impl FnOnce(File) -> Option<T>) -> Option<T> {
        let info = fs::symlink_metadata(path).ok()?;
        if !info.is_file() || info.uid() != Uid::effective().as_raw() {
            return None;
        }
        let stamp = Stamp {
            device: info.dev(),
            inode: info.ino(),
            length: info.len(),
            modified: (info.mtime(), info.mtime_nsec()),
            changed: (info.ctime(), info.ctime_nsec()),
        };
        let now = Instant::now();
        if let Some(kept) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(path)
            && kept.stamp == stamp
        {
            kept.used = now;
            return kept.value.clone();
        }
        // Read without the lock: a slow disk must not hold up another scan.
        let value = file(path).and_then(read);
        let settled = info.modified().is_ok_and(|at| {
            SystemTime::now()
                .duration_since(at)
                .is_ok_and(|age| age >= SETTLED)
        });
        let mut files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !settled {
            files.remove(path);
            return value;
        }
        if files.len() >= MOST && !files.contains_key(path) {
            files.retain(|_, kept| now.duration_since(kept.used) < UNUSED);
        }
        if files.len() < MOST || files.contains_key(path) {
            files.insert(
                path.to_owned(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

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
