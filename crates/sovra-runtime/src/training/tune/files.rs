//! Where teaching real models keeps things on disk.
//!
//! ```text
//! training/tune/
//!   models/<slug>/               a downloaded, checked model (never changed)
//!   models/<slug>.partial/       a download in progress or paused
//!   taught/<64 hex>.sovratune    a taught model, named by its content
//!   run.json                     the current or last run: plan, progress, chart
//!   run.txt                      the text it learns from, until it finishes
//!   run.checkpoint               where it is, to carry on after a pause or quit
//! ```
//!
//! A taught model is never changed or deleted. A finished run's text and
//! checkpoint are removed once its taught model is safely written.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sovra_core::{
    group::ContentHash,
    training::{
        ChartPoint, SourceSummary, TrainingPreset,
        tune::{
            MAX_HEADER_BYTES, MAX_TAUGHT_MODELS, ModelKey, TaughtModel, TuneRunState, TuneSettings,
            TunedId, addon_card,
        },
    },
};

use crate::private_storage::{private_directory, private_file, write_private_now};

pub(super) const RUN: &str = "run.json";
pub(super) const TEXT: &str = "run.txt";
pub(super) const CHECKPOINT: &str = "run.checkpoint";
const EXTENSION: &str = "sovratune";
/// A run's notes are a few kilobytes.
const MAX_RUN_BYTES: u64 = 256 * 1024;
/// A checkpoint holds the add-on three times over; the largest listed model's
/// is about 50 MB.
pub(super) const MAX_CHECKPOINT_BYTES: u64 = 256 * 1024 * 1024;
/// A taught model holds its add-on once.
pub(super) const MAX_TAUGHT_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SCANNED_FILES: usize = 4096;

pub(super) fn tune_root(training: &Path) -> PathBuf {
    training.join("tune")
}

pub(super) fn models(root: &Path) -> PathBuf {
    root.join("models")
}

pub(super) fn taught(root: &Path) -> PathBuf {
    root.join("taught")
}

pub(super) fn taught_name(id: TunedId) -> String {
    format!("{}.{EXTENSION}", id.to_hex())
}

/// What the runtime remembers about a run. The person's text is kept apart in
/// [`TEXT`] and never goes in here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RunFile {
    pub name: String,
    pub model: ModelKey,
    pub preset: TrainingPreset,
    pub source: SourceSummary,
    pub settings: TuneSettings,
    pub step: u32,
    pub total_steps: u32,
    pub loss_milli: Option<u32>,
    pub check_before_milli: Option<u32>,
    pub check_now_milli: Option<u32>,
    pub elapsed_ms: u64,
    pub tokens: u64,
    /// `(step, loss, check loss)`, oldest first.
    pub chart: Vec<(u32, u32, Option<u32>)>,
    /// The person pressed "Finish now".
    #[serde(default)]
    pub stopping: bool,
    /// The taught model, once it is written: the run is complete.
    pub result: Option<String>,
}

impl RunFile {
    pub(super) fn result(&self) -> Option<TunedId> {
        self.result
            .as_deref()
            .and_then(|hex| ContentHash::from_hex(hex).ok())
    }

    /// The page's view of the run, with the phase it is in now.
    pub(super) fn state(&self, phase: sovra_core::training::tune::TunePhase) -> TuneRunState {
        let mut state = TuneRunState {
            name: self.name.clone(),
            model: Some(self.model),
            preset: Some(self.preset),
            source: Some(self.source.clone()),
            phase,
            step: self.step,
            total_steps: self.total_steps,
            loss_milli: self.loss_milli,
            check_before_milli: self.check_before_milli,
            check_now_milli: self.check_now_milli,
            tokens_per_second: 0,
            elapsed_ms: self.elapsed_ms,
            eta_ms: None,
            chart: Vec::new(),
            result: self.result(),
        };
        for &(round, loss_milli, check_loss_milli) in &self.chart {
            state.record(ChartPoint {
                round,
                loss_milli,
                check_loss_milli,
            });
        }
        state
    }

    /// Takes the latest numbers from the page's view of the run.
    pub(super) fn update(&mut self, run: &TuneRunState, tokens: u64) {
        self.step = run.step;
        self.total_steps = run.total_steps;
        self.loss_milli = run.loss_milli;
        self.check_before_milli = run.check_before_milli;
        self.check_now_milli = run.check_now_milli;
        self.elapsed_ms = run.elapsed_ms;
        self.tokens = tokens;
        self.chart = run
            .chart
            .iter()
            .map(|point| (point.round, point.loss_milli, point.check_loss_milli))
            .collect();
        self.result = run.result.map(|id| id.to_hex());
    }
}

fn read_own(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    private_file(path)?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "A saved file could not be opened.".to_owned())?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| "A saved file could not be read.".to_owned())?;
    if bytes.len() as u64 > limit {
        return Err("A saved file is larger than it may be.".into());
    }
    Ok(bytes)
}

