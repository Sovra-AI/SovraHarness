//! Stage 1: a single capability-safe walk that only *finds* work. It opens each regular
//! file (no symlink following) and hands the handle to the readers, so the expensive part
//! — reading, hashing, extracting — runs in parallel while the walk keeps counting.
//!
//! One walker is deliberate: directory iteration is cheap next to extraction, an explicit
//! stack keeps only the current branch's handles open, and every path stays relative to a
//! held capability. The bounded job channel caps open file handles at `2 × readers`.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::SyncSender;

use cap_fs_ext::{DirExt as _, FollowSymlinks, OpenOptionsFollowExt as _, OpenOptionsSyncExt as _};
use cap_std::fs::{Dir, OpenOptions, ReadDir};
use sovra_core::file_index::{ExtractionState, NoticeKind, ScanOptions};

use super::super::mounts::{Device, LeftOut, Mounts};
use super::{Job, Outcome, Shared, Tally};

/// What belongs to one listed folder, shared by the walk and the count so both agree.
pub(super) struct Scope {
    pub options: ScanOptions,
    /// Sovra's own index, when it is stored inside the listed folder.
    pub excluded: Option<PathBuf>,
    pub mounts: Mounts,
    /// Kernel folders that an earlier version stored files from.
    pub cleared: Vec<String>,
}

/// What a walk could not or would not read.
#[derive(Default)]
pub(super) struct Walked {
    /// Folders or entries that could not be read; any at all makes the scan incomplete.
    /// The empty path is the listed folder itself.
    pub unread: Vec<String>,
    /// Kernel folders that were left out.
    pub kernel: Vec<String>,
    /// Folders where the walk went on to another disk.
    pub disks: Vec<String>,
}

/// A place inside the listed folder, written as saved paths are.
fn place(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

const CLEARED: &str = " An earlier version did store files from here. They are deleted for good. If an online helper searched this folder, change the passwords and keys your programs use.";

/// Walk `dir`, sending files to `jobs` and walk-level notices to `out`.
pub(super) fn walk(
    dir: Dir,
    scope: &Scope,
    shared: &Shared<'_>,
    jobs: &SyncSender<Job>,
    out: &SyncSender<Outcome>,
) -> Walked {
    let notice = |kind, path: &str, message: &str, tally| {
        out.send(Outcome::Notice {
            kind,
            path: path.into(),
            message: message.into(),
            tally,
        })
        .is_ok()
    };
    let traversal = |path: &Path, error: &std::io::Error| {
        let reason = match error.kind() {
            std::io::ErrorKind::PermissionDenied => "Access denied. Check folder permissions and allow Sovra to read it, then refresh to retry.".into(),
            std::io::ErrorKind::NotFound => "This entry disappeared while scanning. Refresh to check the folder again.".into(),
            kind => format!("This folder or entry could not be read ({kind}). Check access and availability, then refresh to retry."),
        };
        let label = if path.as_os_str().is_empty() {
            ".".into()
        } else {
            path.to_string_lossy()
        };
        notice(NoticeKind::Failed, &label, &reason, Tally::Failed)
    };
    let Ok(entries) = dir.entries().inspect_err(|e| {
        traversal(Path::new(""), e);
    }) else {
        shared.walk_done.store(true, Relaxed);
        return Walked {
            unread: vec![String::new()],
            ..Walked::default()
        };
    };
    // An explicit stack avoids a call-stack depth cutoff. Each directory is held as a
    // capability; only the current branch has open handles.
    let mut stack = vec![(entries, dir, PathBuf::new(), scope.mounts.listed())];
    let mut walked = Walked::default();
    while let Some((entries, dir, relative, device)) = stack.last_mut() {
        if shared.stopped() {
            return walked;
        }
        let Some(entry) = entries.next() else {
            stack.pop();
            continue;
        };
        shared.visited.fetch_add(1, Relaxed);
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                walked.unread.push(place(relative));
                if !traversal(relative, &error) {
                    return walked;
                }
                // An iterator error leaves the rest of this directory uncertain. Continue
                // from its parent rather than polling a broken iterator.
                stack.pop();
                continue;
            }
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            let escaped = super::escaped_path(&relative.join(&name));
            if !notice(
                NoticeKind::Skipped,
                &escaped,
                "Filename is not valid Unicode; its path is shown with escapes. Rename it to include it in the index.",
                Tally::Skipped,
            ) {
                return walked;
            }
            continue;
        };
        let path = relative.join(name);
        if let Some(reason) = exclusion(&path, name, scope) {
            if !notice(
                NoticeKind::Skipped,
                &path.to_string_lossy(),
                reason,
                Tally::Skipped,
            ) {
                return walked;
            }
            continue;
        }
        let metadata = match dir.symlink_metadata(name) {
            Ok(metadata) => metadata,
            Err(error) => {
                walked.unread.push(place(&path));
                if !traversal(&path, &error) {
                    return walked;
                }
                continue;
            }
        };
        let sent = if metadata.is_symlink() {
            notice(
                NoticeKind::Skipped,
                &path.to_string_lossy(),
                "Symbolic link; add its destination folder directly to include it.",
                Tally::Skipped,
            )
        } else if metadata.is_dir() {
            // Every component is opened relative to a held capability and rejects
            // symlinks, including a link swapped in during traversal.
            match enter(dir, name, *device, scope) {
                Ok(Ok((entries, child, here))) => {
                    if here != *device {
                        walked.disks.push(place(&path));
                    }
                    stack.push((entries, child, path, here));
                    true
                }
                Ok(Err(left_out)) => {
                    let path = place(&path);
                    let mut reason = left_out.reason().to_owned();
                    if left_out == LeftOut::Kernel {
                        if scope.cleared.contains(&path) {
                            reason.push_str(CLEARED);
                        }
                        walked.kernel.push(path.clone());
                    }
                    notice(NoticeKind::Skipped, &path, &reason, Tally::Skipped)
                }
                Err(error) => {
                    walked.unread.push(place(&path));
                    traversal(&path, &error)
                }
            }
        } else if metadata.is_file() {
            let Some(relative) = path.to_str() else {
                continue;
            };
            let relative = relative.replace(std::path::MAIN_SEPARATOR, "/");
            shared.discovered.fetch_add(1, Relaxed);
            let mut open = OpenOptions::new();
            open.read(true).follow(FollowSymlinks::No).nonblock(true);
            let job = dir
                .open_with(name, &open)
                .and_then(|file| file.metadata().map(|before| (file, before)));
            match job {
                Ok((file, before)) if before.is_file() => jobs
                    .send(Job {
                        file,
                        name: name.to_owned(),
                        path: relative,
                        metadata: before,
                    })
                    .is_ok(),
                Ok(_) => out
                    .send(Outcome::Metadata {
                        path: relative,
                        metadata,
                        state: ExtractionState::Failed,
                        note: "Only regular files can be indexed.".into(),
                        notice: NoticeKind::Failed,
                        tally: Tally::Failed,
                    })
                    .is_ok(),
                Err(error) => out
                    .send(Outcome::Metadata {
                        path: relative,
                        metadata,
                        state: ExtractionState::Failed,
                        note: error.to_string(),
                        notice: NoticeKind::Failed,
                        tally: Tally::Failed,
                    })
                    .is_ok(),
            }
        } else {
            notice(
                NoticeKind::Skipped,
                &path.to_string_lossy(),
                "Not a regular file or folder.",
                Tally::Skipped,
            )
        };
        if !sent {
            return walked;
        }
    }
    shared.walk_done.store(true, Relaxed);
    walked
}

