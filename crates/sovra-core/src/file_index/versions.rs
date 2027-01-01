//! What one file said each time it was read, for a person looking at that file.
//! Late replies cannot bring back a file that was closed or whose folder was removed.

use super::{
    ExtractionState, FileHistory, FileHistoryQuery, HistoryPassageRef, IndexCommand, IndexError,
    IndexPassage, ObservedPresence,
};

/// One reading of a file. Readings that found the same wording count as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileVersion {
    pub read_on: u64,
    pub byte_size: Option<u64>,
    pub modified_at: Option<u64>,
    pub extraction: ExtractionState,
    /// False when Sovra looked for the file here and it was not there.
    pub present: bool,
    /// The same for two readings that found the same contents.
    pub contents: Option<String>,
    pub parts: u64,
    /// Where its saved wording starts, when there is any.
    pub first: Option<HistoryPassageRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionPage {
    pub file_id: String,
    /// Newest first.
    pub versions: Vec<FileVersion>,
    pub next_before: Option<u64>,
}

impl From<FileHistory> for VersionPage {
    fn from(history: FileHistory) -> Self {
        let mut versions: Vec<FileVersion> = Vec::new();
        for seen in history.observations {
            let version = FileVersion {
                read_on: seen.basis.observed_at.unwrap_or(seen.basis.recorded_at),
                byte_size: seen.byte_size,
                modified_at: seen.modified_at,
                extraction: seen.extraction,
                present: seen.presence == ObservedPresence::Present,
                contents: seen.representation.as_ref().map(|r| r.version_id.clone()),
                parts: seen
                    .representation
                    .as_ref()
                    .map_or(0, |r| r.extracted_passages),
                first: seen.representation.and_then(|r| r.first_passage),
            };
            push(&mut versions, version);
        }
        Self {
            file_id: history.file_id,
            versions,
            next_before: history.next_before,
        }
    }
}

