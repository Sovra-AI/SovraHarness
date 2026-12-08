//! Teaching real AI models on this computer's processor.
//!
//! This crate owns the work behind the core `TuneEngine` port: reading a
//! downloaded open chat model (Llama or Qwen2 layout) from its `safetensors` and
//! `tokenizer.json` files, teaching it a small add-on from the person's lessons,
//! and writing replies with or without the add-on. It uses candle, the tensor
//! library Laya already compiles into Sovra, on the processor only, so real
//! models add no second tensor library and no graphics-card code.
//!
//! Files are data: a model's own template program, Python code and pickled
//! weights are never read. The runtime downloads and checks the files; this
//! crate only opens a folder it is given.
//!
//! - [`model`]: the decoder and its add-on, in learning and talking forms.
//! - [`tokens`]: the tokenizer and turning lessons into pieces of text.
//! - [`session`]: one teaching run, its optimiser and its checkpoint.
//! - [`reply`]: writing a reply, piece by piece.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

use sovra_core::training::tune::{
    AddonFile, CONFIG_FILE, ChatTurn, DecoderShape, Lessons, MAX_CONFIG_BYTES, ModelKey, OpenModel,
    TOKENIZER_FILE, TuneEngine, TuneError, TuneSession, TuneSettings, WEIGHTS_FILE, read_config,
};

mod model;
mod reply;
mod session;
mod tokens;

/// Logs why a model could not be read and gives the plain-word error.
pub(crate) fn read_failed(error: impl std::fmt::Display) -> TuneError {
    tracing::warn!(%error, "a downloaded model could not be read");
    TuneError::UnreadableModel
}

/// Logs why a step failed and gives the plain-word error.
pub(crate) fn step_failed(error: impl std::fmt::Display) -> TuneError {
    tracing::warn!(%error, "a teaching or reply step failed");
    TuneError::Step
}

/// The processor engine for real models. One model stays in memory while
/// anything uses it, so teaching and talking to the same model share it.
#[derive(Debug, Default)]
pub struct CandleTuneEngine {
    open: Mutex<Option<(ModelKey, PathBuf, Weak<Opened>)>>,
    /// Held while a model is read from disk, so two callers that both find
    /// nothing open (teaching and talking starting together) read it once and
    /// share it, instead of each holding a copy of its own.
    loading: Mutex<()>,
}

impl CandleTuneEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

impl TuneEngine for CandleTuneEngine {
    fn open(&self, key: ModelKey, folder: &Path) -> Result<Arc<dyn OpenModel>, TuneError> {
        if let Some(model) = self.already_open(key, folder) {
            return Ok(model);
        }
        // The `open` lock is only held to look and to remember, never while
        // loading; this one makes a second caller wait for the first's model.
        let _loading = self
            .loading
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(model) = self.already_open(key, folder) {
            return Ok(model);
        }
        let opened = Arc::new(Opened::load(key, folder)?);
        if let Ok(mut open) = self.open.lock() {
            *open = Some((key, folder.to_owned(), Arc::downgrade(&opened)));
        }
        Ok(opened)
    }
}

impl CandleTuneEngine {
    /// The model for `key` in `folder`, when something still has it open.
    fn already_open(&self, key: ModelKey, folder: &Path) -> Option<Arc<dyn OpenModel>> {
        let open = self.open.lock().ok()?;
        let (open_key, open_folder, weak) = open.as_ref()?;
        if *open_key != key || open_folder != folder {
            return None;
        }
        let model: Arc<dyn OpenModel> = weak.upgrade()?;
        Some(model)
    }
}

/// A model in memory with its tokenizer.
pub(crate) struct Opened {
    key: ModelKey,
    model: Arc<model::Model>,
    tokens: Arc<tokens::Tokens>,
    /// Threads for replies: every one but one, like teaching.
    pool: Arc<rayon::ThreadPool>,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

pub(crate) fn thread_pool(threads: usize) -> Result<rayon::ThreadPool, TuneError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|index| format!("sovra-tune-{index}"))
        .build()
        .map_err(step_failed)
}

impl Opened {
    fn load(key: ModelKey, folder: &Path) -> Result<Self, TuneError> {
        // The size is checked before anything is read, like the tokenizer's.
        let config = folder.join(CONFIG_FILE);
        let size = std::fs::metadata(&config).map_err(read_failed)?.len();
        if usize::try_from(size).map_or(true, |size| size > MAX_CONFIG_BYTES) {
            return Err(TuneError::UnreadableModel);
        }
        let config = std::fs::read(config).map_err(read_failed)?;
        if config.len() > MAX_CONFIG_BYTES {
            return Err(TuneError::UnreadableModel);
        }
        let shape = read_config(&config)?;
        if !shape.builtin() {
            return Err(TuneError::UnreadableModel);
        }
        let tokens = tokens::Tokens::load(&folder.join(TOKENIZER_FILE), &shape)?;
        let model = model::load(shape, &folder.join(WEIGHTS_FILE))?;
        let threads = std::thread::available_parallelism()
            .map_or(4, std::num::NonZero::get)
            .saturating_sub(1);
        Ok(Self {
            key,
            model: Arc::new(model),
            tokens: Arc::new(tokens),
            pool: Arc::new(thread_pool(threads)?),
        })
    }
}

impl OpenModel for Opened {
    fn key(&self) -> ModelKey {
        self.key
    }

    fn shape(&self) -> &DecoderShape {
        &self.model.shape
    }

    fn teach(
        &self,
        settings: &TuneSettings,
        lessons: &Lessons,
        checkpoint: Option<&[u8]>,
    ) -> Result<Box<dyn TuneSession>, TuneError> {
        let session = session::Session::new(
            self.key,
            self.model.clone(),
            &self.tokens,
            settings,
            lessons,
            checkpoint,
        )?;
        Ok(Box::new(session))
    }

    fn reply(
        &self,
        addon: Option<&AddonFile>,
        turns: &[ChatTurn],
        seed: u64,
        on_text: &mut (dyn FnMut(&str) -> bool + Send),
    ) -> Result<String, TuneError> {
        let addon = addon
            .map(|file| model::Addon::from_file(file, &self.model.shape))
            .transpose()?;
        self.pool.install(|| {
            reply::reply(
                &self.model,
                &self.tokens,
                addon.as_ref(),
                self.key.info().system_prompt,
                turns,
                seed,
                on_text,
            )
        })
    }
}

#[cfg(test)]
mod tests;
