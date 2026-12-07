//! What one teaching run does, chosen for this computer, and how long and how
//! much memory it is expected to need.

use serde::{Deserialize, Serialize};

use super::{AddonPlan, CatalogueModel, ModelKey, PASSAGE_BYTES, TuneError};
use crate::training::{HardwareInfo, TrainingPreset, TrainingSource, check_name};

const GIB: u64 = 1024 * 1024 * 1024;

/// What the person chose: which model, what it learns from, and how thoroughly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunePlan {
    pub model: ModelKey,
    pub source: TrainingSource,
    /// The taught model's name.
    pub name: String,
    pub preset: TrainingPreset,
}

impl TunePlan {
    pub fn validate(&self) -> Result<(), TuneError> {
        check_tune_name(&self.name)?;
        self.source
            .validate()
            .map_err(|error| TuneError::Source(error.to_string()))
    }
}

/// A taught model's name: the same rule as any model's name.
pub fn check_tune_name(name: &str) -> Result<(), TuneError> {
    check_name(name).map_err(|error| TuneError::Source(error.to_string()))
}

/// The numbers a run follows. Chosen by [`TuneSettings::recommended`]; there is
/// nothing for the person to set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuneSettings {
    pub addon: AddonPlan,
    /// Step size in millionths.
    pub learning_rate_micro: u32,
    /// Longest lesson read at once, in pieces of text.
    pub sequence_tokens: u32,
    /// Lessons read before each change to the add-on.
    pub batch: u32,
    /// Times each lesson is read, unless that is fewer than `min_steps`.
    pub passes: u32,
    /// A short text is read more often, so even a few paragraphs teach
    /// something visible.
    pub min_steps: u32,
    pub max_steps: u32,
    /// Measure on the kept-back lessons every this many steps.
    pub check_every: u32,
    /// Processor threads the engine may use.
    pub threads: u16,
    /// Fixes the order lessons are read in.
    pub seed: u64,
}

impl TuneSettings {
    /// The settings for a preset on this computer.
    ///
    /// Two passes over the text at a step size of 0.0005 suit an add-on that
    /// trains only `B` (it needs a larger step than a two-factor one), with a
    /// ceiling on steps so a long text still finishes in a sensible time. The
    /// engine uses every processor thread but one, so the app stays responsive.
    pub fn recommended(preset: TrainingPreset, hardware: &HardwareInfo) -> Self {
        let (passes, min_steps, max_steps) = match preset {
            TrainingPreset::Quick => (1, 10, 20),
            TrainingPreset::Balanced => (2, 25, 100),
            TrainingPreset::Thorough => (3, 50, 400),
        };
        Self {
            addon: AddonPlan::RECOMMENDED,
            learning_rate_micro: 500,
            sequence_tokens: 256,
            batch: 4,
            passes,
            min_steps,
            max_steps,
            check_every: 25,
            threads: threads_for(hardware),
            seed: 7,
        }
    }

    pub fn learning_rate(&self) -> f64 {
        f64::from(self.learning_rate_micro) / 1e6
    }

    /// Steps for `lessons` lessons to learn from: every lesson read `passes`
    /// times, `batch` at a time, between `min_steps` and `max_steps`. With no
    /// lessons, nothing is learned.
    pub fn total_steps(&self, lessons: usize) -> u32 {
        if lessons == 0 {
            return 0;
        }
        let reads = u64::from(self.passes) * lessons as u64;
        let steps = reads.div_ceil(u64::from(self.batch.max(1)));
        let max = self.max_steps.max(1);
        u32::try_from(steps)
            .unwrap_or(u32::MAX)
            .clamp(self.min_steps.clamp(1, max), max)
    }

    /// The step size at `step` (counted from zero) of `total`: rising over the
    /// first tenth, then falling in a straight line to a tenth of the peak.
    pub fn learning_rate_at(&self, step: u32, total: u32) -> f64 {
        let peak = self.learning_rate();
        let total = f64::from(total.max(1));
        let step = f64::from(step);
        let warmup = (total / 10.0).max(1.0);
        if step < warmup {
            peak * (step + 1.0) / warmup
        } else {
            let left = ((total - step) / (total - warmup).max(1.0)).clamp(0.0, 1.0);
            peak * (0.1 + 0.9 * left)
        }
    }

    pub fn validate(&self) -> Result<(), TuneError> {
        let ok = (1..=100_000).contains(&self.learning_rate_micro)
            && (16..=4096).contains(&self.sequence_tokens)
            && (1..=64).contains(&self.batch)
            && (1..=20).contains(&self.passes)
            && (1..=100_000).contains(&self.max_steps)
            && self.min_steps <= self.max_steps
            && (1..=10_000).contains(&self.check_every)
            && (1..=1024).contains(&self.threads)
            && (AddonPlan::RANK.0..=AddonPlan::RANK.1).contains(&self.addon.rank);
        if ok {
            Ok(())
        } else {
            Err(TuneError::UnreadableModel)
        }
    }
}

