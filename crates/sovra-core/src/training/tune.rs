//! Teaching a real AI model: download one of a few open chat models, teach it
//! from the person's own text with a small add-on, and talk to the result.
//!
//! This module is the pure part: the list of models and their pinned files,
//! reading a model's shape, the add-on and its file, turning text into lessons,
//! the chat layout, the run's settings and estimates, the commands, the state
//! the page shows and the engine ports. Downloading happens in the runtime; the
//! numbers are worked out by the `sovra-tune` engine behind [`TuneEngine`].

use std::{path::Path, sync::Arc};

mod addon;
mod catalogue;
mod chat;
mod lessons;
mod plan;
mod shape;

pub use addon::{
    AddonBlock, AddonFile, AddonPlan, MAX_ADDON_PARAMETERS, MAX_HEADER_BYTES, TargetModule,
    TunedCard, TunedId, addon_card, decode_addon, encode_addon, frozen_a,
};
pub use catalogue::{
    CONFIG_FILE, CatalogueLicence, CatalogueModel, ModelKey, PinnedFile, TOKENIZER_FILE,
    WEIGHTS_FILE,
};
pub use chat::{
    ChatTurn, MAX_CONTEXT_TOKENS, MAX_MESSAGE_CHARS, MAX_REPLY_CHARS, MAX_REPLY_TOKENS, MAX_TURNS,
    Speaker, TURN_END, TURN_START, check_message, clean_reply, conversation, neutralise,
    turn_closing, turn_opening,
};
pub use lessons::{
    CHECK_EVERY, Lesson, Lessons, MAX_CHECK_LESSONS, PASSAGE_BYTES, lesson_order, lessons, passages,
};
pub use plan::{
    DISK_MARGIN_BYTES, Fit, TunePlan, TuneSettings, check_tune_name, disk_shortfall, estimate_ms,
    lessons_for_bytes, memory_needed, size_words,
};
pub use shape::{DecoderShape, MAX_CONFIG_BYTES, ModelFamily, read_config};

use super::{ChartPoint, SourceSummary, TrainingPreset};

/// Most taught models listed.
pub const MAX_TAUGHT_MODELS: usize = 64;
/// Most chart points kept for a run.
pub const MAX_TUNE_POINTS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuneCommand {
    /// Download the plan's model if it is not here yet (or finish a paused
    /// download), then teach it. One button on the page.
    Teach(Box<TunePlan>),
    /// Download a model without teaching it, such as the model a taught model
    /// was made from after its download was removed.
    Download(ModelKey),
    /// Stop downloading for now. What has arrived is kept for later.
    PauseDownload,
    /// Stop downloading this model and delete what has arrived of it. Other
    /// models' downloads, paused or running, are left alone.
    CancelDownload(ModelKey),
    /// Stop teaching after the current step and save.
    Pause,
    Resume,
    /// Finish now and keep the model as it is: nothing learned is lost.
    Stop,
    /// "Start over": throw a paused run away, with what it had learned so far,
    /// so another can be started. The way out when a paused run can neither be
    /// continued nor finished.
    Discard,
    /// Send a message to a taught model. With `compare`, the model as it was
    /// before teaching answers the same message too.
    Talk {
        model: TunedId,
        message: String,
        compare: bool,
    },
    /// Stop the reply being written.
    StopReply,
    /// Start a new conversation with this taught model.
    NewConversation(TunedId),
    /// Delete a downloaded model to free its disk space. Taught models are
    /// kept; the model is downloaded again when one is used.
    RemoveDownload(ModelKey),
}

impl TuneCommand {
    pub fn validate(&self) -> Result<(), TuneError> {
        match self {
            Self::Teach(plan) => plan.validate(),
            Self::Talk { message, .. } => check_message(message),
            Self::Download(_)
            | Self::PauseDownload
            | Self::CancelDownload(_)
            | Self::Pause
            | Self::Resume
            | Self::Stop
            | Self::Discard
            | Self::StopReply
            | Self::NewConversation(_)
            | Self::RemoveDownload(_) => Ok(()),
        }
    }
}

/// Where one model on the list stands on this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DownloadStatus {
    #[default]
    Missing,
    /// Part of it arrived and the rest can follow.
    Paused {
        received: u64,
    },
    Downloading {
        received: u64,
        bytes_per_second: u64,
    },
    /// Every file arrived; its fingerprint is being checked.
    Checking,
    Ready,
}

