//! What a folder and a file are called on the page, in words a person uses for
//! them. Nothing here draws or asks for anything.

use std::path::{Component, Path};

use gpui_kit::assets::IconName;
use sovra_core::file_index::{
    CatalogEntry, ExtractionState, IndexState, IndexStatus, IndexedRoot, MonitorMode,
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

/// How reading a folder goes, and whether that needs the person's eye.
pub(super) fn reading(state: &IndexState, root: &IndexedRoot) -> (String, State) {
    let progress = &root.progress;
    match root.status {
        IndexStatus::Scanning => (ScanPicture::of(progress).count_line, State::Fine),
        IndexStatus::Pending if !root.auto_refresh => (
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
        IndexStatus::Cancelled => ("Reading was stopped".into(), State::Failed),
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
        for (status, word) in [
            (IndexStatus::Cancelled, "stopped"),
            (IndexStatus::Interrupted, "cut short"),
            (IndexStatus::Failed, "Could not"),
        ] {
            folder.status = status;
            let (words, needs) = reading(&state, &folder);
            assert!(words.contains(word), "{words}");
            assert_eq!(needs, State::Failed);
        }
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
