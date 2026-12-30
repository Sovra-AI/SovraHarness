//! The local recording folders are the catalogue. Reading their metadata
//! discovers files from older builds and never copies media into chat.
use super::{Shared, external, recording_dir};
use sovra_core::projects::{ProjectBook, ProjectEvent, SavedRecording};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::mpsc;

const PARTIAL: &str = "Some recordings couldn’t be listed. Check folder permissions and refresh.";
const MISSING: &str =
    "This recording is missing or has changed. Refresh the list or check the recordings folder.";

/// A single reader coalesces refreshes. A stop that lands during a scan
/// schedules another pass, so an older result cannot replace the latest one.
pub(super) async fn watch(shared: Arc<Shared>, mut requests: mpsc::Receiver<()>) {
    while requests.recv().await.is_some() {
        let mut gate = shared.gate.0.subscribe();
        let Some(book) = gate
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|b| b.clone())
        else {
            return;
        };
        let Some(root) = shared.services.directory.clone() else {
            shared
                .say(ProjectEvent::Recordings {
                    items: vec![],
                    notice: None,
                })
                .await;
            continue;
        };
        let event = match tokio::task::spawn_blocking(move || scan(&root, &book)).await {
            Ok((items, notice)) => ProjectEvent::Recordings { items, notice },
            Err(_) => ProjectEvent::RecordingProblem(PARTIAL.to_owned()),
        };
        shared.say(event).await;
    }
}

pub(in crate::projects) fn scan(
    root: &Path,
    book: &ProjectBook,
) -> (Vec<SavedRecording>, Option<String>) {
    scan_scoped(root, book, None)
}

pub(in crate::projects) fn scan_scoped(
    root: &Path,
    book: &ProjectBook,
    only: Option<&str>,
) -> (Vec<SavedRecording>, Option<String>) {
    let mut items = Vec::new();
    let mut notice = None;
    for project in book.active() {
        if only.is_some_and(|id| project.id != id) {
            continue;
        }
        let dir = match recording_dir(root, &project.id, false) {
            Ok(Some(path)) => path,
            Ok(None) => continue,
            Err(_) => {
                notice = Some(PARTIAL.to_owned());
                continue;
            }
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            notice = Some(PARTIAL.to_owned());
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                notice = Some(PARTIAL.to_owned());
                continue;
            };
            let filename = entry.file_name();
            let Some(name) = filename.to_str() else {
                continue;
            };
            // DirEntry::metadata reports a symlink itself. Do not follow it,
            // descend into capture staging, or read any media during discovery.
            let Ok(meta) = entry.metadata() else {
                notice = Some(PARTIAL.to_owned());
                continue;
            };
            if meta.is_file()
                && let Some(item) = SavedRecording::from_file(&project.id, name, meta.len())
            {
                items.push(item);
            }
        }
    }
    items.sort_unstable_by(|a, b| {
        b.recorded_at
            .cmp(&a.recorded_at)
            .then_with(|| a.project_id.cmp(&b.project_id))
            .then_with(|| a.name.cmp(&b.name))
    });
    (items, notice)
}

/// Open and validate a recording file in place (avoiding check-then-open TOCTOU).
/// Enforces exact generated basename, `O_NOFOLLOW`, regular file, non-executable,
/// single hard link, size limit, and container payload magic.
pub(in crate::projects) fn open_media_file(
    root: &Path,
    id: &str,
    name: &str,
) -> Result<
    (
        fs::File,
        sovra_core::projects::RecordingSource,
        u64,
        PathBuf,
    ),
    String,
> {
    use std::io::Seek as _;
    let (source, _) = SavedRecording::parse_name(name).ok_or(MISSING)?;
    let path = recording_dir(root, id, false)?.ok_or(MISSING)?.join(name);
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits());
    }
    let mut file = options.open(&path).map_err(|_| MISSING)?;
    let metadata = file.metadata().map_err(|_| MISSING)?;
    if !metadata.is_file() || metadata.len() > sovra_core::projects::MAX_RECORDING_BYTES {
        return Err(MISSING.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.mode() & 0o111 != 0 || metadata.nlink() != 1 {
            return Err(MISSING.into());
        }
    }
    if !external::has_data_file(&mut file, source) {
        return Err(MISSING.into());
    }
    file.seek(std::io::SeekFrom::Start(0))
        .map_err(|_| MISSING)?;
    Ok((file, source, metadata.len(), path))
}

