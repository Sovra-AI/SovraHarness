//! Looks inside the files that are about to be saved in a project's history for
//! something that looks like a password or key ([`secret_files`]).
//!
//! It looks twice. First at the files in the folder, so that the person can be asked
//! before anything is written. Then, in the moment of saving, at what git has taken
//! in and is about to save: that cannot change any more, so a file that changed after
//! the question does not slip through.

use std::io::Read as _;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use sovra_core::code::secret_files;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use super::{SLOW, TOO_MUCH_OUTPUT, git_records, spawn_reading};

/// Files read at the same time. They are small, so the disk is hardly the limit.
const READERS: usize = 8;
/// How much is taken from git before it is looked at, so that what waits stays small.
const BATCH_BYTES: usize = 4 * 1024 * 1024;
const BATCH_FILES: usize = 256;
/// What git writes before the contents of one file: its name, kind and size.
const MAX_HEADER_BYTES: u64 = 32 * 1024;

/// One file as git has taken it in.
struct Taken {
    /// Names its contents, which never change under this name.
    contents: String,
    /// From the top of the project.
    path: String,
}

/// Those of `paths` (from the folder `top`) that hold something that looks like a
/// password or key as they are on the disk now. A file that cannot be read is not
/// named: it cannot be saved either, or is looked at when it is.
pub(super) async fn on_disk(top: &Path, paths: Vec<String>) -> Result<Vec<String>, String> {
    /// Stops the readers when nobody waits for them any more.
    struct Stop(Arc<AtomicUsize>, usize);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(self.1, Ordering::Relaxed);
        }
    }

    let paths = Arc::new(paths);
    let next = Arc::new(AtomicUsize::new(0));
    let _stop = Stop(next.clone(), paths.len());
    let mut readers = JoinSet::new();
    for _ in 0..READERS.min(paths.len()) {
        let (top, paths, next) = (top.to_path_buf(), paths.clone(), next.clone());
        readers.spawn_blocking(move || {
            let mut found = Vec::new();
            let mut start = Vec::new();
            while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                if read_start(&top.join(path), &mut start) && secret_files::holds_secret(&start) {
                    found.push(path.clone());
                }
            }
            found
        });
    }
    let mut found = Vec::new();
    while let Some(read) = readers.join_next().await {
        found.extend(read.map_err(|error| error.to_string())?);
    }
    found.sort();
    Ok(found)
}

/// Reads the start of a plain file into `start`. `false` when it is not one, cannot
/// be read, or is not text.
fn read_start(path: &Path, start: &mut Vec<u8>) -> bool {
    start.clear();
    // A link is saved as the name it points to, never as what it points to.
    if !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let limit = |bytes: usize| u64::try_from(bytes).unwrap_or(u64::MAX);
    let first = secret_files::TELLS_BINARY;
    let mut first_part = file.take(limit(first));
    if first_part.read_to_end(start).is_err() || secret_files::looks_binary(start) {
        return false;
    }
    first_part
        .into_inner()
        .take(limit(secret_files::READ_LIMIT - first))
        .read_to_end(start)
        .is_ok()
}

/// Those of the project's unsaved `paths` whose changes, compared with what it has
/// saved, add something that looks like a password or key.
pub(super) async fn unsaved(top: &Path, paths: &[String]) -> Result<Vec<String>, String> {
    let found = on_disk(top, paths.to_vec()).await?;
    let before = contents(top, earlier("HEAD", &found)).await?;
    let top = top.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut start = Vec::new();
        found
            .into_iter()
            .zip(before)
            .filter(|(path, before)| {
                read_start(&top.join(path), &mut start)
                    && secret_files::adds_secret(before.as_deref(), &start)
            })
            .map(|(path, _)| path)
            .collect()
    })
    .await
    .map_err(|error| error.to_string())
}

/// The files of the saved state `tree` that hold something that looks like a password
/// or key.
pub(super) async fn in_state(dir: &Path, tree: &str) -> Result<Vec<String>, String> {
    let listed = git_records(dir, &["ls-tree", "-r", "-z", "--full-tree", tree], 0).await?;
    let taken = listed
        .iter()
        // `mode kind contents<tab>path`
        .filter_map(|line| {
            let (about, path) = line.split_once('\t')?;
            let mut about = about.split(' ').skip(1);
            (about.next()? == "blob").then_some(())?;
            Some(Taken {
                contents: about.next()?.to_owned(),
                path: path.to_owned(),
            })
        })
        .collect();
    added(dir, taken, None).await
}