/// Why an entry is left out because of its name or place.
fn exclusion(path: &Path, name: &str, scope: &Scope) -> Option<&'static str> {
    if scope.excluded.as_deref().is_some_and(|p| path == p) {
        Some("Sovra's own index data")
    } else {
        scope.options.exclusion_reason(name)
    }
}

/// Opens a subfolder without following a link, unless it leads to a file system that
/// is not read on the way through.
fn enter(
    dir: &Dir,
    name: &str,
    device: Device,
    scope: &Scope,
) -> std::io::Result<Result<(ReadDir, Dir, Device), LeftOut>> {
    let child = dir.open_dir_nofollow(name)?;
    match scope.mounts.enter(device, &child) {
        Ok(device) => Ok(Ok((child.entries()?, child, device))),
        Err(left_out) => Ok(Err(left_out)),
    }
}

/// A listing-only pass that finds the total number of files early, so the person sees a
/// real "1,204 of 5,000" bar long before the reading walk (which waits on the readers)
/// has reached the end. It opens no files and reports nothing; the reading walk remains
/// the authority for notices and for what counts as complete.
pub(super) fn count(dir: Dir, scope: &Scope, shared: &Shared<'_>) {
    let Ok(entries) = dir.entries() else { return };
    let mut stack = vec![(entries, dir, PathBuf::new(), scope.mounts.listed())];
    while let Some((entries, dir, relative, device)) = stack.last_mut() {
        if shared.stopped() || shared.walk_done.load(Relaxed) {
            return;
        }
        let Some(entry) = entries.next() else {
            stack.pop();
            continue;
        };
        let Ok(entry) = entry else {
            stack.pop();
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let path = relative.join(name);
        if exclusion(&path, name, scope).is_some() {
            continue;
        }
        let Ok(kind) = super::super::entry_type(&entry) else {
            continue;
        };
        if kind.is_dir() {
            if let Ok(Ok((entries, child, device))) = enter(dir, name, *device, scope) {
                stack.push((entries, child, path, device));
            }
        } else if kind.is_file() {
            shared.counted.fetch_add(1, Relaxed);
        }
    }
    shared.count_done.store(true, Relaxed);
}
