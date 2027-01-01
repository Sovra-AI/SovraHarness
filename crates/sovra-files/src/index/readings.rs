//! How long large files are left alone after they were read, so that one that never stops
//! changing, such as a program's log, is not read whole at every look. Kept in memory
//! only: after a restart each is read once more.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use sovra_core::file_index::reading_rest_ms;

/// A file that changed while it was read is tried again after this part of its rest. A
/// try costs a reading, but none of the work on the text that follows one; and after a
/// whole rest each time, a busy log could stay as it was for hours.
const TRY_AGAIN: u32 = 8;

/// The listed folder's id and the path in it.
type Place = (String, String);

/// When each file may be read again.
#[derive(Debug, Default)]
pub(super) struct Readings(Mutex<HashMap<Place, Instant>>);

fn rest_of(bytes: u64) -> Option<Duration> {
    reading_rest_ms(bytes).map(Duration::from_millis)
}

impl Readings {
    fn lock(&self) -> MutexGuard<'_, HashMap<Place, Instant>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that a file is being read now. A small one is not worth remembering.
    pub(super) fn begin(&self, root_id: &str, path: &str, bytes: u64) {
        if let Some(rest) = rest_of(bytes) {
            self.leave(root_id, path, rest);
        }
    }

    /// Notes that a file could not be read whole because it was changing.
    pub(super) fn interrupted(&self, root_id: &str, path: &str, bytes: u64) {
        if let Some(rest) = rest_of(bytes) {
            self.leave(root_id, path, rest / TRY_AGAIN);
        }
    }

    /// Notes that a scan of this folder ended before it had read all it was about to.
    pub(super) fn forget(&self, root_id: &str) {
        self.lock().retain(|(root, _), _| root != root_id);
    }

    fn leave(&self, root_id: &str, path: &str, rest: Duration) {
        let now = Instant::now();
        let mut readings = self.lock();
        if readings.len() == readings.capacity() {
            // Before it grows: the rests that are over.
            readings.retain(|_, until| *until > now);
        }
        readings.insert((root_id.to_owned(), path.to_owned()), now + rest);
    }

    /// How long a file is still to be left alone; nothing when it may be read. A file that
    /// was emptied or cut short since rests no longer than one of its size.
    pub(super) fn rest(&self, root_id: &str, path: &str, bytes: u64) -> Option<Duration> {
        let longest = rest_of(bytes)?;
        let place = (root_id.to_owned(), path.to_owned());
        let until = *self.lock().get(&place)?;
        until
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .map(|left| left.min(longest))
    }

    /// As if this much time had passed.
    #[cfg(test)]
    pub(super) fn age(&self, by: Duration) {
        for until in self.lock().values_mut() {
            *until = until.checked_sub(by).expect("a time since the start");
        }
    }
}
