//! What a session changed, as numbers only: each file with the lines added and
//! taken out, and whether that work is saved. Cheap enough to ask for every
//! session, unlike a review, which reads every changed line.
//!
//! The runtime runs git and hands its output here ([`parse_numstat`],
//! [`listing`]); this module decides what it means. Git cannot say which session
//! changed a file in a folder two sessions share, so [`own`] keeps only the files
//! the session itself is known to have changed and counts the rest.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::board::AgentCard;
use crate::Timestamp;

/// The most files one answer lists; the rest are counted.
pub const MAX_CHANGE_FILES: usize = 200;
/// The least time between two reads while a step that changed a file settles.
pub const SETTLE_GAP_MS: i64 = 3_000;
/// Said when a folder two sessions share holds changes this one is not known to
/// have made.
pub const OTHERS_NOTE: &str = "Some changes here may be another session's";

/// What the counts are measured against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Against {
    /// The folder's last save (commit): everything listed is unsaved.
    LastSave,
    /// For a session in its own copy: where the copy left the project's `branch`.
    Project { branch: String },
    /// The folder keeps no history, so nothing can be counted.
    NoHistory,
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    /// Relative to the session's folder.
    pub path: String,
    pub added: usize,
    pub removed: usize,
    /// It did not exist before.
    pub created: bool,
    /// It is gone.
    pub deleted: bool,
    /// Every change to it is saved (committed) in the session's folder.
    pub saved: bool,
}

/// A session's changes as last read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionChanges {
    pub against: Against,
    /// By path, at most [`MAX_CHANGE_FILES`].
    pub files: Vec<FileStat>,
    /// Changed files that did not fit in `files`.
    pub more: usize,
    /// Changed files with work that is not saved, those in `more` included.
    pub unsaved: usize,
}

/// Files and lines, added up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

impl Totals {
    fn of<'a>(files: impl Iterator<Item = &'a FileStat>) -> Self {
        files.fold(Self::default(), |total, file| Self {
            files: total.files + 1,
            added: total.added.saturating_add(file.added),
            removed: total.removed.saturating_add(file.removed),
        })
    }
}

impl SessionChanges {
    /// Every file, those that did not fit counted as files without lines.
    pub fn totals(&self) -> Totals {
        let mut totals = Totals::of(self.files.iter());
        totals.files = totals.files.saturating_add(self.more);
        totals
    }

    /// Git was read and nothing differs. Not the same as not having looked: that
    /// is no entry at all ([`super::CodeState::changes`]).
    pub fn none_changed(&self) -> bool {
        self.against != Against::NoHistory && self.files.is_empty() && self.more == 0
    }
}

/// One line of `git diff --numstat -z --no-renames`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

/// Reads `git diff --numstat -z --no-renames`: `added<TAB>removed<TAB>path`, each
/// ended by a NUL. A file git does not count lines of (`-<TAB>-`) has none.
pub fn parse_numstat(output: &str) -> Vec<Counted> {
    output
        .split('\0')
        .filter_map(|record| {
            let mut fields = record.splitn(3, '\t');
            let (added, removed, path) = (fields.next()?, fields.next()?, fields.next()?);
            (!path.is_empty()).then(|| Counted {
                path: path.to_owned(),
                added: added.parse().unwrap_or(0),
                removed: removed.parse().unwrap_or(0),
            })
        })
        .collect()
}

/// The lines of a new file's text, as git counts them: a last line without a
/// line end is still a line.
pub fn count_lines(text: &str) -> usize {
    text.lines().count()
}

/// Git's answers put together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<FileStat>,
    pub more: usize,
    pub unsaved: usize,
}

