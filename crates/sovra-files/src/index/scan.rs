//! Reconcile a cancellable walk with bounded per-file work; only a walk that came to its
//! end can retire missing paths, and only outside the folders it could not read.
//!
//! The scan is a three-stage pipeline joined by bounded channels:
//!
//! 1. [`walk`] — one capability-safe walker finds and opens files (cheap, sequential).
//! 2. [`read`] — `readers()` threads read, hash and extract in parallel (the expensive part).
//! 3. the writer (this thread) saves results to SQLite in short batched transactions and
//!    publishes throttled progress, including what kinds of files have been found.
//!
//! Bounded channels give backpressure: a slow disk or a slow extractor never piles work
//! up in memory, and open file handles are capped. Cancellation is checked at every stage.

use crate::index::BatchWrites as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cap_std::fs::{Dir, Metadata};
use rusqlite::{Connection, OptionalExtension as _, params};
use sovra_core::file_index::live::RateEstimator;
use sovra_core::file_index::ontology;
use sovra_core::file_index::{
    DocumentBudget, ExtractionState, IndexError, IndexedRoot, MAX_INDEX_ISSUES, NoticeKind,
    ScanObserver,
};

use super::{db_error, digest, io_error, mounts, now, save_root, unwanted, writing};

mod activity;
mod known;
mod read;
mod retire;
use sovra_core::file_index::live::ScanPhase;
mod stream_text;
mod walk;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Completion {
    Complete,
    Incomplete,
}

/// Outcomes per transaction. Each commit is followed by a progress event, so what the
/// report shows always matches the counts on screen, and a cancelled scan keeps nearly
/// everything it finished.
const BATCH_FILES: usize = 32;
const LARGE_SCAN_BATCH: usize = 256;
const BATCH_SOURCE_BYTES: u64 = 256 * 1024;
/// A quiet stretch (one slow file, or the walk still counting) still refreshes ~10×/s.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// Persist the folder's progress (for crash recovery) at most once a second.
const SAVE_INTERVAL: Duration = Duration::from_secs(1);
/// The most bytes of one example kept with the folder.
const ISSUE_BYTES: usize = 600;
/// Source bytes all readers may hold at once.
const IN_FLIGHT_BYTES: u64 = 512 * 1024 * 1024;

/// Readers: leave one core for the UI and runtime; past eight, extraction contends for
/// memory bandwidth and the disk more than it gains.
fn readers() -> usize {
    std::thread::available_parallelism()
        .map_or(2, std::num::NonZero::get)
        .saturating_sub(1)
        .clamp(1, 8)
}

/// What a scan starts with.
pub(super) struct Start<'a> {
    pub(super) activity: i64,
    pub(super) report: &'a mut super::report::Report,
    /// How many files the folder had when it was last walked to its end.
    pub(super) expected: Option<u64>,
    pub(super) readings: &'a super::readings::Readings,
}

pub(super) fn run(
    db: &mut Connection,
    root: &mut IndexedRoot,
    storage: &Path,
    observer: &dyn ScanObserver,
    start: Start<'_>,
) -> Result<Completion, IndexError> {
    let live = activity::Live::new(observer, root, readers());
    let result = live.during(|| run_observed(db, root, storage, &live, start));
    // Restore the normal pooled connection page-cache ceiling after scanning.
    let _ = db.pragma_update(None, "cache_size", -16_384_i64);
    result
}

fn run_observed(
    db: &mut Connection,
    root: &mut IndexedRoot,
    storage: &Path,
    observer: &activity::Live<'_>,
    start: Start<'_>,
) -> Result<Completion, IndexError> {
    let Start {
        activity,
        report,
        expected: total,
        readings,
    } = start;
    // Keep the hot B-trees of the catalogue and both text indexes in the
    // single writer's cache. The limit is per connection and allocated on demand.
    db.pragma_update(None, "cache_size", -32_768_i64)
        .map_err(|e| db_error(&e))?;
    let dir = Arc::new(
        Dir::open_ambient_dir(&root.path, cap_std::ambient_authority())
            .map_err(|e| io_error(&e))?,
    );
    if mounts::is_kernel(&dir) {
        // Listed before such folders were refused.
        unwanted::queue(db, &root.id, "")?;
        return Err(IndexError(mounts::REFUSED.into()));
    }
    let expected: String = db
        .query_row(
            "SELECT identity FROM index_roots WHERE id=?1",
            [&root.id],
            |r| r.get(0),
        )
        .map_err(|error| db_error(&error))?;
    // macOS assigns a new device id when the same volume is mounted again. The
    // inode and birth time still name this folder, so only that pair is the
    // replacement check. A different inode or birth time stays refused. File
    // identity keeps the device id so rename tracking is unchanged.
    let metadata = dir.dir_metadata().map_err(|e| io_error(&e))?;
    let current = identity(&metadata);
    if current != expected {
        let same_folder = expected.split_once(':').is_some_and(|(_, rest)| {
            current
                .split_once(':')
                .is_some_and(|(_, now)| !rest.is_empty() && rest == now)
        });
        if !same_folder {
            return Err(IndexError(
                "This folder was replaced or moved. Stop using it here, then add the folder again."
                    .into(),
            ));
        }
        db.execute(
            "UPDATE index_roots SET identity=?1 WHERE id=?2",
            params![&current, &root.id],
        )
        .map_err(|error| db_error(&error))?;
    }
    db.execute(
        "UPDATE index_roots SET generation=generation+1 WHERE id=?1",
        [&root.id],
    )
    .map_err(|error| db_error(&error))?;
    let generation: i64 = db
        .query_row(
            "SELECT generation FROM index_roots WHERE id=?1",
            [&root.id],
            |r| r.get(0),
        )
        .map_err(|error| db_error(&error))?;
    let excluded = std::fs::canonicalize(storage)
        .ok()
        .and_then(|p| p.strip_prefix(&root.path).ok().map(Path::to_owned));
    let mut scan = Scan {
        activity,
        report,
        expected: total,
        readings,
        seen: known::Seen::default(),
        db,
        root,
        root_dir: Arc::clone(&dir),
        observer,
        generation,
        excluded,
        notices: Vec::new(),
        database: storage.join("files.sqlite3"),
    };
    let walked = scan.walk(dir);
    scan.flush_notices()?;
    match walked? {
        // Failed files retain observed metadata but revoke readable text.
        Some(walked) if !observer.cancelled() => scan.retire(walked.unread, &walked.disks),
        _ => Ok(Completion::Incomplete),
    }
}

/// An opened regular file found by the walker, waiting for a reader.
pub(super) struct Job {
    file: cap_std::fs::File,
    name: String,
    path: String,
    metadata: Metadata,
}

/// Which counter a walk- or metadata-level outcome advances.
#[derive(Clone, Copy)]
pub(super) enum Tally {
    Skipped,
    Failed,
}

