//! What rewind restores. The adapter stores file bytes by hash; this log only decides
//! which state each file returns to. Changes made by shell commands aren't recorded
//! here; sub-plan 6 snapshots the project before sandboxed commands run.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A file's state before the helper first changed it in a turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Before {
    /// The file didn't exist; rewinding deletes it.
    Missing,
    /// The content's blake3 hash, a key into the adapter's snapshot store.
    Content { hash: String },
}

impl Before {
    /// A stable fingerprint of bytes or an absent path. No file content is kept.
    pub fn of(bytes: Option<&[u8]>) -> Self {
        bytes.map_or(Self::Missing, |bytes| Self::Content {
            hash: blake3::hash(bytes).to_hex().to_string(),
        })
    }
}

/// One checked restoration: replace only the exact state the helper left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreFile {
    pub path: String,
    pub before: Before,
    pub expected: Before,
}

/// Every file first changed during one turn, keyed by project-relative path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub turn: u32,
    pub files: BTreeMap<String, Before>,
}

/// Checkpoints ordered by turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointLog {
    checkpoints: Vec<Checkpoint>,
}

impl CheckpointLog {
    /// Records `path`'s state before an edit in `turn`. Only the first edit of a path
    /// in a turn counts, so a rewind returns to the start of that turn. Returns whether
    /// anything was recorded (the adapter only stores bytes when it was).
    pub fn record(&mut self, turn: u32, path: &str, before: Before) -> bool {
        let at = self
            .checkpoints
            .partition_point(|checkpoint| checkpoint.turn < turn);
        if self
            .checkpoints
            .get(at)
            .is_none_or(|checkpoint| checkpoint.turn != turn)
        {
            self.checkpoints.insert(
                at,
                Checkpoint {
                    turn,
                    files: BTreeMap::new(),
                },
            );
        }
        let files = &mut self.checkpoints[at].files;
        if files.contains_key(path) {
            return false;
        }
        files.insert(path.to_owned(), before);
        true
    }

    /// What to restore so every file is as it was before `turn` began: for each path,
    /// the earliest state recorded at or after `turn`.
    pub fn rewind_to(&self, turn: u32) -> BTreeMap<String, Before> {
        let mut restore = BTreeMap::new();
        for checkpoint in self
            .checkpoints
            .iter()
            .filter(|checkpoint| checkpoint.turn >= turn)
        {
            for (path, before) in &checkpoint.files {
                restore
                    .entry(path.clone())
                    .or_insert_with(|| before.clone());
            }
        }
        restore
    }

    /// Forgets `turn` and later, once a rewind to `turn` has been applied.
    pub fn truncate(&mut self, turn: u32) {
        self.checkpoints.retain(|checkpoint| checkpoint.turn < turn);
    }

    /// Turns that changed files, oldest first; the rewind menu lists these.
    pub fn turns(&self) -> impl Iterator<Item = u32> + '_ {
        self.checkpoints.iter().map(|checkpoint| checkpoint.turn)
    }
}
#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{Before, CheckpointLog};

    fn content(hash: &str) -> Before {
        Before::Content {
            hash: hash.to_owned(),
        }
    }

    #[test]
    fn only_the_first_edit_of_a_file_in_a_turn_is_kept() {
        let mut log = CheckpointLog::default();
        assert!(log.record(1, "a.rs", content("h1")));
        assert!(!log.record(1, "a.rs", content("h2")));
        assert_eq!(
            log.rewind_to(1),
            BTreeMap::from([("a.rs".to_owned(), content("h1"))])
        );
    }

    #[test]
    fn rewinding_restores_the_earliest_state_at_or_after_the_turn() {
        let mut log = CheckpointLog::default();
        log.record(1, "a.rs", content("h1"));
        log.record(2, "a.rs", content("h2"));
        log.record(2, "b.rs", Before::Missing);
        log.record(3, "c.rs", content("h3"));
        assert_eq!(
            log.rewind_to(2),
            BTreeMap::from([
                ("a.rs".to_owned(), content("h2")),
                ("b.rs".to_owned(), Before::Missing),
                ("c.rs".to_owned(), content("h3")),
            ])
        );
        assert_eq!(log.rewind_to(1)["a.rs"], content("h1"));
        assert!(log.rewind_to(4).is_empty());
    }

    #[test]
    fn truncate_forgets_rewound_turns() {
        let mut log = CheckpointLog::default();
        log.record(1, "a.rs", content("h1"));
        log.record(2, "a.rs", content("h2"));
        log.truncate(2);
        assert_eq!(log.turns().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn turns_stay_ordered_when_recorded_out_of_order() {
        let mut log = CheckpointLog::default();
        log.record(3, "a.rs", content("h3"));
        log.record(1, "a.rs", content("h1"));
        assert_eq!(log.turns().collect::<Vec<_>>(), [1, 3]);
        assert_eq!(log.rewind_to(1)["a.rs"], content("h1"));
    }
}