/// Puts git's answers together. `counted` and `statuses` compare the folder with
/// the base (`git diff --numstat` and `--name-status`); `untracked` are new files
/// git does not follow yet, listed with no lines until the caller has read them.
/// `more_new` counts new files the caller did not name, having more of them than
/// fit in an answer. `unsaved` names the files that differ from the folder's last
/// save; `None` when the base is that save, so every file is unsaved.
///
/// A path git both counts and lists as new was saved as taken out and then
/// written again without telling git: it is there, and unsaved. It keeps the
/// lines taken out; the caller reads its lines as for any new file.
pub fn listing(
    counted: Vec<Counted>,
    statuses: &[(char, String)],
    untracked: &[String],
    more_new: usize,
    unsaved: Option<&BTreeSet<String>>,
) -> Listing {
    let is_unsaved = |path: &str| unsaved.is_none_or(|set| set.contains(path));
    // Looked up once for each file: both lists can be tens of thousands long.
    let statuses: BTreeMap<&str, char> = statuses
        .iter()
        .map(|(status, path)| (path.as_str(), *status))
        .collect();
    let new: BTreeSet<&str> = untracked.iter().map(String::as_str).collect();
    let mut files: BTreeMap<String, FileStat> = BTreeMap::new();
    for file in counted {
        let status = statuses.get(file.path.as_str()).copied();
        let written_again = new.contains(file.path.as_str());
        let stat = FileStat {
            // It was in the base when git says it was taken out of it or changed.
            created: status == Some('A') || (written_again && !matches!(status, Some('D' | 'M'))),
            deleted: status == Some('D') && !written_again,
            saved: !written_again && !is_unsaved(&file.path),
            added: file.added,
            removed: file.removed,
            path: file.path.clone(),
        };
        files.insert(file.path, stat);
    }
    // A new file is unsaved by being new, whatever the list of unsaved files says.
    for path in new {
        if !files.contains_key(path) {
            files.insert(
                path.to_owned(),
                FileStat {
                    path: path.to_owned(),
                    added: 0,
                    removed: 0,
                    created: true,
                    deleted: false,
                    saved: false,
                },
            );
        }
    }
    let unsaved = files
        .values()
        .filter(|file| !file.saved)
        .count()
        .saturating_add(more_new);
    let more = files
        .len()
        .saturating_sub(MAX_CHANGE_FILES)
        .saturating_add(more_new);
    Listing {
        files: files.into_values().take(MAX_CHANGE_FILES).collect(),
        more,
        unsaved,
    }
}

/// A session's own part of what git lists for its folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Own {
    pub files: Vec<FileStat>,
    /// Changed files in the folder that are not known to be this session's: say
    /// [`OTHERS_NOTE`] when this is not zero.
    pub others: usize,
    /// Files that did not fit in the answer, when all of it is this session's.
    pub more: usize,
}

impl Own {
    pub fn totals(&self) -> Totals {
        let mut totals = Totals::of(self.files.iter());
        totals.files = totals.files.saturating_add(self.more);
        totals
    }

    /// What to say under the list, if anything.
    pub fn note(&self) -> Option<&'static str> {
        (self.others > 0).then_some(OTHERS_NOTE)
    }
}

/// Another session that is not put away works in the same folder as `card`.
pub fn shares_folder(card: &AgentCard, cards: &[&AgentCard]) -> bool {
    cards
        .iter()
        .any(|other| other.id != card.id && !other.archived && other.folder == card.folder)
}

/// What of `changes` is `card`'s own. Alone in its folder, all of it. In a folder
/// it shares, only the files Sovra saw it change ([`AgentCard::files`]); the rest
/// may be its own too (a command can change files unseen), which is why they are
/// counted and not hidden without a word.
pub fn own(changes: &SessionChanges, card: &AgentCard, cards: &[&AgentCard]) -> Own {
    if !shares_folder(card, cards) {
        return Own {
            files: changes.files.clone(),
            others: 0,
            more: changes.more,
        };
    }
    let files: Vec<FileStat> = changes
        .files
        .iter()
        .filter(|file| card.files.contains(&file.path))
        .cloned()
        .collect();
    Own {
        others: (changes.files.len() - files.len()).saturating_add(changes.more),
        files,
        more: 0,
    }
}

/// Whether to read a session's changes again now, having last asked at `asked`:
/// at most once every [`SETTLE_GAP_MS`], so a run of quick edits is one read.
/// The runtime asks this after each step that changed a file, and before it
/// starts a read over one still under way; a page need not time its own asks.
pub fn due(asked: Option<Timestamp>, now: Timestamp) -> bool {
    asked.is_none_or(|asked| {
        let waited = now.millis().saturating_sub(asked.millis());
        // A clock set back must not stop the reads for good.
        !(0..SETTLE_GAP_MS).contains(&waited)
    })
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