/// What stood in the way of a file's contents.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// They were read and could not be decoded.
    Undecoded,
    /// Another program was changing them.
    Changing,
    /// Anything else, such as a missing permission.
    Other,
}

/// Everything the writer is told. Only the writer touches the database for writing.
pub(super) enum Outcome {
    /// A walk-level notice about an entry that is not a discovered file.
    Notice {
        kind: NoticeKind,
        path: String,
        message: String,
        tally: Tally,
    },
    /// A discovered file kept as metadata only (too large, or it failed to read).
    Metadata {
        path: String,
        metadata: Metadata,
        state: ExtractionState,
        note: String,
        notice: NoticeKind,
        tally: Tally,
        why: Refusal,
    },
    /// Discovered files that are as they were when they were last read.
    Unchanged(Vec<known::Unchanged>),
    /// A discovered file a reader finished.
    Read(Box<ReadFile>),
    /// A large file for the sequential streaming text reader.
    Stream(Job),
}

pub(super) struct ReadFile {
    name: String,
    path: String,
    metadata: Metadata,
    content_hash: String,
    /// `None` when a matching saved version made extraction unnecessary.
    prepared: Option<crate::PreparedFile>,
    /// Source bytes, kept only when extraction was skipped (see [`Writer::read`]).
    bytes: Option<Vec<u8>>,
    /// Released once the writer has saved this result.
    _reservation: Option<read::Reservation>,
}

/// Counters and signals shared by all three stages. Atomics, not events: the writer
/// samples them on a timer, so a million tiny files never become a million UI updates.
pub(super) struct Shared<'a> {
    observer: &'a dyn ScanObserver,
    abort: AtomicBool,
    visited: AtomicU64,
    discovered: AtomicU64,
    bytes_read: AtomicU64,
    walk_done: AtomicBool,
    /// The last scan's total, or files found by the listing-only count: an early total
    /// for the progress bar.
    counted: AtomicU64,
    count_done: AtomicBool,
    budget: Arc<read::ByteBudget>,
}

impl<'a> Shared<'a> {
    #[cfg(test)]
    fn new(observer: &'a dyn ScanObserver, budget: read::ByteBudget) -> Self {
        Self::continuing(
            observer,
            budget,
            &sovra_core::file_index::IndexProgress::default(),
        )
    }

    /// Counters continue from `progress`, so a resumed folder never appears to go backwards.
    fn continuing(
        observer: &'a dyn ScanObserver,
        budget: read::ByteBudget,
        progress: &sovra_core::file_index::IndexProgress,
    ) -> Self {
        Self {
            observer,
            abort: AtomicBool::new(false),
            visited: AtomicU64::new(progress.visited),
            discovered: AtomicU64::new(progress.discovered),
            bytes_read: AtomicU64::new(progress.bytes_read),
            walk_done: AtomicBool::new(false),
            counted: AtomicU64::new(0),
            count_done: AtomicBool::new(false),
            budget: Arc::new(budget),
        }
    }

    fn stopped(&self) -> bool {
        self.abort.load(Relaxed) || self.observer.cancelled()
    }
}

struct Scan<'a> {
    activity: i64,
    report: &'a mut super::report::Report,
    expected: Option<u64>,
    readings: &'a super::readings::Readings,
    seen: known::Seen,
    db: &'a mut Connection,
    root: &'a mut IndexedRoot,
    root_dir: Arc<Dir>,
    observer: &'a activity::Live<'a>,
    generation: i64,
    excluded: Option<PathBuf>,
    notices: Vec<super::report::PendingNotice>,
    database: PathBuf,
}

/// Per-scan writer bookkeeping that is not part of the persisted progress.
struct Clock {
    started: Instant,
    rate: RateEstimator,
    last_progress: Instant,
    last_save: Instant,
}