/// The files `tree` changes compared with `base` whose changes add something that
/// looks like a password or key.
pub(super) async fn in_change(dir: &Path, base: &str, tree: &str) -> Result<Vec<String>, String> {
    let listed = git_records(
        dir,
        &[
            "diff-tree",
            "-r",
            "-z",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            base,
            tree,
        ],
        0,
    )
    .await?;
    let taken = listed
        .as_chunks::<2>()
        .0
        .iter()
        // `:mode mode contents contents status`, then the path.
        .filter_map(|[about, path]| {
            let mut about = about.split(' ').skip(1);
            let mode = about.next()?;
            // Removed files, and folders that are projects of their own, have no contents.
            (!matches!(mode, "000000" | "160000")).then_some(())?;
            Some(Taken {
                contents: about.nth(1)?.to_owned(),
                path: path.clone(),
            })
        })
        .collect();
    added(dir, taken, Some(base)).await
}

/// The files that the saved steps leading to `tip` bring to the project at `dir`, as
/// any one of those steps had them, that add something that looks like a password or
/// key. A file that two steps saved with the same contents is named once.
pub(super) async fn in_work(dir: &Path, tip: &str) -> Result<Vec<String>, String> {
    let listed = git_records(dir, &["rev-list", "--objects", tip, "--not", "HEAD"], b'\n').await?;
    let taken = listed
        .iter()
        .filter_map(|line| {
            // Steps have no name after them, and the top folder an empty one.
            let (contents, path) = line.split_once(' ')?;
            (!path.is_empty()).then(|| Taken {
                contents: contents.to_owned(),
                path: path.to_owned(),
            })
        })
        .collect();
    added(dir, taken, Some("HEAD")).await
}

/// How the version of each of `paths` in `base` is asked for.
fn earlier(base: &str, paths: &[String]) -> Vec<Option<String>> {
    paths
        .iter()
        // One name to a line: such a path counts as having no earlier version.
        .map(|path| (!path.contains('\n')).then(|| format!("{base}:{path}")))
        .collect()
}