impl DownloadStatus {
    pub fn ready(self) -> bool {
        self == Self::Ready
    }

    pub fn active(self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Checking)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelDownload {
    pub key: ModelKey,
    pub status: DownloadStatus,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TunePhase {
    /// The model is downloading; teaching starts when it is here.
    #[default]
    Downloading,
    /// Opening the model and measuring it before it learns anything.
    Preparing,
    Running,
    Pausing,
    Paused,
    /// Measuring the result and saving it.
    Finishing,
    Complete,
}

impl TunePhase {
    pub fn busy(self) -> bool {
        matches!(
            self,
            Self::Downloading | Self::Preparing | Self::Running | Self::Pausing | Self::Finishing
        )
    }
}

/// The current or last teaching run, as the page shows it. Never the text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuneRunState {
    pub name: String,
    pub model: Option<ModelKey>,
    pub preset: Option<TrainingPreset>,
    pub source: Option<SourceSummary>,
    pub phase: TunePhase,
    pub step: u32,
    pub total_steps: u32,
    /// The latest step's loss, in thousandths.
    pub loss_milli: Option<u32>,
    /// Loss on the kept-back lessons before teaching and at the latest check.
    pub check_before_milli: Option<u32>,
    pub check_now_milli: Option<u32>,
    /// Pieces of text learned from each second, measured.
    pub tokens_per_second: u32,
    /// Time spent teaching, not counting pauses.
    pub elapsed_ms: u64,
    /// Time left from the measured speed; `None` until there is one.
    pub eta_ms: Option<u64>,
    /// Oldest first, at most [`MAX_TUNE_POINTS`].
    pub chart: Vec<ChartPoint>,
    /// The taught model, once it is saved.
    pub result: Option<TunedId>,
}

impl TuneRunState {
    pub fn percent(&self) -> u8 {
        if self.total_steps == 0 {
            return 0;
        }
        let percent =
            u64::from(self.step.min(self.total_steps)) * 100 / u64::from(self.total_steps);
        u8::try_from(percent).unwrap_or(100)
    }

    /// Adds one chart point, halving the history when it is full so it always
    /// spans the whole run.
    pub fn record(&mut self, point: ChartPoint) {
        if self.chart.len() >= MAX_TUNE_POINTS {
            let mut index = 0;
            self.chart.retain(|_| {
                index += 1;
                // Keeps the first, third, … point, so the start of the run stays.
                index % 2 == 1
            });
        }
        self.chart.push(point);
    }
}

/// A taught model in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaughtModel {
    pub id: TunedId,
    pub card: TunedCard,
    pub bytes: u64,
}

/// A conversation with one taught model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talk {
    pub model: TunedId,
    /// Oldest first, at most [`MAX_TURNS`].
    pub turns: Vec<ChatTurn>,
    /// A reply is being written: the last turn is the model's, growing.
    pub replying: bool,
    /// Whether the model as it was before teaching answers too.
    pub compare: bool,
    /// The untaught model's answer to the latest message, when comparing.
    pub original: Option<String>,
    pub original_replying: bool,
}

impl Talk {
    pub fn new(model: TunedId) -> Self {
        Self {
            model,
            turns: Vec::new(),
            replying: false,
            compare: false,
            original: None,
            original_replying: false,
        }
    }

    pub fn busy(&self) -> bool {
        self.replying || self.original_replying
    }

    /// Adds a message, dropping the oldest exchange when there are too many.
    pub fn push(&mut self, turn: ChatTurn) {
        self.turns.push(turn);
        while self.turns.len() > MAX_TURNS {
            self.turns.remove(0);
        }
    }
}

/// Everything the "Teach a real AI model" part of the Training page shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuneState {
    /// Whether this Sovra can teach real models at all.
    pub available: bool,
    /// One entry per model on the list, in [`ModelKey::ALL`] order.
    pub downloads: Vec<ModelDownload>,
    /// Free space where models are kept, when known.
    pub free_disk_bytes: Option<u64>,
    pub run: Option<TuneRunState>,
    /// Newest first, at most [`MAX_TAUGHT_MODELS`].
    pub taught: Vec<TaughtModel>,
    pub talk: Option<Talk>,
    pub error: Option<String>,
    pub notice: Option<String>,
}