impl Scan<'_> {
    /// Reports the note saved with a streamed file.
    fn notice(&mut self, kind: NoticeKind, path: &str, saved: &str) -> Result<(), IndexError> {
        note_of_file(self.root, &mut self.notices, kind, path, saved);
        if self.notices.len() >= 64 {
            self.flush_notices()?;
        }
        Ok(())
    }

    fn flush_notices(&mut self) -> Result<(), IndexError> {
        self.report.append(self.db, &self.notices)?;
        self.notices.clear();
        Ok(())
    }

    /// What the walk found out when it came to its end; `None` when it was stopped.
    fn walk(&mut self, dir: Arc<Dir>) -> Result<Option<walk::Walked>, IndexError> {
        let readers = readers();
        let budget = read::ByteBudget::new(
            IN_FLIGHT_BYTES.max(self.root.scan_options.documents.source_bytes()),
        );
        let shared = Shared::continuing(self.observer, budget, &self.root.progress);
        let (job_tx, job_rx) = sync_channel::<Job>(readers * 2);
        // Shared so the walker's sends fail once every reader has gone.
        let job_rx = Arc::new(Mutex::new(job_rx));
        let (out_tx, out_rx) = sync_channel::<Outcome>(readers * 4);
        let scope = walk::Scope {
            options: self.root.scan_options,
            excluded: self.excluded.clone(),
            mounts: mounts::Mounts::new(&dir),
            cleared: unwanted::places(self.db, &self.root.id)?,
        };
        let context = read::ReadContext {
            root_id: self.root.id.clone(),
            root_dir: Arc::clone(&self.root_dir),
            generation: self.generation,
            budget: self.root.scan_options.documents,
            database: self.database.clone(),
            // With an empty catalogue every reader must extract. The writer still
            // resolves identities and versions inside its transaction.
            has_previous_files: self
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM index_files WHERE root_id=?1)",
                    [&self.root.id],
                    |r| r.get(0),
                )
                .map_err(|e| db_error(&e))?,
        };
        // Without a last total the files are counted ahead of the walk.
        let counter_dir = if let Some(expected) = self.expected {
            shared.counted.store(expected, Relaxed);
            shared.count_done.store(true, Relaxed);
            None
        } else {
            dir.try_clone().ok()
        };
        let walk_dir = dir.try_clone().map_err(|e| io_error(&e))?;
        drop(dir);
        std::thread::scope(|threads| {
            if let Some(counter_dir) = counter_dir {
                let (scope, shared) = (&scope, &shared);
                threads.spawn(move || walk::count(counter_dir, scope, shared));
            }
            let walker = {
                let (scope, context, shared, out) = (&scope, &context, &shared, out_tx.clone());
                let readings = self.readings;
                threads.spawn(move || {
                    let known = context
                        .has_previous_files
                        .then(|| {
                            known::Known::open(
                                &context.database,
                                &context.root_id,
                                context.budget,
                                readings,
                            )
                        })
                        .flatten();
                    walk::walk(walk_dir, scope, known.as_ref(), shared, &job_tx, &out)
                })
            };
            let workers: Vec<_> = (0..readers)
                .map(|slot| {
                    let live = self.observer;
                    let (context, shared) = (&context, &shared);
                    let (jobs, out) = (Arc::clone(&job_rx), out_tx.clone());
                    threads.spawn(move || read::work(context, shared, &jobs, &out, live, slot + 1))
                })
                .collect();
            drop((out_tx, job_rx));
            let written = self.drain(&out_rx, &shared);
            if written.is_err() {
                shared.abort.store(true, Relaxed);
            }
            // Dropping the receiver unblocks any stage waiting to send.
            drop(out_rx);
            let walked = walker.join().map_err(|_| {
                IndexError("Looking through the folder stopped unexpectedly. Read it again.".into())
            });
            // Joined explicitly so a reader crash is an ordinary, recoverable scan error.
            let readers_ok = workers.into_iter().all(|worker| worker.join().is_ok());
            written?;
            let walked = walked?;
            self.root.progress.look_again_ms = walked
                .look_again
                .map(|wait| u64::try_from(wait.as_millis()).unwrap_or(u64::MAX));
            for folder in &walked.kernel {
                unwanted::queue(self.db, &self.root.id, folder)?;
            }
            if !readers_ok {
                return Err(IndexError(
                    "Reading stopped unexpectedly. What was read so far is kept. Read the folder again to finish."
                        .into(),
                ));
            }
            self.publish(&shared, None, true);
            if self.observer.cancelled() {
                return Ok(None);
            }
            if !shared.walk_done.load(Relaxed) {
                issue(
                    self.root,
                    "Reading stopped before every folder was looked at. What was read so far is kept. Read the folder again to finish.",
                );
                return Ok(None);
            }
            // Each affected location has already been counted and reported, so this
            // guidance stays out of the saved failure rows.
            let unread = walked.unread.len();
            if unread > 0 {
                issue(
                    self.root,
                    &format!(
                        "{unread} folders or files could not be opened. What was read from them before is kept, because Sovra cannot tell which of their files are gone. Everything else is up to date. Look at What could not be read, allow Sovra to open them, then read the folder again."
                    ),
                );
            }
            Ok(Some(walked))
        })
    }

    /// The writer loop: batch outcomes into short transactions and publish progress on a
    /// timer until every walker and reader has finished (or the scan stops).
    fn drain(
        &mut self,
        outcomes: &Receiver<Outcome>,
        shared: &Shared<'_>,
    ) -> Result<(), IndexError> {
        let mut clock = Clock {
            started: Instant::now(),
            rate: RateEstimator::default(),
            last_progress: Instant::now(),
            last_save: Instant::now(),
        };
        let mut batch: Vec<Outcome> = Vec::with_capacity(LARGE_SCAN_BATCH);
        let mut batch_bytes = 0u64;
        loop {
            let finished = match outcomes.recv_timeout(PROGRESS_INTERVAL) {
                Ok(Outcome::Stream(job)) => {
                    // Streaming writes its own transaction: settle the batch first.
                    self.commit(&mut batch)?;
                    batch_bytes = 0;
                    self.stream(job, shared)?;
                    false
                }
                Ok(Outcome::Unchanged(files)) => {
                    self.unchanged(&files)?;
                    false
                }
                Ok(outcome) => {
                    if let Outcome::Read(read) = &outcome {
                        batch_bytes = batch_bytes.saturating_add(read.metadata.len());
                    }
                    batch.push(outcome);
                    false
                }
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => true,
            };
            let stopped = shared.stopped();
            let batch_limit = if self.root.progress.handled >= 512 {
                LARGE_SCAN_BATCH
            } else {
                BATCH_FILES
            };
            if finished
                || stopped
                || batch.len() >= batch_limit
                || batch_bytes >= BATCH_SOURCE_BYTES
                || clock.last_progress.elapsed() >= PROGRESS_INTERVAL
            {
                // Finished work is kept even when the scan is cancelled.
                self.commit(&mut batch)?;
                batch_bytes = 0;
                self.flush_notices()?;
                if finished || stopped {
                    return Ok(());
                }
                self.publish(shared, Some(&mut clock), false);
            }
        }
    }

    /// Copy shared counters into the folder's progress and tell the observer.
    fn publish(&mut self, shared: &Shared<'_>, clock: Option<&mut Clock>, force: bool) {
        let progress = &mut self.root.progress;
        progress.visited = shared.visited.load(Relaxed);
        // The early count gives the total; the reading walk is the authority once done
        // (files may appear or vanish mid-scan, so never show fewer than were found).
        let dispatched = shared.discovered.load(Relaxed);
        let walked = shared.walk_done.load(Relaxed);
        progress.discovered = if walked {
            dispatched
        } else {
            dispatched.max(shared.counted.load(Relaxed))
        };
        progress.walk_complete = walked || shared.count_done.load(Relaxed);
        progress.bytes_read = shared.bytes_read.load(Relaxed);
        if let Some(clock) = clock {
            let elapsed = u64::try_from(clock.started.elapsed().as_millis()).unwrap_or(u64::MAX);
            clock.rate.observe(elapsed, progress.handled);
            progress.elapsed_ms = elapsed;
            progress.files_per_minute = clock.rate.files_per_minute(elapsed, progress.handled);
            clock.last_progress = Instant::now();
            if clock.last_save.elapsed() >= SAVE_INTERVAL {
                // Best effort: a failed snapshot only affects crash-recovery display.
                let _ = save_root(self.db, self.root);
                clock.last_save = Instant::now();
            }
        }
        if force || !shared.stopped() {
            self.observer.progress(self.root);
        }
    }

    fn commit(&mut self, batch: &mut Vec<Outcome>) -> Result<(), IndexError> {
        if batch.is_empty() {
            return Ok(());
        }
        let Self {
            db,
            root,
            notices,
            generation,
            activity,
            seen,
            ..
        } = self;
        let writer = Writer {
            live: self.observer,
            root_id: root.id.clone(),
            root_dir: Arc::clone(&self.root_dir),
            generation: *generation,
            activity: *activity,
            readings: self.readings,
        };
        // Counters, issues and notices describe saved rows: if the batch rolls back, so do they.
        let (progress, issues, pending) = (root.progress.clone(), root.issues.len(), notices.len());
        let saved = writing(db).and_then(|tx| {
            for outcome in batch.drain(..) {
                let path = match &outcome {
                    Outcome::Notice { path, .. } | Outcome::Metadata { path, .. } => path,
                    Outcome::Read(read) => &read.path,
                    Outcome::Stream(job) => &job.path,
                    Outcome::Unchanged(_) => continue,
                };
                let _work = self.observer.working(0, ScanPhase::Saving, Some(path));
                writer.apply(&tx, root, notices, seen, outcome)?;
            }
            let _commit = self.observer.working(0, ScanPhase::Saving, None);
            tx.commit().map_err(|e| db_error(&e))
        });
        if let Err(error) = saved {
            batch.clear();
            root.progress = progress;
            root.issues.truncate(issues);
            notices.truncate(pending);
            return Err(error);
        }
        if self.notices.len() >= 64 {
            self.flush_notices()?;
        }
        Ok(())
    }

    /// Counts files that need nothing saved.
    fn unchanged(&mut self, files: &[known::Unchanged]) -> Result<(), IndexError> {
        let last = files.last().map(|file| file.path.as_str());
        let _work = self.observer.working(0, ScanPhase::Checking, last);
        for file in files {
            self.seen.insert(file.row);
            let (root, notices, note) = (&mut *self.root, &mut self.notices, file.note.as_deref());
            if file.state == ExtractionState::Failed {
                root.progress.failed += 1;
                let note = note.unwrap_or_default();
                note_of_file(root, notices, NoticeKind::Failed, &file.path, note);
            } else {
                root.progress.reused += 1;
                extraction_notice(root, notices, &file.path, file.state, note);
            }
            settle(root, &file.path, file.media_type.as_deref());
        }
        if self.notices.len() >= 64 {
            self.flush_notices()?;
        }
        Ok(())
    }

    /// Large files: the bounded streaming text reader, else the ordinary path, on the
    /// writer thread because both write as they read.
    fn stream(&mut self, job: Job, shared: &Shared<'_>) -> Result<(), IndexError> {
        let Job {
            mut file,
            name,
            path,
            metadata,
        } = job;
        let _work = self.observer.working(0, ScanPhase::Reading, Some(&path));
        let bytes_before = self.root.progress.bytes_read;
        let result = self.file(&mut file, &name, &path, &metadata);
        let streamed = self.root.progress.bytes_read.saturating_sub(bytes_before);
        shared.bytes_read.fetch_add(streamed, Relaxed);
        // What the file was read as, so a name-only guess (a `.ts` "video") cannot
        // outvote what its contents turned out to be.
        let media_type = result.as_ref().ok().cloned().flatten();
        if let Err(error) = result {
            // Cancellation is not a failed replacement: retain the previous version.
            if self.observer.cancelled() {
                return Ok(());
            }
            if is_changing(&error)
                && let Some(kept) = known::kept(
                    self.db,
                    &self.root.id,
                    &path,
                    self.root.scan_options.documents,
                )
            {
                self.readings
                    .interrupted(&self.root.id, &path, metadata.len());
                keep(self.root, &mut self.notices, &mut self.seen, &kept);
                return Ok(());
            }
            self.root.progress.failed += 1;
            self.notice(NoticeKind::Failed, &path, &error.to_string())?;
            let writer = Writer::of(self);
            let tx = writing(self.db)?;
            writer.metadata_only(
                &tx,
                &path,
                &metadata,
                ExtractionState::Failed,
                &error.to_string(),
                &mut self.seen,
            )?;
            tx.commit().map_err(|e| db_error(&e))?;
        }
        // A file cancelled mid-stream was not saved, so it has not settled.
        if !self.observer.cancelled() {
            settle(self.root, &path, media_type.as_deref());
        }
        Ok(())
    }

    /// The media type the file was saved as, when it was read.
    fn file(
        &mut self,
        file: &mut cap_std::fs::File,
        name: &str,
        path: &str,
        before: &Metadata,
    ) -> Result<Option<String>, IndexError> {
        if self.stream_text(file, path, before)? {
            return Ok(Some("text/plain".to_owned()));
        }
        let budget = self.root.scan_options.documents;
        let source_limit = budget.source_bytes();
        if before.len() > source_limit {
            let note = format!(
                "This file is larger than the {} MB this folder reads of a document. Its name and size can be searched, but what is in it was not read. Choose a larger size under How large a document may be, in Settings for this folder, or split the document. Plain text is read at any size.",
                source_limit / (1024 * 1024)
            );
            let writer = Writer::of(self);
            let tx = writing(self.db)?;
            let state = ExtractionState::MetadataOnly;
            writer.metadata_only(&tx, path, before, state, &note, &mut self.seen)?;
            tx.commit().map_err(|e| db_error(&e))?;
            self.root.progress.skipped += 1;
            self.notice(NoticeKind::Unreadable, path, &note)?;
            return Ok(None);
        }
        let mut bytes = Vec::new();
        let mut buffer = vec![0_u8; 64 * 1024];
        // One byte more than the size shows whether that size is true.
        let mut reader = file.by_ref().take(before.len() + 1);
        loop {
            if self.observer.cancelled() {
                return Ok(None);
            }
            let count = reader.read(&mut buffer).map_err(|e| io_error(&e))?;
            if count == 0 {
                break;
            }
            bytes.try_reserve(count).map_err(|_| IndexError("Not enough memory to read this document. Choose a lower document budget or retry after closing other apps.".into()))?;
            bytes.extend_from_slice(&buffer[..count]);
            self.root.progress.bytes_read += count as u64;
        }
        whole(
            bytes.len(),
            before,
            &file.metadata().map_err(|e| io_error(&e))?,
        )?;
        let read = ReadFile {
            name: name.to_owned(),
            path: path.to_owned(),
            metadata: before.clone(),
            content_hash: digest(&bytes),
            prepared: Some(prepare(path, name, &bytes, budget, Some(self.observer))?),
            bytes: None,
            _reservation: None,
        };
        if self.observer.cancelled() {
            return Ok(None);
        }
        let writer = Writer::of(self);
        let Self {
            db, root, notices, ..
        } = self;
        let tx = writing(db)?;
        let media_type = writer.read(&tx, root, notices, read)?;
        tx.commit().map_err(|e| db_error(&e))?;
        Ok(media_type)
    }

    fn file_id(&self, path: &str, physical: &str) -> Result<String, IndexError> {
        file_id(
            self.db,
            &self.root.id,
            &self.root_dir,
            self.generation,
            path,
            physical,
        )
    }
}