/// A file that was only moved, or looked at again, still says the same. The older
/// reading stands, because that is when the wording was first seen.
fn push(versions: &mut Vec<FileVersion>, version: FileVersion) {
    match versions.last_mut() {
        Some(newer) if newer.present && version.present && newer.contents == version.contents => {
            *newer = version;
        }
        _ => versions.push(version),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VersionsState {
    /// The file whose readings are shown: its folder and its own ID.
    file: Option<(String, String)>,
    pub versions: Vec<FileVersion>,
    pub next_before: Option<u64>,
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
    pub reading: Option<HistoryPassageRef>,
    pub text: Option<IndexPassage>,
    pub text_error: Option<String>,
    request_id: u64,
    text_id: u64,
}

impl VersionsState {
    pub fn shows(&self, root_id: &str, file_id: &str) -> bool {
        self.file
            .as_ref()
            .is_some_and(|(root, file)| root == root_id && file == file_id)
    }

    pub fn open(&mut self, root_id: &str, file_id: &str) -> IndexCommand {
        self.close();
        self.file = Some((root_id.to_owned(), file_id.to_owned()));
        self.ask(None)
    }

    /// Older readings than the ones shown, or the same request once more.
    pub fn more(&mut self) -> Option<IndexCommand> {
        if self.file.is_none() || self.loading || (self.loaded && self.next_before.is_none()) {
            return None;
        }
        Some(self.ask(self.next_before))
    }

    fn ask(&mut self, before: Option<u64>) -> IndexCommand {
        self.request_id = self.request_id.saturating_add(1);
        self.loading = true;
        self.error = None;
        let (root_id, file_id) = self.file.clone().expect("a file is set before asking");
        IndexCommand::FileVersions {
            request_id: self.request_id,
            query: FileHistoryQuery {
                root_id,
                file_id: Some(file_id),
                before,
                ..FileHistoryQuery::default()
            },
        }
    }

    pub fn read(&mut self, reference: HistoryPassageRef) -> IndexCommand {
        self.close_text();
        self.reading = Some(reference.clone());
        IndexCommand::ReadVersion {
            request_id: self.text_id,
            reference,
        }
    }

    pub fn close_text(&mut self) {
        self.text_id = self.text_id.saturating_add(1);
        self.reading = None;
        self.text = None;
        self.text_error = None;
    }

    pub fn close(&mut self) {
        self.request_id = self.request_id.saturating_add(1);
        self.file = None;
        self.versions.clear();
        self.next_before = None;
        self.loading = false;
        self.loaded = false;
        self.error = None;
        self.close_text();
    }

    pub(super) fn finish(&mut self, id: u64, result: &Result<VersionPage, IndexError>) {
        if id != self.request_id || !self.loading {
            return;
        }
        self.loading = false;
        match result {
            Ok(page) => {
                self.loaded = true;
                for version in &page.versions {
                    push(&mut self.versions, version.clone());
                }
                self.next_before = page.next_before;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub(super) fn finish_reading(
        &mut self,
        id: u64,
        result: &Result<(HistoryPassageRef, IndexPassage), IndexError>,
    ) {
        if id != self.text_id || self.text.is_some() {
            return;
        }
        match result {
            Ok((reference, passage)) if self.reading.as_ref() == Some(reference) => {
                self.text = Some(passage.clone());
            }
            Ok(_) => {
                self.text_error = Some("Sovra found other wording than you asked for.".into());
            }
            Err(error) => self.text_error = Some(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::{
        IndexEvent, IndexProgress, IndexState, IndexStatus, IndexedRoot, PassageRef, ScanOptions,
    };

    fn version(read_on: u64, contents: &str) -> FileVersion {
        FileVersion {
            read_on,
            byte_size: Some(read_on),
            modified_at: None,
            extraction: ExtractionState::Text,
            present: true,
            contents: Some(contents.into()),
            parts: 1,
            first: Some(HistoryPassageRef {
                root_id: "r".into(),
                file_id: "f".into(),
                observation: read_on,
                ordinal: 0,
            }),
        }
    }

    fn page(versions: Vec<FileVersion>, next_before: Option<u64>) -> VersionPage {
        VersionPage {
            file_id: "f".into(),
            versions,
            next_before,
        }
    }

    fn id(command: &IndexCommand) -> u64 {
        match command {
            IndexCommand::FileVersions { request_id, .. }
            | IndexCommand::ReadVersion { request_id, .. } => *request_id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn readings_with_the_same_wording_are_one_and_older_pages_join_on() {
        let mut state = VersionsState::default();
        let first = id(&state.open("r", "f"));
        assert!(state.shows("r", "f") && !state.shows("r", "other"));
        state.finish(
            first,
            &Ok(page(vec![version(9, "new"), version(7, "old")], Some(7))),
        );
        let older = state.more().unwrap();
        assert!(matches!(
            &older,
            IndexCommand::FileVersions { query, .. } if query.before == Some(7)
        ));
        // The older page starts with the wording the newer page ended with.
        state.finish(
            id(&older),
            &Ok(page(vec![version(5, "old"), version(3, "first")], None)),
        );
        assert_eq!(
            state.versions.iter().map(|v| v.read_on).collect::<Vec<_>>(),
            [9, 5, 3]
        );
        assert!(state.more().is_none(), "there is nothing older");
    }

    #[test]
    fn a_closed_file_takes_no_late_reply_and_a_failed_one_can_be_asked_again() {
        let mut state = VersionsState::default();
        let late = id(&state.open("r", "f"));
        state.close();
        state.finish(late, &Ok(page(vec![version(1, "a")], None)));
        assert!(state.versions.is_empty() && !state.loaded);

        let failed = id(&state.open("r", "f"));
        state.finish(failed, &Err(IndexError("Busy.".into())));
        assert_eq!(state.error.as_deref(), Some("Busy."));
        let again = state.more().expect("a failed request can be tried again");
        state.finish(id(&again), &Ok(page(vec![version(1, "a")], None)));
        assert!(state.loaded && state.error.is_none());

        let wanted = version(1, "a").first.unwrap();
        let reading = id(&state.read(wanted.clone()));
        state.close_text();
        let passage = IndexPassage {
            reference: PassageRef {
                root_id: "r".into(),
                file_id: "f".into(),
                version_id: "a".into(),
                ordinal: 0,
            },
            path: "notes.txt".into(),
            text: "first".into(),
            start_line: 1,
            end_line: 1,
            mime_type: "text/plain".into(),
            note: None,
            observed_at: 1,
            modified_at: None,
        };
        state.finish_reading(reading, &Ok((wanted.clone(), passage.clone())));
        assert!(state.text.is_none());
        let reading = id(&state.read(wanted.clone()));
        state.finish_reading(reading, &Ok((wanted, passage)));
        assert_eq!(state.text.as_ref().unwrap().text, "first");
    }

    #[test]
    fn removing_the_folder_closes_its_earlier_versions() {
        let root = IndexedRoot {
            id: "r".into(),
            path: "/chosen".into(),
            status: IndexStatus::Ready,
            progress: IndexProgress::default(),
            issues: vec![],
            completed_at: Some(1),
            auto_refresh: false,
            scan_options: ScanOptions::default(),
            train_ok: false,
        };
        let mut state = IndexState::default();
        state.apply(&IndexEvent::Roots(vec![root]));
        let asked = id(&state.versions.open("r", "f"));
        state.apply(&IndexEvent::Roots(vec![]));
        state.apply(&IndexEvent::FileVersions {
            request_id: asked,
            result: Ok(page(vec![version(1, "a")], None)),
        });
        assert!(state.versions.versions.is_empty());
        assert!(!state.versions.shows("r", "f"));
    }
}