/// Every thread but one, so the window keeps drawing while the model learns.
fn threads_for(hardware: &HardwareInfo) -> u16 {
    let threads = if hardware.logical_cores == 0 {
        4
    } else {
        hardware.logical_cores
    };
    threads.saturating_sub(1).max(1)
}

/// Lessons a text of `bytes` bytes gives, roughly, before it is read.
pub fn lessons_for_bytes(bytes: u64) -> usize {
    let passages = bytes.div_ceil(PASSAGE_BYTES as u64).max(1);
    // One in ten is kept back for checking.
    usize::try_from(passages - passages / 10).unwrap_or(usize::MAX)
}

/// Processor work per value of the model per piece of text read, counted in
/// multiply-adds: one pass forward and one back (the frozen model needs no
/// changes of its own worked out), plus the work around them.
const WORK_PER_VALUE: u64 = 5;
/// Multiply-adds one processor thread gets through each millisecond in the
/// engine, measured teaching the smallest model on a 16-thread x86-64 desktop
/// (see docs/training.md).
const WORK_PER_THREAD_MS: u64 = 3_500_000;

/// A rough time for a run, in milliseconds, before any of it has run. The live
/// page replaces it with the measured speed once teaching starts.
pub fn estimate_ms(
    model: &CatalogueModel,
    settings: &TuneSettings,
    lessons: usize,
    hardware: &HardwareInfo,
) -> u64 {
    let steps = u64::from(settings.total_steps(lessons));
    // Lessons are shorter than the window on average; the window bounds them.
    let tokens = steps * u64::from(settings.batch) * u64::from(settings.sequence_tokens) * 3 / 4;
    let work = tokens
        .saturating_mul(model.parameters)
        .saturating_mul(WORK_PER_VALUE);
    let threads = u64::from(threads_for(hardware));
    // Checking before and after reads the kept-back lessons twice more.
    work / (threads * WORK_PER_THREAD_MS).max(1) * 11 / 10
}

/// How a model suits this computer's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Comfortable,
    /// It should run, with little memory to spare.
    Tight,
    TooLarge,
    /// The computer's memory is not known.
    Unknown,
}

/// Memory teaching a model needs: its values at four bytes each, a third again
/// for the work in progress (one lesson's worth of intermediate results, the
/// add-on and its optimiser), and a fixed gigabyte for the app and the text.
pub fn memory_needed(model: &CatalogueModel) -> u64 {
    let weights = model.parameters.saturating_mul(4);
    weights.saturating_add(weights / 3).saturating_add(GIB)
}

impl Fit {
    /// `Comfortable` up to half of the computer's memory, `Tight` up to four
    /// fifths.
    pub fn of(model: &CatalogueModel, hardware: &HardwareInfo) -> Self {
        let total = hardware.memory_total_bytes;
        if total == 0 {
            return Self::Unknown;
        }
        let needed = memory_needed(model);
        if needed <= total / 2 {
            Self::Comfortable
        } else if needed <= total / 5 * 4 {
            Self::Tight
        } else {
            Self::TooLarge
        }
    }

    pub fn plain_words(self) -> &'static str {
        match self {
            Self::Comfortable => "Comfortable on this computer.",
            Self::Tight => {
                "Should work on this computer, with little memory to spare. Close other programs first."
            }
            Self::TooLarge => "Needs more memory than this computer has.",
            Self::Unknown => "Sovra could not tell whether it fits this computer's memory.",
        }
    }
}

/// Free space to keep on the disk after a download, so the computer is never
/// left full.
pub const DISK_MARGIN_BYTES: u64 = 512 * 1024 * 1024;

/// How many more bytes must be freed before `remaining` bytes can be
/// downloaded, or `None` when there is room.
pub fn disk_shortfall(remaining: u64, free: u64) -> Option<u64> {
    let needed = remaining.saturating_add(DISK_MARGIN_BYTES);
    (free < needed).then(|| needed - free)
}

/// A download or disk size in plain words: `271 MB`, or `1.4 GB` from a
/// gigabyte up. Decimal units, as disks and downloads are labelled.
pub fn size_words(bytes: u64) -> String {
    const MB: u64 = 1_000_000;
    const GB: u64 = 1_000_000_000;
    let megabytes = (bytes + MB / 2) / MB;
    if megabytes >= 1000 {
        let tenths = (bytes + GB / 20) / (GB / 10);
        format!("{}.{} GB", tenths / 10, tenths % 10)
    } else {
        format!("{} MB", megabytes.max(1))
    }
}