/// The writer's view of one scan: everything needed to save an outcome in a transaction.
struct Writer<'a> {
    live: &'a activity::Live<'a>,
    root_id: String,
    root_dir: Arc<Dir>,
    generation: i64,
    activity: i64,
    readings: &'a super::readings::Readings,
}

impl<'a> Writer<'a> {
    fn of(scan: &Scan<'a>) -> Self {
        Self {
            live: scan.observer,
            root_id: scan.root.id.clone(),
            root_dir: Arc::clone(&scan.root_dir),
            generation: scan.generation,
            activity: scan.activity,
            readings: scan.readings,
        }
    }

    fn apply(
        &self,
        tx: &Connection,
        root: &mut IndexedRoot,
        notices: &mut Vec<super::report::PendingNotice>,
        seen: &mut known::Seen,
        outcome: Outcome,
    ) -> Result<(), IndexError> {
        match outcome {
            Outcome::Notice {
                kind,
                path,
                message,
                tally,
            } => {
                count(root, tally);
                note(root, notices, kind, &path, &message);
            }
            Outcome::Metadata {
                path,
                metadata,
                state,
                note: detail,
                notice,
                tally,
                why,
            } => {
                if why == Refusal::Changing
                    && let Some(kept) =
                        known::kept(tx, &self.root_id, &path, root.scan_options.documents)
                {
                    self.readings
                        .interrupted(&self.root_id, &path, metadata.len());
                    keep(root, notices, seen, &kept);
                    return Ok(());
                }
                count(root, tally);
                note_of_file(root, notices, notice, &path, &detail);
                let id = self.metadata_only(tx, &path, &metadata, state, &detail, seen)?;
                if why == Refusal::Undecoded {
                    known::remember_undecoded(tx, &id, root.scan_options.documents)?;
                }
                settle(root, &path, None);
            }
            Outcome::Read(read) => {
                let path = read.path.clone();
                let metadata = read.metadata.clone();
                // Each file is atomic inside the batch: a failure rolls back only its rows.
                tx.execute_batch("SAVEPOINT scan_file")
                    .map_err(|e| db_error(&e))?;
                match self.read(tx, root, notices, *read) {
                    Ok(media_type) => {
                        tx.execute_batch("RELEASE scan_file")
                            .map_err(|e| db_error(&e))?;
                        settle(root, &path, media_type.as_deref());
                    }
                    Err(error) => {
                        tx.execute_batch("ROLLBACK TO scan_file; RELEASE scan_file")
                            .map_err(|e| db_error(&e))?;
                        root.progress.failed += 1;
                        note_of_file(root, notices, NoticeKind::Failed, &path, &error.0);
                        // Like any failed read: keep its metadata in this generation so a
                        // completed walk never mistakes a present file for a removed one.
                        self.metadata_only(
                            tx,
                            &path,
                            &metadata,
                            ExtractionState::Failed,
                            &error.0,
                            seen,
                        )?;
                        settle(root, &path, None);
                    }
                }
            }
            Outcome::Stream(_) | Outcome::Unchanged(_) => {
                unreachable!("streams and unchanged files are handled outside batches")
            }
        }
        Ok(())
    }

