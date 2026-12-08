//! Fetching one model's pinned files: resumable, checked, never half-used.
//!
//! Files arrive in `<slug>.partial/` as `<name>.part`. Each is checked against
//! its pinned size and SHA-256 when its last byte arrives and only then renamed
//! to `<name>`. When every file is there, a marker with the revision is written
//! and the folder is renamed to `<slug>/` in one step, so the engine only ever
//! opens a complete, checked model. A pause or a lost connection keeps every
//! byte that arrived; the next download asks only for the rest (an HTTP range).

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};

use sha2::{Digest as _, Sha256};
use sovra_core::training::tune::ModelKey;
use tokio::io::AsyncWriteExt as _;

/// Keep going.
pub(crate) const GO: u8 = 0;
/// Stop and keep what arrived.
pub(crate) const PAUSE: u8 = 1;
/// Stop; the caller deletes what arrived.
pub(crate) const CANCEL: u8 = 2;

/// The file beside a ready model naming its revision.
pub(crate) const MARKER: &str = "sovra-revision.txt";
/// Bytes between two progress reports.
const PROGRESS_STEP: u64 = 1024 * 1024;
/// The longest wait for the next piece of a file before the download counts as
/// interrupted. It can be continued.
const STALL: Duration = Duration::from_secs(60);

