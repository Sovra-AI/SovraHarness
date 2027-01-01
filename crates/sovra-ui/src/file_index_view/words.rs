//! What a folder and a file are called on the page, in words a person uses for
//! them. Nothing here draws or asks for anything.

use std::path::{Component, Path};

use gpui_kit::assets::IconName;
use sovra_core::file_index::{
    CatalogEntry, ExtractionState, IndexState, IndexStatus, IndexedRoot, MonitorMode, NO_WORDS,
    NO_WORDS_IN_MEDIA,
    live::{ScanPicture, size_words},
    ontology::{FileKind, classify, group_digits},
};

use crate::projects_view::parts::State;

/// A folder's own name.
pub(super) fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Where a folder is, without its own name and without the part that is the
/// same for everything of this person.
pub(super) fn folder_place(path: &Path) -> String {
    let mut parts: Vec<String> = path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            Component::Prefix(drive) => Some(drive.as_os_str().to_string_lossy().into_owned()),
            Component::RootDir | Component::CurDir | Component::ParentDir => None,
        })
        .collect();
    let homes = parts
        .iter()
        .take(2)
        .position(|part| matches!(part.as_str(), "home" | "Users"));
    if let Some(homes) = homes
        && parts.len() > homes + 1
    {
        parts.drain(..homes + 2);
        if parts.is_empty() {
            return "your home folder".into();
        }
    }
    parts.join(" › ")
}

/// Whether Sovra looks for changes in the folder by itself. Stopping a reading
/// ends that as well, and reading the folder again does not bring it back.
pub(super) fn kept_up(state: &IndexState, root: &IndexedRoot) -> bool {
    root.auto_refresh
        && state
            .monitors
            .get(&root.id)
            .is_none_or(|status| status.mode != MonitorMode::Paused)
}

/// How reading a folder goes, and whether that needs the person's eye. A folder
/// that is not kept up to date says so here, where nothing has to be opened.
pub(super) fn reading(state: &IndexState, root: &IndexedRoot) -> (String, State) {
    let (words, needs) = how_far(state, root);
    let said =
        matches!(root.status, IndexStatus::Scanning | IndexStatus::Pending) || kept_up(state, root);
    if said {
        (words, needs)
    } else {
        (format!("{words}. Updates are paused"), needs)
    }
}

impl super::FileIndexView {
    /// A folder's own name, how reading it goes, and whether that needs the
    /// person's eye: the same words wherever a folder is listed.
    pub(crate) fn in_words(&self, root: &IndexedRoot) -> (String, String, State) {
        let (words, needs) = reading(&self.state, root);
        (folder_name(&root.path), words, needs)
    }
}

fn how_far(state: &IndexState, root: &IndexedRoot) -> (String, State) {
    let progress = &root.progress;
    match root.status {
        IndexStatus::Scanning => (ScanPicture::of(progress).count_line, State::Fine),
        IndexStatus::Pending if !kept_up(state, root) => (
            if root.completed_at.is_none() {
                "Not read yet, because updates are paused"
            } else {
                "Not read again, because updates are paused"
            }
            .into(),
            State::Fine,
        ),
        IndexStatus::Pending => (
            state
                .roots
                .iter()
                .find(|other| other.status == IndexStatus::Scanning)
                .map_or_else(
                    || "Waiting to be read".into(),
                    |other| format!("Waiting, {} is read first", folder_name(&other.path)),
                ),
            State::Fine,
        ),
        IndexStatus::Ready => {
            let read = progress.indexed.saturating_add(progress.reused);
            let mut words = match read {
                0 => "Read".to_owned(),
                count => format!("Read, {}", files(count)),
            };
            if progress.failed > 0 {
                words = format!("{words}. {} could not be read", files(progress.failed));
            }
            (words, State::Fine)
        }
        // The person asked for it, so nothing is wrong.
        IndexStatus::Cancelled => ("Reading was stopped".into(), State::Fine),
        IndexStatus::Interrupted => ("Reading was cut short".into(), State::Failed),
        IndexStatus::Failed => ("Could not be read to the end".into(), State::Failed),
    }
}

pub(super) fn files(count: u64) -> String {
    format!(
        "{} {}",
        group_digits(count),
        if count == 1 { "file" } else { "files" }
    )
}