    /// Returns the file's id.
    fn metadata_only(
        &self,
        tx: &Connection,
        path: &str,
        metadata: &Metadata,
        state: ExtractionState,
        note: &str,
        seen: &mut known::Seen,
    ) -> Result<String, IndexError> {
        let physical = identity(metadata);
        let shortened = crate::notes::shortened(note);
        let note = shortened.as_deref().unwrap_or(note);
        let id = file_id(
            tx,
            &self.root_id,
            &self.root_dir,
            self.generation,
            path,
            &physical,
        )?;
        let file = CatalogFile {
            id: &id,
            path,
            identity: &physical,
            metadata,
        };
        // Such a file is looked at in every scan. Usually it is as it was.
        if let Some(row) = file.saved_as(tx, state, note)? {
            seen.insert(row);
            return Ok(id);
        }
        file.save(tx, &self.root_id, self.generation, None, state, Some(note))?;
        super::history::observe(tx, &id, self.activity)?;
        Ok(id)
    }

    /// Save a read file; returns its media type for classification. The writer's view
    /// of the database is authoritative: a reader that skipped extraction because a
    /// version looked known is re-checked here.
    fn read(
        &self,
        tx: &Connection,
        root: &mut IndexedRoot,
        notices: &mut Vec<super::report::PendingNotice>,
        read: ReadFile,
    ) -> Result<Option<String>, IndexError> {
        let ReadFile {
            name,
            path,
            metadata: before,
            content_hash,
            prepared,
            bytes,
            _reservation,
        } = read;
        let budget = root.scan_options.documents;
        let physical = identity(&before);
        let file_id = file_id(
            tx,
            &self.root_id,
            &self.root_dir,
            self.generation,
            &path,
            &physical,
        )?;
        let version = version_id(budget, &file_id, &content_hash);
        let known: bool = tx
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM index_versions WHERE id=?1)")
            .and_then(|mut statement| statement.query_row([&version], |r| r.get(0)))
            .map_err(|error| db_error(&error))?;
        let prepared = match (known, prepared) {
            (true, _) => None,
            (false, Some(prepared)) => Some(prepared),
            // The reader judged from committed state (e.g. before a rename in this batch)
            // that the version was saved; the writer disagrees, so it extracts after all.
            (false, None) => match bytes {
                Some(bytes) => Some(prepare(&path, &name, &bytes, budget, None)?),
                None => {
                    return Err(IndexError(
                        "This file changed while being read. Read the folder again to retry."
                            .into(),
                    ));
                }
            },
        };
        let modified = before
            .modified()
            .ok()
            .and_then(|t| t.into_std().duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| t.as_secs());
        let entry = CatalogFile {
            id: &file_id,
            path: &path,
            identity: &physical,
            metadata: &before,
        };
        let (state, detail, media_type) = if let Some(prepared) = prepared {
            let partial = prepared.partial;
            let mask = prepared.mask;
            let prepared = prepared.content;
            let state = if prepared.raw.is_some() || prepared.text.trim().is_empty() {
                ExtractionState::MetadataOnly
            } else if partial {
                ExtractionState::PartialText
            } else {
                ExtractionState::Text
            };
            let note = if state == ExtractionState::MetadataOnly {
                prepared.attachment.note.or_else(|| Some("No words could be read in this file. You can still find it by its name. Add it to a chat to ask about it.".into()))
            } else {
                prepared.attachment.note
            };
            entry.save(
                tx,
                &self.root_id,
                self.generation,
                Some(&version),
                state,
                None,
            )?;
            tx.execute_cached("INSERT INTO index_versions(id,file_id,digest,mime,note,observed,modified,extractor_revision,generated_by,partial) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![version, file_id, content_hash, prepared.attachment.mime_type, note, i64::try_from(now()).expect("current Unix time fits i64"), modified.and_then(|v| i64::try_from(v).ok()),super::history::EXTRACTOR_REVISION,self.activity,partial]).map_err(|error| db_error(&error))?;
            if let Some(mask) = mask {
                let (w, h) = mask.dimensions();
                tx.execute_cached(
                    "INSERT INTO index_masks(version_id,width,height,bits) VALUES(?1,?2,?3,?4)",
                    params![
                        version,
                        u16::try_from(w).expect("bounded mask width"),
                        u16::try_from(h).expect("bounded mask height"),
                        mask.packed()
                    ],
                )
                .map_err(|e| db_error(&e))?;
            }
            let source_text =
                if matches!(state, ExtractionState::Text | ExtractionState::PartialText) {
                    prepared.text.as_str()
                } else {
                    ""
                };
            let scrubbed = if source_text.is_empty() {
                None
            } else {
                let scan = sovra_core::secrets_scan::redact_secrets(source_text);
                if scan.count > 0 {
                    tracing::debug!(
                        path = %path,
                        redacted_count = scan.count,
                        "redacted secrets before indexing file text"
                    );
                    Some(scan.redacted)
                } else {
                    None
                }
            };
            let source_text = scrubbed.as_deref().unwrap_or(source_text);
            let mut context = sovra_core::file_index::PassageContext::new(&path, source_text, None);
            for (ordinal, chunk) in chunks(source_text).into_iter().enumerate() {
                self.live.saving_passage(ordinal as u64 + 1);
                let stored = context.passage(chunk.start_line, chunk.body);
                let chunk_id = digest(stored.as_bytes());
                tx.execute_cached(
                    "INSERT INTO index_chunks(id,body) VALUES(?1,?2) ON CONFLICT(id) DO NOTHING",
                    params![chunk_id, stored],
                )
                .map_err(|error| db_error(&error))?;
                tx.execute_cached("INSERT INTO index_version_chunks(version_id,ordinal,chunk_id,start_line,end_line) VALUES(?1,?2,?3,?4,?5)",
                    params![version, i64::try_from(ordinal).expect("bounded text chunk count"), chunk_id, chunk.start_line, chunk.end_line]).map_err(|error| db_error(&error))?;
            }
            (state, note, Some(prepared.attachment.mime_type))
        } else {
            let (has_text, note, partial, mime): (bool, Option<String>, bool, Option<String>) = tx
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM index_version_chunks WHERE version_id=?1),note,partial,mime FROM index_versions WHERE id=?1",
                )
                .and_then(|mut statement| {
                    statement.query_row([&version], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })
                })
                .map_err(|e| db_error(&e))?;
            let state = if has_text && partial {
                ExtractionState::PartialText
            } else if has_text {
                ExtractionState::Text
            } else {
                ExtractionState::MetadataOnly
            };
            entry.save(
                tx,
                &self.root_id,
                self.generation,
                Some(&version),
                state,
                None,
            )?;
            (state, note, mime)
        };
        super::history::observe(tx, &file_id, self.activity)?;
        extraction_notice(root, notices, &path, state, detail.as_deref());
        if known {
            root.progress.reused += 1;
        } else {
            root.progress.indexed += 1;
        }
        Ok(media_type)
    }
}

