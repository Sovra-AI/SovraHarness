//! What a file looked like, to tell later whether it changed without opening it.
use std::{
    fs::Metadata,
    os::unix::fs::MetadataExt as _,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// A file changed this recently may change again within one tick of its clock.
const SETTLED: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    device: u64,
    inode: u64,
    length: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    pub(super) fn new(info: &Metadata) -> Self {
        Self {
            device: info.dev(),
            inode: info.ino(),
            length: info.len(),
            modified: (info.mtime(), info.mtime_nsec()),
            changed: (info.ctime(), info.ctime_nsec()),
        }
    }

    /// Whether the next change is sure to give another stamp.
    pub(super) fn settled(&self) -> bool {
        self.still_for(SETTLED)
    }

    /// Whether the file was last written at least `time` ago. A clock that was set
    /// back says no, so the file is read again.
    pub(super) fn still_for(&self, time: Duration) -> bool {
        let (Ok(seconds), Ok(nanos)) = (
            u64::try_from(self.modified.0),
            u32::try_from(self.modified.1),
        ) else {
            return self.modified.0 < 0;
        };
        SystemTime::now()
            .duration_since(UNIX_EPOCH + Duration::new(seconds, nanos))
            .is_ok_and(|age| age >= time)
    }
}
