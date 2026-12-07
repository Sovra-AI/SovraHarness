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
}

impl CandleTuneEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

impl TuneEngine for CandleTuneEngine {
    fn open(&self, key: ModelKey, folder: &Path) -> Result<Arc<dyn OpenModel>, TuneError> {
        // The lock is only held to look and to remember, never while loading.
        if let Ok(open) = self.open.lock()
            && let Some((open_key, open_folder, weak)) = open.as_ref()
            && *open_key == key
            && open_folder == folder
            && let Some(model) = weak.upgrade()
        {
            return Ok(model);
        }
        let opened = Arc::new(Opened::load(key, folder)?);
        if let Ok(mut open) = self.open.lock() {
            *open = Some((key, folder.to_owned(), Arc::downgrade(&opened)));
        }
        Ok(opened)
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
        let config = std::fs::read(folder.join(CONFIG_FILE)).map_err(read_failed)?;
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