const CHANGING: &str = "The file changed while being read. Read the folder again to retry.";

fn changing() -> IndexError {
    IndexError(CHANGING.into())
}

/// Whether a file could not be read because another program was changing it.
fn is_changing(error: &IndexError) -> bool {
    error.0 == CHANGING
}

/// Leaves the last reading of a file in place that was changing while it was read, as a
/// scan that was stopped does. Without it the file's text, findings and vectors would go,
/// and all of them would be made again at the next look.
fn keep(
    root: &mut IndexedRoot,
    notices: &mut Vec<super::report::PendingNotice>,
    seen: &mut known::Seen,
    kept: &known::Unchanged,
) {
    seen.insert(kept.row);
    root.progress.reused += 1;
    note(
        root,
        notices,
        NoticeKind::Partial,
        &kept.path,
        "This file was changing while Sovra read it. What was read from it before is kept until it can be read whole.",
    );
    settle(root, &kept.path, kept.media_type.as_deref());
}

/// Checks that what was read is the whole saved file. The kernel and some connected
/// services make files up when they are opened and state a size that is not true; the
/// memory set aside for a file relies on that size.
fn whole(read: usize, before: &Metadata, after: &Metadata) -> Result<(), IndexError> {
    if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return Err(changing());
    }
    if read as u64 != before.len() {
        return Err(IndexError(
            "This file does not hold the amount of data its size states, so it was left out. The system or a connected service makes such files up when they are opened. Save a copy as an ordinary file to include it."
                .into(),
        ));
    }
    Ok(())
}

/// Extract with panic isolation: a decoder bug on one damaged file becomes that file's
/// "couldn't be read" notice instead of ending the scan of the rest.
fn prepare(
    label: &str,
    name: &str,
    bytes: &[u8],
    budget: DocumentBudget,
    observer: Option<&dyn ScanObserver>,
) -> Result<crate::PreparedFile, IndexError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::prepare_indexed_bytes(label, name, bytes, budget, observer)
    }))
    .map_err(|_| {
        IndexError(
            "This file could not be read safely. It may be damaged; open it in its own app to check."
                .into(),
        )
    })?
    .map_err(|e| IndexError(e.to_string()))
}

fn extraction_notice(
    root: &mut IndexedRoot,
    notices: &mut Vec<super::report::PendingNotice>,
    path: &str,
    state: ExtractionState,
    detail: Option<&str>,
) {
    let (kind, otherwise) = match state {
        ExtractionState::MetadataOnly => (
            NoticeKind::Unreadable,
            "No words could be read in this file.",
        ),
        ExtractionState::PartialText => (
            NoticeKind::Partial,
            "Some content could not be read. Check the original file.",
        ),
        ExtractionState::Text | ExtractionState::Failed => return,
    };
    match detail {
        Some(detail) => note_of_file(root, notices, kind, path, detail),
        None => note(root, notices, kind, path, otherwise),
    }
}

/// Reports something about an entry that has no saved note of its own.
fn note(
    root: &mut IndexedRoot,
    notices: &mut Vec<super::report::PendingNotice>,
    kind: NoticeKind,
    path: &str,
    message: &str,
) {
    issue(root, &format!("{path}: {message}"));
    notices.push(super::report::PendingNotice {
        kind,
        path: path.into(),
        message: Some(message.into()),
    });
}

/// Reports the note that is saved with the file itself.
fn note_of_file(
    root: &mut IndexedRoot,
    notices: &mut Vec<super::report::PendingNotice>,
    kind: NoticeKind,
    path: &str,
    saved: &str,
) {
    issue(root, &format!("{path}: {saved}"));
    notices.push(super::report::PendingNotice {
        kind,
        path: path.into(),
        message: None,
    });
}

fn count(root: &mut IndexedRoot, tally: Tally) {
    match tally {
        Tally::Skipped => root.progress.skipped += 1,
        Tally::Failed => root.progress.failed += 1,
    }
}

/// A discovered file's outcome is final: count it, classify it, show it as "now reading".
fn settle(root: &mut IndexedRoot, path: &str, media_type: Option<&str>) {
    let progress = &mut root.progress;
    progress.handled += 1;
    *progress
        .kinds
        .entry(ontology::classify(media_type, path))
        .or_default() += 1;
    if let Some(area) = ontology::life_area(path) {
        *progress.areas.entry(area).or_default() += 1;
    }
    match &mut progress.current {
        Some(current) => {
            current.clear();
            current.push_str(path);
        }
        None => progress.current = Some(path.to_owned()),
    }
}