/// What became of the files the last time the folder was read.
pub(super) fn last_reading(root: &IndexedRoot) -> Option<String> {
    let progress = &root.progress;
    let parts: Vec<String> = [
        (progress.indexed, "new or changed"),
        (progress.reused, "the same as before"),
        (progress.skipped, "left out"),
        (progress.failed, "could not be read"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| format!("{} {what}", group_digits(count)))
    .collect();
    (!parts.is_empty()).then(|| format!("Last time: {}.", parts.join(" · ")))
}

/// How a folder is kept up to date, for the line under that choice.
pub(super) fn updates(root: &IndexedRoot, mode: Option<MonitorMode>) -> &'static str {
    match mode {
        Some(MonitorMode::Native) => {
            "Sovra notices a change as it happens, and looks through the folder now and then."
        }
        Some(MonitorMode::Periodic) => "Sovra looks for changes now and then.",
        None if root.auto_refresh => "Sovra is about to start looking for changes.",
        Some(MonitorMode::Paused) | None => {
            "Paused. What was read stays, and a change in a file is not noticed."
        }
    }
}

pub(super) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The folders inside the chosen one that a file lies in; empty for the top.
pub(super) fn file_place(path: &str) -> String {
    let name = file_name(path).len();
    path[..path.len() - name]
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" › ")
}

/// How much of a file Sovra could read.
pub(super) fn how_much(extraction: ExtractionState) -> &'static str {
    match extraction {
        ExtractionState::Text => "Read",
        ExtractionState::PartialText => "Partly read",
        ExtractionState::MetadataOnly => "Only its name and size are known",
        ExtractionState::Failed => "Could not be read",
    }
}

/// The name of a kind of file when it stands alone, such as "Photo".
fn kind_name(kind: FileKind) -> String {
    let word = kind.concept().singular;
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

/// "Document · 12 KB · Partly read".
pub(super) fn file_line(entry: &CatalogEntry) -> String {
    let mut parts = vec![kind_name(classify(entry.mime_type.as_deref(), &entry.path))];
    parts.extend(entry.byte_size.map(size_words));
    if entry.extraction != ExtractionState::Text {
        parts.push(how_much(entry.extraction).into());
    }
    parts.join(" · ")
}

pub(super) fn file_icon(entry: &CatalogEntry) -> IconName {
    super::live::kind_icon(classify(entry.mime_type.as_deref(), &entry.path))
}

/// What there is to know about how a file was read. The note is kept with each
/// file, so the ones an older Sovra read still have the words it used.
pub(super) fn noted(note: &str) -> String {
    if note.starts_with("No searchable text was extracted from this media file.") {
        return NO_WORDS_IN_MEDIA.to_owned();
    }
    if note.starts_with("No readable document text was decoded.")
        || note.starts_with("No searchable text was extracted.")
    {
        return NO_WORDS.to_owned();
    }
    if note.starts_with("Permission denied (os error") {
        return "Sovra is not allowed to open this. On your computer, allow it to be read, then read the folder again.".to_owned();
    }
    let old = note.starts_with("Complete ") && note.contains(" source text indexed in blocks.");
    if !old {
        return note.to_owned();
    }
    let mut words = String::from("Read in full.");
    if note.contains("Encoding inferred") {
        words.push_str(" Sovra worked out by itself how its letters are stored, so look at the words if some letters seem wrong.");
    }
    words.push_str(
        " Web pages and files with code are shown as they are written, and nothing in them is run.",
    );
    words
}

/// The start of some wording, on one line.
pub(super) fn beginning(wording: &str) -> String {
    const LONGEST: usize = 90;
    let words = wording.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= LONGEST {
        return words;
    }
    let cut: String = words.chars().take(LONGEST).collect();
    format!("{}…", cut.trim_end())
}

pub(super) fn lines(start: u32, end: u32) -> String {
    if start == end {
        format!("line {start}")
    } else {
        format!("lines {start}–{end}")
    }
}

/// The day something was read or changed, on the person's own clock.
pub(super) fn day(zone: &sovra_core::LocalZone, unix_seconds: u64) -> String {
    let at = i64::try_from(unix_seconds)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000);
    zone.day_words(sovra_core::Timestamp(at))
}

#[cfg(test)]
mod tests {
    use super::super::tests::root;
    use super::*;

    #[test]
    fn a_folder_is_named_by_itself_and_its_place_leaves_out_the_home_folder() {
        for (path, name, place) in [
            (
                "/home/ann/Documents/Work/Recipes",
                "Recipes",
                "Documents › Work",
            ),
            ("/Users/ann/Letters", "Letters", "your home folder"),
            ("/media/stick/Photos", "Photos", "media › stick"),
            ("/home/ann", "ann", "home"),
            ("/", "/", ""),
        ] {
            assert_eq!(folder_name(Path::new(path)), name, "{path}");
            assert_eq!(folder_place(Path::new(path)), place, "{path}");
        }
    }

