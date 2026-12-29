//! Pure types and ports for desktop inline audio playback and bounded
//! full-screen media preview loading.
//!
//! No IO lives here: `sovra-audio` implements [`AudioPlaybackDevice`], and
//! `sovra-runtime` coordinates playback commands, previews, and authorization.

use std::path::Path;
use std::sync::mpsc::Receiver;

use serde::{Deserialize, Serialize};

use crate::chat_media::{ChatMediaKind, ChatMediaSource};

/// Commands sent from the desktop UI to control inline audio playback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaPlaybackCommand {
    Play {
        item_id: String,
        source: ChatMediaSource,
    },
    Pause,
    Resume,
    Seek {
        position_ms: u64,
    },
    Stop,
}

/// Current desktop audio playback state broadcast to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MediaPlaybackState {
    #[default]
    Idle,
    Loading {
        item_id: String,
    },
    Playing {
        item_id: String,
        position_ms: u64,
        duration_ms: u64,
    },
    Paused {
        item_id: String,
        position_ms: u64,
        duration_ms: u64,
    },
    Error {
        item_id: String,
        message: String,
    },
}

impl MediaPlaybackState {
    /// Identifier of the item currently loading, playing, paused, or errored.
    pub fn item_id(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Loading { item_id }
            | Self::Playing { item_id, .. }
            | Self::Paused { item_id, .. }
            | Self::Error { item_id, .. } => Some(item_id.as_str()),
        }
    }
}

/// Runtime event carrying updated desktop audio playback state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaPlaybackEvent {
    State(MediaPlaybackState),
}

/// Control messages delivered to a running [`AudioPlaybackDevice::play_file`] session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackControl {
    Pause,
    Resume,
    Seek { position_ms: u64 },
    Stop,
}

/// Progress snapshot emitted while streaming audio on desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackProgress {
    Playing { position_ms: u64, duration_ms: u64 },
    Paused { position_ms: u64, duration_ms: u64 },
}

/// Pure port implemented by `sovra-audio` for streaming local WAV playback
/// (arbitrary sample rates 8–192 kHz, mono/stereo, 16/24/32-bit int or f32 PCM).
pub trait AudioPlaybackDevice: Send + Sync {
    /// Inspect WAV duration in milliseconds from header metadata alone.
    fn wav_duration_ms(&self, path: &Path) -> Option<u64>;

    /// Stream-play `path` until finished, stopped, or errored. Blocks the calling
    /// worker thread; `sovra-runtime` runs it on a dedicated blocking task.
    fn play_file(
        &self,
        path: &Path,
        controls: &Receiver<PlaybackControl>,
        progress: &mut (dyn FnMut(PlaybackProgress) + Send),
    ) -> Result<(), String>;
}

/// Bounded preview payload returned by `Command::LoadMediaPreview` for the
/// desktop full-screen media lightbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedMediaPreview {
    pub title: String,
    pub file_name: String,
    pub mime_type: String,
    pub media_kind: ChatMediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_bytes: Vec<u8>,
    pub truncated: bool,
}