/// Decoder changes create new snapshots on refresh, never relabel old citations or
/// reuse text produced with outdated format/size handling.
fn version_id(budget: DocumentBudget, file_id: &str, content_hash: &str) -> String {
    digest(
        format!(
            "{}\0{budget:?}\0{file_id}\0{content_hash}",
            super::history::EXTRACTOR_REVISION
        )
        .as_bytes(),
    )
}

fn file_id(
    db: &Connection,
    root_id: &str,
    root_dir: &Dir,
    generation: i64,
    path: &str,
    physical: &str,
) -> Result<String, IndexError> {
    if let Some(id) = db
        .prepare_cached("SELECT id FROM index_files WHERE root_id=?1 AND path=?2")
        .and_then(|mut stmt| stmt.query_row(params![root_id, path], |r| r.get::<_, String>(0)))
        .optional()
        .map_err(|error| db_error(&error))?
    {
        return Ok(id);
    }
    // A unique filesystem identity permits rename preservation. Hard links
    // keep separate path entries; ambiguous identities never merge records.
    if !physical.is_empty() {
        let mut query = db
            .prepare_cached(
                "SELECT id,path FROM index_files WHERE root_id=?1 AND identity=?2 LIMIT 2",
            )
            .map_err(|error| db_error(&error))?;
        let candidates = query
            .query_map(params![root_id, physical], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|error| db_error(&error))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| db_error(&error))?;
        if let [(id, old_path)] = candidates.as_slice()
            && root_dir
                .symlink_metadata(old_path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(id.clone());
        }
    }
    Ok(digest(
        format!("{root_id}\0{path}\0{physical}\0{generation}").as_bytes(),
    ))
}

struct CatalogFile<'a> {
    id: &'a str,
    path: &'a str,
    identity: &'a str,
    metadata: &'a Metadata,
}

/// Whole seconds, as saved.
fn seconds(time: std::io::Result<cap_std::time::SystemTime>) -> Option<i64> {
    time.ok()
        .and_then(|time| time.into_std().duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
}

fn state_key(state: ExtractionState) -> &'static str {
    match state {
        ExtractionState::Text => "text",
        ExtractionState::PartialText => "partial_text",
        ExtractionState::MetadataOnly => "metadata_only",
        ExtractionState::Failed => "failed",
    }
}

impl CatalogFile<'_> {
    /// The row of this file when it already says exactly this, without a version.
    fn saved_as(
        &self,
        db: &Connection,
        state: ExtractionState,
        note: &str,
    ) -> Result<Option<i64>, IndexError> {
        db.prepare_cached(
            "SELECT rowid FROM index_files WHERE id=?1 AND path=?2 AND identity=?3 AND available=1
             AND current_version IS NULL AND byte_size IS ?4 AND modified IS ?5 AND created IS ?6
             AND extraction=?7 AND detail=?8",
        )
        .and_then(|mut statement| {
            statement
                .query_row(
                    params![
                        self.id,
                        self.path,
                        self.identity,
                        i64::try_from(self.metadata.len()).ok(),
                        seconds(self.metadata.modified()),
                        seconds(self.metadata.created()),
                        state_key(state),
                        note,
                    ],
                    |row| row.get(0),
                )
                .optional()
        })
        .map_err(|e| db_error(&e))
    }

    /// Insert the complete catalogue row before storing a new version. Both
    /// the initial entry and an update maintain the secondary indexes once.
    /// A file with a version has that version's note; `note` is for one without.
    fn save(
        &self,
        db: &Connection,
        root_id: &str,
        generation: i64,
        version: Option<&str>,
        state: ExtractionState,
        note: Option<&str>,
    ) -> Result<(), IndexError> {
        let (name, directory, extension) = super::catalogue::path_parts_borrowed(self.path);
        let metadata = self.metadata;
        db.execute_cached(
            "INSERT INTO index_files(
                id,root_id,path,identity,current_version,generation,available,filename,directory,
                extension,byte_size,observed,modified,created,extraction,detail
             ) VALUES(?1,?2,?3,?4,?5,?6,1,?7,?8,?9,?10,?11,?12,?13,?14,?15)
             ON CONFLICT(id) DO UPDATE SET
                path=excluded.path,identity=excluded.identity,current_version=excluded.current_version,
                generation=excluded.generation,available=1,filename=excluded.filename,
                directory=excluded.directory,extension=excluded.extension,byte_size=excluded.byte_size,
                observed=excluded.observed,modified=excluded.modified,created=excluded.created,
                extraction=excluded.extraction,detail=excluded.detail",
            params![
                self.id,
                root_id,
                self.path,
                self.identity,
                version,
                generation,
                name,
                directory,
                extension,
                i64::try_from(metadata.len()).ok(),
                i64::try_from(now()).expect("Unix time fits i64"),
                seconds(metadata.modified()),
                seconds(metadata.created()),
                state_key(state),
                note,
            ],
        )
        .map_err(|e| db_error(&e))?;
        // Whatever was tried with its former contents says nothing about these.
        db.execute_cached("DELETE FROM index_undecoded WHERE file_id=?1", [self.id])
            .map_err(|e| db_error(&e))?;
        Ok(())
    }
}

pub(super) fn identity(metadata: &Metadata) -> String {
    use cap_fs_ext::MetadataExt as _;
    format!(
        "{}:{}:{:?}",
        metadata.dev(),
        metadata.ino(),
        metadata.created().ok()
    )
}

/// Keeps an example for the folder's card. The scan report has every notice in full;
/// these go along with each progress update.
pub(super) fn issue(root: &mut IndexedRoot, message: &str) {
    if root.issues.len() < MAX_INDEX_ISSUES {
        root.issues.push(crate::notes::cut(message, ISSUE_BYTES));
    }
}

struct TextChunk<'a> {
    body: &'a str,
    start_line: u32,
    end_line: u32,
    /// Non-overlapping end byte offset in the input string so streaming and exact
    /// reconstruction never duplicate overlap bytes.
    next_start: usize,
}

/// Sized so even a worst-case 4-byte UTF-8 `Source:`/`Section:` prefix fits alongside
/// the full chunk body within `MAX_EMBEDDING_TEXT_BYTES` (8,196 bytes) without truncation.
const MAX_CHUNK_BYTES: usize = 6_656;
/// Small word-aligned overlap between consecutive chunks so facts straddling a boundary
/// remain intact in at least one chunk.
pub(super) const CHUNK_OVERLAP_BYTES: usize = 192;
/// How far a cut may move forward to reach a line end or a gap between words.
const BREAK_WINDOW: usize = 256;