/// The paths in `taken` that hold something that looks like a password or key which
/// the version in `base`, if any, does not hold.
async fn added(dir: &Path, taken: Vec<Taken>, base: Option<&str>) -> Result<Vec<String>, String> {
    let mut found: Vec<Taken> = holding(dir, taken).await?;
    if let Some(base) = base
        && !found.is_empty()
    {
        let paths: Vec<String> = found.iter().map(|file| file.path.clone()).collect();
        let before = contents(dir, earlier(base, &paths)).await?;
        let now = found.iter().map(|file| Some(file.contents.clone()));
        let now = contents(dir, now.collect()).await?;
        found = tokio::task::spawn_blocking(move || {
            found
                .into_iter()
                .zip(before.into_iter().zip(now))
                .filter(|(_, (before, now))| {
                    // Seen a moment ago. Gone now would be very odd: still named.
                    now.as_ref()
                        .is_none_or(|now| secret_files::adds_secret(before.as_deref(), now))
                })
                .map(|(file, _)| file)
                .collect()
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    let mut paths: Vec<String> = found.into_iter().map(|file| file.path).collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// Those of `taken` that hold something that looks like a password or key.
async fn holding(dir: &Path, taken: Vec<Taken>) -> Result<Vec<Taken>, String> {
    if taken.is_empty() {
        return Ok(taken);
    }
    let names = taken.iter().map(|file| Some(file.contents.clone()));
    let (send, mut batches) = mpsc::channel(1);
    let reading = read_contents(dir, names.collect(), send);
    let looking = async {
        let mut lookers: JoinSet<Result<Vec<usize>, String>> = JoinSet::new();
        let mut found = Vec::new();
        let mut keep = |looked: Result<Result<Vec<usize>, String>, tokio::task::JoinError>| {
            found.extend(looked.map_err(|error| error.to_string())??);
            Ok::<(), String>(())
        };
        while let Some(batch) = batches.recv().await {
            if lookers.len() >= READERS
                && let Some(looked) = lookers.join_next().await
            {
                keep(looked)?;
            }
            lookers.spawn_blocking(move || look_at(batch));
        }
        while let Some(looked) = lookers.join_next().await {
            keep(looked)?;
        }
        Ok::<_, String>(found)
    };
    let (read, found) = tokio::join!(reading, looking);
    let found = found?;
    read?;
    let found: std::collections::HashSet<usize> = found.into_iter().collect();
    Ok(taken
        .into_iter()
        .enumerate()
        .filter(|(index, _)| found.contains(index))
        .map(|(_, file)| file)
        .collect())
}

/// The start of each file git was asked for, by its place in the list; `None` when
/// git has no such file.
type Batch = Vec<(usize, Option<Vec<u8>>)>;

fn look_at(batch: Batch) -> Result<Vec<usize>, String> {
    let mut found = Vec::new();
    for (index, start) in batch {
        // What is about to be saved cannot be read: it is not saved unseen.
        let start = start.ok_or("git could not read a file it has just taken in.")?;
        if secret_files::holds_secret(&start) {
            found.push(index);
        }
    }
    Ok(found)
}

/// The start of each of `names`; `None` in and for one that has no contents.
async fn contents(dir: &Path, names: Vec<Option<String>>) -> Result<Vec<Option<Vec<u8>>>, String> {
    let mut all: Vec<Option<Vec<u8>>> = vec![None; names.len()];
    if names.iter().all(Option::is_none) {
        return Ok(all);
    }
    let (send, mut batches) = mpsc::channel::<Batch>(1);
    let collecting = async {
        while let Some(batch) = batches.recv().await {
            for (index, start) in batch {
                all[index] = start;
            }
        }
    };
    let (read, ()) = tokio::join!(read_contents(dir, names, send), collecting);
    read?;
    Ok(all)
}

/// Reads the first [`secret_files::READ_LIMIT`] bytes of each of `names` through one
/// git process and sends them on in batches.
async fn read_contents(
    dir: &Path,
    names: Vec<Option<String>>,
    batches: mpsc::Sender<Batch>,
) -> Result<(), String> {
    let mut child = spawn_reading(dir, &[], &["cat-file", "--batch"], Stdio::piped())?;
    let _group = crate::terminal::GroupGuard::new(child.id());
    let mut stdin = child.stdin.take().ok_or(NOT_READ)?;
    let stdout = child.stdout.take().ok_or(NOT_READ)?;
    let wanted: Vec<(usize, String)> = names
        .into_iter()
        .enumerate()
        .filter_map(|(index, name)| Some((index, name?)))
        .collect();
    let order: Vec<usize> = wanted.iter().map(|(index, _)| *index).collect();
    let asking = async move {
        for names in wanted.chunks(BATCH_FILES) {
            let mut lines = String::new();
            for (_, name) in names {
                lines.push_str(name);
                lines.push('\n');
            }
            // Git gone early is told by what it did not answer.
            if stdin.write_all(lines.as_bytes()).await.is_err() {
                return;
            }
        }
        // Dropped here, which tells git that there are no more.
    };
    let reading = async {
        let mut reader = tokio::io::BufReader::with_capacity(256 * 1024, stdout);
        let mut batch: Batch = Vec::new();
        let mut held = 0usize;
        for index in order {
            let start = read_one(&mut reader).await?;
            held += start.as_ref().map_or(0, Vec::len);
            batch.push((index, start));
            if (held >= BATCH_BYTES || batch.len() >= BATCH_FILES)
                && batches.send(std::mem::take(&mut batch)).await.is_err()
            {
                return Err(NOT_READ.to_owned());
            }
            if batch.is_empty() {
                held = 0;
            }
        }
        if !batch.is_empty() {
            let _ = batches.send(batch).await;
        }
        drop(batches);
        Ok(())
    };
    let run = async {
        let ((), read) = tokio::join!(asking, reading);
        read
    };
    tokio::time::timeout(SLOW, run)
        .await
        .map_err(|_| "git cat-file took too long and was stopped.".to_owned())?
}

const NOT_READ: &str = "git could not show what it has taken in.";

/// One answer: a line that says what it is and how long, then the contents.
async fn read_one(
    reader: &mut tokio::io::BufReader<tokio::process::ChildStdout>,
) -> Result<Option<Vec<u8>>, String> {
    let gone = |error: std::io::Error| error.to_string();
    let mut header = Vec::new();
    let read = (&mut *reader)
        .take(MAX_HEADER_BYTES)
        .read_until(b'\n', &mut header)
        .await
        .map_err(gone)?;
    if read == 0 || header.pop() != Some(b'\n') {
        return Err(NOT_READ.to_owned());
    }
    let header = String::from_utf8_lossy(&header);
    let mut words = header.rsplit(' ');
    let (Some(size), Some(kind)) = (words.next(), words.next()) else {
        return Err(NOT_READ.to_owned());
    };
    if size == "missing" {
        return Ok(None);
    }
    let size: u64 = size.parse().map_err(|_| NOT_READ.to_owned())?;
    // Folders and steps come along in a project's history; they are not files.
    let wanted = if kind == "blob" {
        size.min(u64::try_from(secret_files::READ_LIMIT).unwrap_or(u64::MAX))
    } else {
        0
    };
    let mut start = Vec::with_capacity(usize::try_from(wanted).map_err(|_| TOO_MUCH_OUTPUT)?);
    (&mut *reader)
        .take(wanted)
        .read_to_end(&mut start)
        .await
        .map_err(gone)?;
    // The rest of it, and the line break after it.
    let rest = size - wanted + 1;
    let skipped = tokio::io::copy(&mut (&mut *reader).take(rest), &mut tokio::io::sink())
        .await
        .map_err(gone)?;
    if skipped != rest {
        return Err(NOT_READ.to_owned());
    }
    Ok(Some(start))
}