/// Re-check the project directory and exact generated basename at the moment
/// of opening. Only pass a regular, non-executable media file to the OS.
pub(super) fn media_path(root: &Path, id: &str, name: &str) -> Result<PathBuf, String> {
    let (_, _, _, path) = open_media_file(root, id, name)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::super::{Source, folder};
    use super::*;
    use sovra_core::Timestamp;

    fn book() -> ProjectBook {
        let mut book = ProjectBook::default();
        for id in ["alpha", "beta", "deleted"] {
            book.create(id, id, Timestamp(1)).unwrap();
        }
        book.delete("deleted", Timestamp(2)).unwrap();
        book
    }

    #[test]
    fn old_recordings_survive_restart_and_only_finished_items_appear() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("projects");
        let time = Timestamp(1_761_767_002_001);
        let screen = Source::Screen.file_name(time);
        let sound = Source::System.file_name(Timestamp(45));
        let audio = Source::Microphone.file_name(Timestamp(12));
        let alpha = folder(&root, "alpha").unwrap();
        let beta = folder(&root, "beta").unwrap();
        fs::write(
            alpha.join(&screen),
            b"\x1a\x45\xdf\xa3\x1f\x43\xb6\x75..................................",
        )
        .unwrap();
        fs::write(
            beta.join(&sound),
            b"RIFF....WAVEdata...............................",
        )
        .unwrap();
        fs::write(alpha.join(&audio), []).unwrap();
        fs::write(alpha.join("video.mkv"), b"unrelated file").unwrap();
        fs::write(
            folder(&root, "deleted").unwrap().join(&audio),
            b"RIFF....WAVEdata...............................",
        )
        .unwrap();
        let staging = tempfile::tempdir_in(&alpha).unwrap();
        fs::write(staging.path().join(&screen), b"unfinished").unwrap();
        let (items, notice) = scan(&root, &book());
        assert_eq!(notice, None);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].project_id, "alpha");
        assert_eq!(items[0].source, Source::Screen);
        assert_eq!(items[0].recorded_at, time);
        assert_eq!(items[1].project_id, "beta");
        assert_eq!(items[1].source, Source::System);
        assert_eq!(scan(&root, &book()).0, items);
        assert_eq!(media_path(&root, "alpha", &screen), Ok(alpha.join(&screen)));
        assert_eq!(media_path(&root, "beta", &sound), Ok(beta.join(&sound)));
        assert!(media_path(&root, "alpha", &format!("../project-beta/{sound}")).is_err());
        assert!(media_path(&root, "alpha", &sound).is_err());
        fs::write(alpha.join(&screen), b"not media content").unwrap();
        assert!(media_path(&root, "alpha", &screen).is_err());
        fs::remove_file(alpha.join(&screen)).unwrap();
        assert!(media_path(&root, "alpha", &screen).is_err());
        assert_eq!(scan(&root, &book()).0.len(), 1);
    }

    #[test]
    fn opening_an_empty_library_creates_no_folders() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(scan(&temp.path().join("projects"), &book()), (vec![], None));
        assert_eq!(temp.path().read_dir().unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_folders_and_files_cannot_offer_an_external_file_for_playback() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("projects");
        let wave = Source::Microphone.file_name(Timestamp(1));
        let folder = folder(&root, "alpha").unwrap();
        let outside = temp.path().join(&wave);
        fs::write(&outside, b"RIFF....WAVEdata...............................").unwrap();
        symlink(&outside, folder.join(&wave)).unwrap();
        symlink(temp.path(), folder.with_file_name("project-beta")).unwrap();
        let (items, notice) = scan(&root, &book());
        assert_eq!(items.len(), 0);
        assert!(notice.is_some());
        for id in ["alpha", "beta"] {
            assert!(media_path(&root, id, &wave).is_err());
        }
    }
}