/// Finds a word- or line-aligned overlap start within `[core_start - max_overlap, core_start]`.
fn overlap_start(text: &str, core_start: usize, max_overlap: usize) -> usize {
    if core_start == 0 || max_overlap == 0 {
        return core_start;
    }
    let earliest = text.ceil_char_boundary(core_start.saturating_sub(max_overlap));
    if earliest >= core_start {
        return core_start;
    }
    let window = &text[earliest..core_start];
    if let Some(pos) = window.find('\n') {
        let candidate = earliest + pos + 1;
        if candidate < core_start {
            return candidate;
        }
    }
    if let Some((pos, ch)) = window.char_indices().find(|(_, ch)| ch.is_whitespace()) {
        let candidate = earliest + pos + ch.len_utf8();
        if candidate < core_start {
            return candidate;
        }
    }
    earliest
}

/// Moves a content-defined cut to the next line end, or failing that the next gap
/// between words. Each passage is searched on its own, so a word cut in two is two
/// fragments that match nothing, and the only mention of a name or a number in a
/// file could not be found. The passage stays within the size limit; a run with no
/// gap in reach keeps the cut it was given.
fn word_break(text: &str, start: usize, cut: usize) -> usize {
    if cut == 0 || cut >= text.len() || text.as_bytes()[cut - 1] == b'\n' {
        return cut;
    }
    let limit = text.floor_char_boundary(
        (cut + BREAK_WINDOW)
            .min(start + MAX_CHUNK_BYTES)
            .min(text.len()),
    );
    if limit <= cut {
        return cut;
    }
    let window = &text[cut..limit];
    if let Some(at) = window.find('\n') {
        return cut + at + 1;
    }
    if text[..cut]
        .chars()
        .next_back()
        .is_some_and(char::is_whitespace)
    {
        return cut;
    }
    window
        .char_indices()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(cut, |(at, ch)| cut + at + ch.len_utf8())
}

fn chunks(text: &str) -> Vec<TextChunk<'_>> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut line = 1_u32;
    // Max leaves room for the path and section prefix (even 4-byte UTF-8).
    // Embeddings reject text over 8,196 bytes.
    for chunk in fastcdc::v2020::FastCDC::new(text.as_bytes(), 512, 2048, MAX_CHUNK_BYTES) {
        let end = word_break(
            text,
            start,
            text.floor_char_boundary(chunk.offset + chunk.length),
        );
        if end <= start {
            continue;
        }
        let core_len = end - start;
        let max_overlap = CHUNK_OVERLAP_BYTES.min(MAX_CHUNK_BYTES.saturating_sub(core_len));
        let chunk_start = if result.is_empty() {
            start
        } else {
            overlap_start(text, start, max_overlap)
        };
        let body = &text[chunk_start..end];
        let overlap_newlines = u32::try_from(
            text[chunk_start..start]
                .bytes()
                .filter(|b| *b == b'\n')
                .count(),
        )
        .unwrap_or(u32::MAX);
        let core_newlines = u32::try_from(text[start..end].bytes().filter(|b| *b == b'\n').count())
            .unwrap_or(u32::MAX);
        let start_line = line.saturating_sub(overlap_newlines);
        let body_newlines = overlap_newlines.saturating_add(core_newlines);
        result.push(TextChunk {
            body,
            start_line,
            end_line: start_line
                .saturating_add(body_newlines)
                .saturating_sub(u32::from(body.ends_with('\n'))),
            next_start: end,
        });
        line = line.saturating_add(core_newlines);
        start = end;
    }
    result
}

fn escaped_path(path: &Path) -> String {
    path.as_os_str()
        .as_encoded_bytes()
        .iter()
        .copied()
        .flat_map(std::ascii::escape_default)
        .map(char::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn escaped_paths_preserve_distinct_non_unicode_names_without_filesystem_support() {
        use std::os::unix::ffi::OsStringExt as _;
        let paths = [0xfe, 0xff].map(|byte| {
            let name = std::ffi::OsString::from_vec(vec![b'n', byte]);
            escaped_path(Path::new(&name))
        });
        assert_eq!(paths, ["n\\xfe", "n\\xff"]);
    }

    fn reconstruct(text: &str, parts: &[TextChunk<'_>]) -> String {
        let mut out = String::new();
        let mut cursor = 0;
        for part in parts {
            let core_offset = part.next_start - part.body.len();
            assert!(core_offset <= cursor);
            out.push_str(&text[cursor..part.next_start]);
            cursor = part.next_start;
        }
        out
    }

    #[test]
    fn content_chunks_preserve_utf8_and_reuse_unmodified_regions_after_an_insertion() {
        use std::fmt::Write as _;
        let mut text = String::new();
        for n in 0_u64..10_000 {
            let _ = writeln!(text, "Line {n}: flowering cây 🌳 {}", n * 15_485_863);
        }
        let before = chunks(&text);
        assert_eq!(reconstruct(&text, &before), text);
        // Consecutive chunks overlap smoothly so facts near boundaries stay intact.
        assert!(
            before
                .windows(2)
                .any(|w| w[1].start_line <= w[0].end_line && w[1].body.len() <= MAX_CHUNK_BYTES)
        );
        let changed = format!("A new opening paragraph.\n{text}");
        let after = chunks(&changed);
        assert_eq!(reconstruct(&changed, &after), changed);
        let reused = after
            .iter()
            .filter(|chunk| before.iter().any(|old| old.body == chunk.body))
            .count();
        assert!(
            reused > before.len() / 2,
            "{reused} reused of {}",
            before.len()
        );
        assert_eq!(after[0].start_line, 1);
        assert_eq!(after.last().unwrap().end_line, 10_001);
    }

    #[test]
    fn passages_end_between_words_when_a_gap_is_in_reach() {
        use std::fmt::Write as _;
        // No line ends at all: only the gaps between words can be used.
        let mut text = String::new();
        for n in 0_u64..40_000 {
            let _ = write!(text, "invoice{} naïve{} ", n * 7_919, n);
        }
        let parts = chunks(&text);
        assert!(parts.len() > 10);
        assert_eq!(reconstruct(&text, &parts), text);
        for part in &parts[..parts.len() - 1] {
            assert!(part.body.len() <= MAX_CHUNK_BYTES);
            assert!(
                part.body.ends_with(' '),
                "a passage ends inside a word: {:?}",
                &part.body[part.body.len().saturating_sub(24)..]
            );
        }
        // With lines, passages end at line ends.
        let mut lines = String::new();
        for n in 0_u64..4_000 {
            let _ = writeln!(lines, "Entry {n} of ordinary words, value {}.", n * 104_729);
        }
        let parts = chunks(&lines);
        assert!(parts.len() > 10);
        assert!(parts.iter().all(|part| part.body.ends_with('\n')));
        // A run with no gap in reach still gets cut, and nothing is lost.
        let solid = "x".repeat(40_000);
        let parts = chunks(&solid);
        assert_eq!(reconstruct(&solid, &parts), solid);
    }
}