/// The run's notes, or `None` when there is no run. A damaged file is set
/// aside, not deleted.
pub(super) fn read_run(root: &Path) -> Result<Option<RunFile>, String> {
    let path = root.join(RUN);
    if !path.exists() {
        return Ok(None);
    }
    match read_own(&path, MAX_RUN_BYTES).and_then(|bytes| {
        serde_json::from_slice::<RunFile>(&bytes).map_err(|_| "damaged".to_owned())
    }) {
        Ok(run) if run.settings.validate().is_ok() => Ok(Some(run)),
        Ok(_) | Err(_) => {
            let _ = std::fs::rename(&path, root.join("run.damaged.json"));
            Err(
                "The saved teaching run could not be read, so it was set aside. Start again."
                    .into(),
            )
        }
    }
}

pub(super) fn write_run(root: &Path, run: &RunFile) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(run).map_err(|_| "The teaching run could not be saved.".to_owned())?;
    write_private_now(root, RUN, &bytes)
        .map_err(|_| "The teaching run could not be saved. Check free disk space.".to_owned())
}

pub(super) fn read_text(root: &Path) -> Result<String, String> {
    let bytes = read_own(
        &root.join(TEXT),
        sovra_core::training::MAX_TEXT_BYTES as u64,
    )
    .map_err(|_| {
        "The text this run learns from is missing. Start again with the same text.".to_owned()
    })?;
    String::from_utf8(bytes).map_err(|_| "The text this run learns from is damaged.".to_owned())
}

/// The run's checkpoint: `Ok(None)` only when there is none. One that exists
/// and cannot be read is an error, so the caller never mistakes it for a fresh
/// start and writes over it.
pub(super) fn read_checkpoint(root: &Path) -> Result<Option<Vec<u8>>, String> {
    let path = root.join(CHECKPOINT);
    if !path.exists() {
        return Ok(None);
    }
    read_own(&path, MAX_CHECKPOINT_BYTES).map(Some)
}

/// Puts a checkpoint the engine refused aside, so the run can start over
/// without losing it.
pub(super) fn set_checkpoint_aside(root: &Path) {
    let _ = std::fs::rename(root.join(CHECKPOINT), root.join("run.checkpoint.damaged"));
}

/// Removes what only an unfinished run needed.
pub(super) fn clear_run_work(root: &Path) {
    let _ = std::fs::remove_file(root.join(CHECKPOINT));
    let _ = std::fs::remove_file(root.join(TEXT));
}

/// Writes a taught model under its content name. Already there: left as it is.
pub(super) fn write_taught(root: &Path, bytes: &[u8]) -> Result<TunedId, String> {
    let id = ContentHash::of(bytes);
    let directory = taught(root);
    private_directory(&directory)?;
    let name = taught_name(id);
    if !directory.join(&name).exists() {
        write_private_now(&directory, &name, bytes).map_err(|_| {
            "The taught model could not be saved. Check free disk space, then press Finish now."
                .to_owned()
        })?;
    }
    Ok(id)
}

/// Reads a taught model and checks it is the one its name says.
pub(super) fn read_taught(root: &Path, id: TunedId) -> Result<Vec<u8>, String> {
    let bytes = read_own(&taught(root).join(taught_name(id)), MAX_TAUGHT_BYTES)
        .map_err(|_| "That taught model's file could not be read.".to_owned())?;
    if ContentHash::of(&bytes) != id {
        return Err("That taught model's file is damaged.".into());
    }
    Ok(bytes)
}

/// Every taught model, newest first, at most [`MAX_TAUGHT_MODELS`]. Only each
/// file's card is read.
pub(super) fn scan_taught(root: &Path) -> Vec<TaughtModel> {
    let directory = taught(root);
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    if private_directory(&directory).is_err() {
        return Vec::new();
    }
    let mut models = Vec::new();
    for entry in entries.take(MAX_SCANNED_FILES).flatten() {
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(&format!(".{EXTENSION}")))
            .and_then(|stem| ContentHash::from_hex(stem).ok())
        else {
            continue;
        };
        let path = entry.path();
        // Only the head holds the card, and a taught model is nearly always
        // larger than that: read the head once, whatever the file's size.
        let card = private_file(&path)
            .and_then(|()| {
                let mut head = Vec::new();
                std::fs::File::open(&path)
                    .and_then(|file| {
                        file.take((16 + MAX_HEADER_BYTES) as u64)
                            .read_to_end(&mut head)
                    })
                    .map_err(|_| "unreadable".to_owned())?;
                Ok::<_, String>(head)
            })
            .and_then(|head| addon_card(&head).map_err(|error| error.to_string()));
        let bytes = entry.metadata().map_or(0, |meta| meta.len());
        match card {
            Ok(card) => models.push(TaughtModel { id, card, bytes }),
            Err(error) => {
                tracing::warn!(model = %id.to_hex(), %error, "a taught model is not listed");
            }
        }
    }
    models.sort_by(|a, b| {
        b.card
            .made_unix_ms
            .cmp(&a.card.made_unix_ms)
            .then(a.id.cmp(&b.id))
    });
    models.truncate(MAX_TAUGHT_MODELS);
    models
}

pub(super) fn free_space(root: &Path) -> Option<u64> {
    let mut path = root.to_owned();
    // The folder may not exist yet; its nearest existing parent is on the same disk.
    while !path.exists() {
        path = path.parent()?.to_owned();
    }
    fs2::available_space(&path).ok()
}