impl TuneState {
    pub fn download(&self, key: ModelKey) -> DownloadStatus {
        self.downloads
            .iter()
            .find(|download| download.key == key)
            .map(|download| download.status)
            .unwrap_or_default()
    }

    /// A download or a run is going: another cannot start. A run that only
    /// waits for a download nobody is running (paused, failed, or not started
    /// since the app opened) is not work: it holds nothing up.
    pub fn busy(&self) -> bool {
        self.downloads
            .iter()
            .any(|download| download.status.active())
            || self
                .run
                .as_ref()
                .is_some_and(|run| run.phase.busy() && run.phase != TunePhase::Downloading)
    }

    pub fn taught(&self, id: TunedId) -> Option<&TaughtModel> {
        self.taught.iter().find(|model| model.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TuneError {
    #[error(
        "The model's files could not be read. Remove its download and press the button again to fetch a fresh copy."
    )]
    UnreadableModel,
    #[error("Type a message of up to 2,000 characters.")]
    InvalidMessage,
    /// The chosen text cannot be used. The text says why in plain words.
    #[error("{0}")]
    Source(String),
    #[error(
        "This computer does not have enough free memory for that model right now. Close other programs or choose a smaller model."
    )]
    NotEnoughMemory,
    #[error("Teaching could not finish this step. The last saved step is kept.")]
    Step,
    #[error("The saved teaching run is damaged or from another version. It was set aside.")]
    InvalidCheckpoint,
}

/// What one call to [`TuneSession::advance`] did: it reads one lesson, and every
/// `batch` lessons it changes the add-on once (one step).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepReport {
    /// The finished step's mean loss in thousandths, when this call finished a
    /// step.
    pub loss_milli: Option<u32>,
    /// Pieces of text learned from in this call.
    pub tokens: u64,
}

/// Opens downloaded models. Constructed in the composition root; no tensor
/// library crosses this boundary.
pub trait TuneEngine: Send + Sync {
    /// Opens a model whose files the runtime has already checked. Slow: call it
    /// off the UI thread.
    fn open(&self, model: ModelKey, folder: &Path) -> Result<Arc<dyn OpenModel>, TuneError>;
}

/// A model in memory, ready to learn or to talk.
pub trait OpenModel: Send + Sync {
    fn key(&self) -> ModelKey;
    fn shape(&self) -> &DecoderShape;
    /// Starts teaching from `lessons`, or picks up a run from its checkpoint.
    fn teach(
        &self,
        settings: &TuneSettings,
        lessons: &Lessons,
        checkpoint: Option<&[u8]>,
    ) -> Result<Box<dyn TuneSession>, TuneError>;
    /// Writes the next reply in `turns`, with the add-on when there is one and
    /// as the model was published when there is not. `on_text` is called with
    /// the reply so far as it grows; returning `false` stops early. The same
    /// arguments always give the same reply.
    fn reply(
        &self,
        addon: Option<&AddonFile>,
        turns: &[ChatTurn],
        seed: u64,
        on_text: &mut (dyn FnMut(&str) -> bool + Send),
    ) -> Result<String, TuneError>;
}

/// One teaching run. Each call does one bounded piece of work, so the runtime
/// can pause, save and give way to chat between calls.
pub trait TuneSession: Send {
    fn total_steps(&self) -> u32;
    /// Steps done so far.
    fn steps_done(&self) -> u32;
    /// Learns from one lesson; every `batch` lessons the add-on changes once.
    /// A few seconds at most, so pausing is quick.
    fn advance(&mut self) -> Result<StepReport, TuneError>;
    /// Loss on the kept-back lessons, in thousandths. `None` when there are none.
    fn check(&mut self) -> Result<Option<u32>, TuneError>;
    /// Everything needed to carry on later: the add-on, the optimiser's memory
    /// and the step count.
    fn checkpoint(&self) -> Result<Vec<u8>, TuneError>;
    /// The add-on's values as they are now, in [`AddonPlan::blocks`] order.
    fn values(&self) -> Result<Vec<f32>, TuneError>;
}

#[cfg(test)]
mod tests;