    #[test]
    fn how_reading_goes_is_said_in_plain_words() {
        let mut state = IndexState::default();
        let mut folder = root();
        folder.path = "/home/ann/Recipes".into();
        let said = |state: &IndexState, folder: &IndexedRoot| reading(state, folder).0;
        folder.progress.reused = 298;
        folder.progress.indexed = 2;
        assert_eq!(said(&state, &folder), "Read, 300 files");
        folder.progress.failed = 2;
        assert_eq!(
            said(&state, &folder),
            "Read, 300 files. 2 files could not be read"
        );
        let mut first = folder.clone();
        first.status = IndexStatus::Scanning;
        first.progress.discovered = 300;
        first.progress.handled = 120;
        first.progress.walk_complete = true;
        assert_eq!(said(&state, &first), "Reading, 120 of 300 files");
        folder.status = IndexStatus::Pending;
        assert_eq!(said(&state, &folder), "Waiting to be read");
        state.roots.push(first);
        assert_eq!(said(&state, &folder), "Waiting, Recipes is read first");
        folder.auto_refresh = false;
        assert!(said(&state, &folder).contains("updates are paused"));
        for (status, word, eye) in [
            (IndexStatus::Cancelled, "stopped", State::Fine),
            (IndexStatus::Interrupted, "cut short", State::Failed),
            (IndexStatus::Failed, "Could not", State::Failed),
        ] {
            folder.status = status;
            let (words, needs) = reading(&state, &folder);
            assert!(words.contains(word), "{words}");
            assert!(words.ends_with(". Updates are paused"), "{words}");
            assert_eq!(needs, eye, "{words}");
        }
    }

    /// Regression: files read by an older Sovra keep the note it wrote then.
    #[test]
    fn a_note_of_an_older_sovra_is_said_in_plain_words() {
        let old = "Complete windows-1252 source text indexed in blocks. Encoding inferred from byte patterns; check the saved text if characters look wrong. Markup and structured files are searchable as source, without rendering or executing them.";
        let words = noted(old);
        for word in [
            "indexed",
            "blocks",
            "source",
            "rendering",
            "executing",
            "byte",
        ] {
            assert!(!words.contains(word), "{words}");
        }
        assert!(words.starts_with("Read in full."), "{words}");
        assert!(words.contains("letters"), "{words}");
        let sure = noted(
            "Complete UTF-8 source text indexed in blocks. Markup and structured files are searchable as source, without rendering or executing them.",
        );
        assert!(!sure.contains("letters"), "{sure}");
        for (old, today) in [
            (
                "No readable document text was decoded. Its filename and size remain in the file list.",
                NO_WORDS,
            ),
            ("No searchable text was extracted.", NO_WORDS),
            (
                "No searchable text was extracted from this media file. Its filename is searchable.",
                NO_WORDS_IN_MEDIA,
            ),
        ] {
            assert_eq!(noted(old), today);
        }
        assert!(!noted("Permission denied (os error 13)").contains("os error"));
        let other = "The second slide could not be decoded.";
        assert_eq!(noted(other), other);
    }

    #[test]
    fn a_file_is_said_by_kind_and_size_and_never_by_its_technical_type() {
        let mut entry = CatalogEntry {
            root_id: "r".into(),
            root_path: "/chosen".into(),
            file_id: "f".into(),
            path: "Work/Plans/scan.pdf".into(),
            byte_size: Some(12 * 1024),
            mime_type: Some("application/pdf".into()),
            content_digest: None,
            observed_at: None,
            modified_at: None,
            created_at: None,
            extraction: ExtractionState::PartialText,
            note: None,
            first_passage: None,
            passage_count: 0,
        };
        let words = file_line(&entry);
        assert!(words.ends_with(" · 12 KB · Partly read"), "{words}");
        assert!(!words.contains('/') && !words.contains("bytes"), "{words}");
        entry.extraction = ExtractionState::Text;
        entry.byte_size = None;
        assert!(!file_line(&entry).contains('·'));
        assert_eq!(file_name(&entry.path), "scan.pdf");
        assert_eq!(file_place(&entry.path), "Work › Plans");
        assert_eq!(file_place("keep.txt"), "");
    }

    #[test]
    fn long_wording_is_cut_between_letters() {
        let long = "ä ".repeat(200);
        let start = beginning(&long);
        assert!(start.ends_with('…') && start.chars().count() <= 91);
        assert_eq!(beginning(" two\n  words "), "two words");
        assert_eq!(lines(3, 3), "line 3");
    }
}