/// One file to fetch.
#[derive(Debug, Clone)]
pub(crate) struct Wanted {
    pub(crate) url: String,
    pub(crate) name: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

impl Wanted {
    pub(crate) fn for_model(key: ModelKey) -> Vec<Self> {
        let model = key.info();
        model
            .files
            .iter()
            .map(|file| Self {
                url: model.url(file),
                name: file.path.to_owned(),
                bytes: file.bytes,
                sha256: file.sha256.to_owned(),
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fetched {
    /// Every file arrived and matched; the folder is in place.
    Done,
    Paused(u64),
    Cancelled,
    /// Stopped on a problem, said in plain words. What arrived is kept unless
    /// it was wrong.
    Failed(String),
}

/// Where a ready model lives, and where its download collects.
pub(crate) fn ready_folder(models: &Path, key: ModelKey) -> PathBuf {
    models.join(key.slug())
}

pub(crate) fn partial_folder(models: &Path, key: ModelKey) -> PathBuf {
    models.join(format!("{}.partial", key.slug()))
}

/// The model is downloaded: its marker names the pinned revision and every
/// file has its pinned size. (Contents were checked as they arrived.)
pub(crate) fn is_ready(models: &Path, key: ModelKey) -> bool {
    let folder = ready_folder(models, key);
    std::fs::read_to_string(folder.join(MARKER))
        .is_ok_and(|revision| revision.trim() == key.info().revision)
        && key.info().files.iter().all(|file| {
            std::fs::symlink_metadata(folder.join(file.path))
                .is_ok_and(|meta| meta.is_file() && meta.len() == file.bytes)
        })
}

/// Bytes of a download already on disk, whole files and parts.
pub(crate) fn received(partial: &Path, files: &[Wanted]) -> u64 {
    files
        .iter()
        .map(|file| {
            let done = std::fs::metadata(partial.join(&file.name))
                .ok()
                .map(|meta| meta.len());
            let part =
                std::fs::metadata(partial.join(part_name(&file.name))).map_or(0, |meta| meta.len());
            done.unwrap_or(part).min(file.bytes)
        })
        .sum()
}

fn part_name(name: &str) -> String {
    format!("{name}.part")
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// Hashes what already arrived of a file, so a continued download is checked
/// as a whole.
async fn hash_prefix(path: PathBuf) -> Result<(Sha256, u64), String> {
    tokio::task::spawn_blocking(move || {
        use std::io::Read as _;
        let mut hasher = Sha256::new();
        let mut file = std::fs::File::open(&path).map_err(|_| unreadable())?;
        let mut buffer = vec![0; 1 << 20];
        let mut total = 0u64;
        loop {
            let count = file.read(&mut buffer).map_err(|_| unreadable())?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            total += count as u64;
        }
        Ok((hasher, total))
    })
    .await
    .map_err(|_| unreadable())?
}

fn unreadable() -> String {
    "Sovra could not read the part of the model that already arrived. Cancel the download and try again.".into()
}

fn unsaved() -> String {
    "Sovra could not save the model. Check that the disk has free space, then continue the download."
        .into()
}

fn offline() -> String {
    "The download was interrupted. Check your internet connection, then press Continue to pick up where it stopped.".into()
}

/// Fetches every file into `partial` and, when all arrived and matched, moves
/// it to `ready` with its revision marker. `progress` hears the total bytes on
/// disk now and then.
pub(crate) async fn fetch(
    client: &reqwest::Client,
    files: &[Wanted],
    revision: &str,
    partial: &Path,
    ready: &Path,
    signal: &Arc<AtomicU8>,
    progress: &(dyn Fn(u64) + Sync),
) -> Fetched {
    if let Err(error) = tokio::fs::create_dir_all(partial).await {
        tracing::warn!(%error, "a model download folder could not be made");
        return Fetched::Failed(unsaved());
    }
    let mut total = received(partial, files);
    progress(total);
    for file in files {
        match fetch_file(client, file, partial, signal, &mut total, progress).await {
            Ok(()) => {}
            Err(stopped) => return stopped,
        }
    }
    if let Err(error) = finish(partial, ready, revision).await {
        tracing::warn!(%error, "a downloaded model could not be put in place");
        return Fetched::Failed(unsaved());
    }
    Fetched::Done
}

/// Resolves once Pause or Cancel is asked for, with which one.
async fn stopped(signal: &AtomicU8) -> u8 {
    loop {
        let now = signal.load(Ordering::SeqCst);
        if now == PAUSE || now == CANCEL {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn finish(partial: &Path, ready: &Path, revision: &str) -> std::io::Result<()> {
    // The marker is what makes the folder count as downloaded: it reaches the
    // disk before the folder is put in place, or a power cut could leave a
    // complete model that reads as missing and is fetched all over again.
    let mut marker = tokio::fs::File::create(partial.join(MARKER)).await?;
    marker.write_all(revision.as_bytes()).await?;
    marker.sync_all().await?;
    drop(marker);
    sync_folder(partial).await;
    // A ready folder from an older revision or a broken earlier attempt goes.
    match tokio::fs::remove_dir_all(ready).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    tokio::fs::rename(partial, ready).await?;
    if let Some(models) = ready.parent() {
        sync_folder(models).await;
    }
    Ok(())
}

/// Asks the disk to keep a folder's list of names. Best effort, and only where
/// a folder can be opened for it.
async fn sync_folder(folder: &Path) {
    #[cfg(unix)]
    if let Ok(folder) = tokio::fs::File::open(folder).await {
        let _ = folder.sync_all().await;
    }
    #[cfg(not(unix))]
    let _ = folder;
}

async fn fetch_file(
    client: &reqwest::Client,
    file: &Wanted,
    partial: &Path,
    signal: &Arc<AtomicU8>,
    total: &mut u64,
    progress: &(dyn Fn(u64) + Sync),
) -> Result<(), Fetched> {
    let done = partial.join(&file.name);
    if tokio::fs::metadata(&done)
        .await
        .is_ok_and(|meta| meta.len() == file.bytes)
    {
        return Ok(());
    }
    let part = partial.join(part_name(&file.name));
    let mut have = tokio::fs::metadata(&part)
        .await
        .map_or(0, |meta| meta.len());
    if have > file.bytes {
        let _ = tokio::fs::remove_file(&part).await;
        *total = total.saturating_sub(have);
        have = 0;
    }
    let mut hasher = Sha256::new();
    if have > 0 {
        let (prefix, length) = hash_prefix(part.clone()).await.map_err(Fetched::Failed)?;
        hasher = prefix;
        have = length;
    }
    if have < file.bytes {
        let mut request = client.get(&file.url);
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        // The answer's first bytes are waited for like every later chunk: no
        // longer than a stall, and Pause or Cancel is heard meanwhile. A
        // connection that opens and then says nothing must not hold the page
        // on "Downloading" for ever.
        let sent = tokio::select! {
            sent = tokio::time::timeout(STALL, request.send()) => sent,
            stop = stopped(signal) => {
                return Err(if stop == PAUSE {
                    Fetched::Paused(*total)
                } else {
                    Fetched::Cancelled
                });
            }
        };
        let mut response = sent
            .map_err(|_| Fetched::Failed(offline()))?
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| {
                tracing::warn!(%error, file = %file.name, "a model file could not be fetched");
                Fetched::Failed(offline())
            })?;
        let append = have > 0 && response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        if have > 0 && !append {
            // The server sent the whole file again: start this file over.
            *total = total.saturating_sub(have);
            have = 0;
            hasher = Sha256::new();
        }
        let mut out = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&part)
            .await
            .map_err(|_| Fetched::Failed(unsaved()))?;
        let mut reported = *total;
        loop {
            match signal.load(Ordering::SeqCst) {
                PAUSE => {
                    let _ = out.flush().await;
                    return Err(Fetched::Paused(*total));
                }
                CANCEL => return Err(Fetched::Cancelled),
                _ => {}
            }
            let next = tokio::select! {
                next = tokio::time::timeout(STALL, response.chunk()) => next,
                // Heard at once, not only when the next chunk arrives; the
                // top of the loop then pauses or cancels.
                _ = stopped(signal) => continue,
            };
            let chunk = match next {
                Ok(Ok(Some(chunk))) => chunk,
                Ok(Ok(None)) => break,
                Ok(Err(_)) | Err(_) => {
                    let _ = out.flush().await;
                    return Err(Fetched::Failed(offline()));
                }
            };
            have += chunk.len() as u64;
            if have > file.bytes {
                drop(out);
                let _ = tokio::fs::remove_file(&part).await;
                return Err(Fetched::Failed(
                    "A model file was larger than it should be, so it was thrown away. Try again."
                        .into(),
                ));
            }
            hasher.update(&chunk);
            out.write_all(&chunk)
                .await
                .map_err(|_| Fetched::Failed(unsaved()))?;
            *total += chunk.len() as u64;
            if *total - reported >= PROGRESS_STEP {
                reported = *total;
                progress(*total);
            }
        }
        out.flush().await.map_err(|_| Fetched::Failed(unsaved()))?;
        out.sync_all()
            .await
            .map_err(|_| Fetched::Failed(unsaved()))?;
        progress(*total);
    }
    if have != file.bytes {
        return Err(Fetched::Failed(offline()));
    }
    if hex(&hasher.finalize()) != file.sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        *total = total.saturating_sub(have);
        return Err(Fetched::Failed(
            "A model file did not match its fingerprint, so it was thrown away and nothing was used. Try again.".into(),
        ));
    }
    tokio::fs::rename(&part, &done)
        .await
        .map_err(|_| Fetched::Failed(unsaved()))?;
    Ok(())
}

#[cfg(test)]
mod tests;
