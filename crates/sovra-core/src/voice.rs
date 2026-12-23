//! The optional, local voice plugin. Audio devices and speech engines stay behind ports.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
};

/// A deliberate action by the person; installing never starts the microphone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceCommand {
    Refresh,
    Install,
    Cancel,
    SetEnabled(bool),
    Remove,
    Record { session_id: String, request_id: u64 },
    FinishRecording,
    OpenMicrophoneSettings,
    RetryTranscription,
    Speak { message_id: String, text: String },
    Pause,
    Resume,
    Stop,
    SetSpeed(u16),
    SetReadingVoice(ReadingVoice),
}

/// Voices from the pinned English Kokoro package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadingVoice {
    #[default]
    Heart,
    Bella,
    Adam,
}

impl ReadingVoice {
    pub const ALL: [Self; 3] = [Self::Heart, Self::Bella, Self::Adam];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Heart => "Heart",
            Self::Bella => "Bella",
            Self::Adam => "Adam",
        }
    }

    pub const fn speaker_id(self) -> u8 {
        match self {
            Self::Heart => 3,
            Self::Bella => 2,
            Self::Adam => 11,
        }
    }
}

/// Choices published with the Say settings skill. Saved preferences stay local.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadingChoices {
    pub voices: Vec<ReadingVoice>,
    pub speeds: Vec<u16>,
}

impl Default for ReadingChoices {
    fn default() -> Self {
        Self {
            voices: ReadingVoice::ALL.to_vec(),
            speeds: vec![75, 100, 125, 150],
        }
    }
}

impl ReadingChoices {
    pub(crate) const METADATA_KEY: &'static str = "sovra-say-settings";

    pub(crate) fn parse(value: &str) -> Option<Self> {
        let choices: Self = serde_json::from_str(value).ok()?;
        let mut voices = choices.voices.clone();
        voices.sort_by_key(|voice| voice.speaker_id());
        voices.dedup();
        let mut speeds = choices.speeds.clone();
        speeds.sort_unstable();
        speeds.dedup();
        (!voices.is_empty()
            && voices.len() == choices.voices.len()
            && !speeds.is_empty()
            && speeds.len() <= 4
            && speeds.len() == choices.speeds.len()
            && speeds.iter().all(|speed| (75..=150).contains(speed)))
        .then_some(choices)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VoiceActivity {
    #[default]
    Idle,
    OpeningMicrophone,
    AwaitingMicrophonePermission,
    Recording,
    Transcribing,
    PreparingSpeech,
    Speaking,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceSetupStage {
    #[default]
    Downloading,
    Checking,
    Installing {
        completed: usize,
        total: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "platform support, installed files, the person's enabled preference and a retained recording are independent facts"
)]
pub struct VoiceState {
    pub supported: bool,
    pub installed: bool,
    pub enabled: bool,
    pub download: Option<(u64, u64)>,
    pub setup_stage: VoiceSetupStage,
    pub microphone: Option<String>,
    pub microphone_issue: Option<MicrophoneIssue>,
    pub input_level: u8,
    pub detected_languages: Vec<String>,
    pub activity: VoiceActivity,
    pub message_id: Option<String>,
    pub speed_percent: u16,
    pub reading_voice: ReadingVoice,
    pub notice: Option<String>,
    pub can_retry: bool,
    /// The accepted recording request, retained through completion or a retryable error.
    pub recording_request: Option<(String, u64)>,
}

impl Default for VoiceState {
    fn default() -> Self {
        Self {
            supported: false,
            installed: false,
            enabled: true,
            download: None,
            setup_stage: VoiceSetupStage::default(),
            microphone: None,
            microphone_issue: None,
            input_level: 0,
            detected_languages: Vec::new(),
            activity: VoiceActivity::Idle,
            message_id: None,
            speed_percent: 100,
            reading_voice: ReadingVoice::default(),
            notice: None,
            can_retry: false,
            recording_request: None,
        }
    }
}

impl VoiceState {
    /// Fold a runtime snapshot; transcripts belong to the originating chat draft.
    pub fn apply(&mut self, event: &VoiceEvent) {
        match event {
            VoiceEvent::Changed(state) => *self = state.clone(),
            VoiceEvent::Transcript { .. } | VoiceEvent::RecordingRejected { .. } => {}
        }
    }

    pub fn ready(&self) -> bool {
        self.supported && self.installed && self.enabled && self.download.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    Changed(VoiceState),
    RecordingRejected {
        session_id: String,
        request_id: u64,
        notice: String,
    },
    Transcript {
        session_id: String,
        request_id: u64,
        text: String,
    },
}

/// Native audio IO is bounded and owned by a runtime job. Dropping the control
/// sender cancels it, including during runtime shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioControl {
    Finish,
    Cancel,
    Pause,
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MicrophoneIssue {
    #[error(
        "Microphone access is off. Allow access in your computer's microphone settings, then try again."
    )]
    Denied,
    #[error(
        "Microphone access is restricted by this computer's settings. Ask the person who manages this computer to allow it."
    )]
    Restricted,
}

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("{0}")]
    Device(String),
    #[error(transparent)]
    Permission(MicrophoneIssue),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioInputStatus {
    PermissionRequested,
    Ready { device: String },
    Level(u8),
}

pub trait AudioDevice: Send + Sync {
    /// Open the OS permission pane only after the person requests it.
    fn open_microphone_settings(&self) -> Result<(), AudioError> {
        Err(AudioError::Device(
            "Open your computer's privacy settings and allow microphone access, then try again."
                .into(),
        ))
    }

    /// Record to one new project WAV only after explicit local consent.
    /// Finish closes the file. Cancel or a disconnected controller removes
    /// this unfinished take. Other device adapters default to unsupported.
    fn record_project(
        &self,
        _path: &Path,
        _source: crate::projects::RecordingSource,
        _controls: &Receiver<AudioControl>,
        _status: Box<dyn Fn(AudioInputStatus) + Send>,
    ) -> Result<(), AudioError> {
        Err(AudioError::Device(
            "Recording isn't available on this computer.".into(),
        ))
    }

    /// Save up to two minutes as mono 16 kHz PCM WAV pieces, each at most
    /// 25 seconds. Return only paths inside `directory`. Report `Ready` only
    /// after the stream starts, then input levels from 0 to 100. Cancellation returns
    /// an empty list. The runtime owns and deletes the directory.
    fn record(
        &self,
        directory: &Path,
        controls: &Receiver<AudioControl>,
        status: Box<dyn Fn(AudioInputStatus) + Send>,
    ) -> Result<Vec<PathBuf>, AudioError>;
    /// Play a WAV to the current default output. Cancellation must close it.
    fn play(
        &self,
        path: &Path,
        controls: &Receiver<AudioControl>,
        ready: Box<dyn FnOnce() + Send>,
    ) -> Result<(), AudioError>;
}

/// Dictation appends to the latest draft, preserving edits made while it ran.
pub fn append_transcript(draft: &str, transcript: &str) -> String {
    let text = transcript.trim();
    if text.is_empty() {
        return draft.to_owned();
    }
    let separator = if draft.is_empty() || draft.ends_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    format!("{draft}{separator}{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_keeps_draft_and_new_edits() {
        assert_eq!(
            append_transcript("My edited list:", "  buy milk  "),
            "My edited list: buy milk"
        );
        assert_eq!(append_transcript("a\n", "b"), "a\nb");
        assert_eq!(append_transcript("draft", " "), "draft");
        assert_eq!(append_transcript("", "Hello"), "Hello");
    }

    #[test]
    fn installation_does_not_grant_microphone_access() {
        let mut state = VoiceState::default();
        assert!(!state.ready());
        let ready = VoiceState {
            supported: true,
            installed: true,
            ..state.clone()
        };
        state.apply(&VoiceEvent::Changed(ready));
        assert!(state.ready());
        assert_eq!(state.activity, VoiceActivity::Idle);
        state.enabled = false;
        assert!(!state.ready());
        let before = state.clone();
        state.apply(&VoiceEvent::Transcript {
            session_id: "other".into(),
            request_id: 2,
            text: "text".into(),
        });
        assert_eq!(state, before);
    }
}

const FIRST_SPAN: usize = 160;
const LATER_SPAN: usize = 800;

/// Bound synthesis work without splitting a Unicode character.
///
/// The first span stops at the first sentence inside 160 scalars, when one
/// exists, so the speakers can start before the rest of a message is made.
/// Later spans stay on the wider bound and break at the last sentence or word.
pub fn speech_chunks(text: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut rest = text.trim();
    let mut first = true;
    while !rest.is_empty() {
        let limit = if first { FIRST_SPAN } else { LATER_SPAN };
        let window_end = rest
            .char_indices()
            .nth(limit)
            .map_or(rest.len(), |(index, _)| index);
        let end = span_end(rest, window_end, first);
        let end = if end == 0 {
            rest.chars().next().map_or(rest.len(), char::len_utf8)
        } else {
            end
        };
        chunks.push(&rest[..end]);
        rest = rest[end..].trim_start();
        first = false;
    }
    chunks
}

fn span_end(rest: &str, window_end: usize, first: bool) -> usize {
    let window = &rest[..window_end];
    if first {
        if let Some(end) = first_sentence_end(window) {
            return end;
        }
        if window_end < rest.len() {
            return last_break(window, true).unwrap_or(window_end);
        }
        return rest.len();
    }
    if window_end < rest.len() {
        last_break(window, false).unwrap_or(window_end)
    } else {
        window_end
    }
}

fn first_sentence_end(window: &str) -> Option<usize> {
    window
        .char_indices()
        .find(|(index, ch)| *index > 0 && matches!(ch, '.' | '!' | '?' | '\n'))
        .map(|(index, ch)| index + ch.len_utf8())
}

fn last_break(window: &str, word_only: bool) -> Option<usize> {
    let index = if word_only {
        window.rfind(' ')?
    } else {
        window.rfind(['.', '!', '?', '\n', ' '])?
    };
    (index > 0).then_some(index + 1)
}

#[cfg(test)]
mod chunk_tests {
    #[test]
    fn speech_chunks_preserve_words_unicode_and_bounds() {
        let text = "Hello 世界. ".repeat(400);
        let chunks = super::speech_chunks(&text);
        assert!(chunks.len() > 1);
        assert!(chunks[0].chars().count() <= 160);
        assert_eq!(chunks[0], "Hello 世界.");
        assert!(
            chunks
                .iter()
                .skip(1)
                .all(|chunk| chunk.chars().count() <= 800)
        );
        assert_eq!(
            chunks
                .iter()
                .flat_map(|s| s.split_whitespace())
                .collect::<Vec<_>>(),
            text.split_whitespace().collect::<Vec<_>>()
        );
        assert_eq!(super::speech_chunks(" "), Vec::<&str>::new());
        assert_eq!(super::speech_chunks("One sentence."), vec!["One sentence."]);
        let passage = "Dinner is at seven. Please bring the salad. We will eat outside.";
        let parts = super::speech_chunks(passage);
        assert_eq!(parts[0], "Dinner is at seven.");
        assert!(parts[0].chars().count() <= 160);
        assert!(!parts[0].contains("salad"));
        assert!(parts.len() > 1);
        let long = format!("{} end.", "word ".repeat(50));
        let first = super::speech_chunks(&long)[0];
        assert!(first.chars().count() <= 160);
        assert!(first.ends_with(' '));
        assert!(!first.contains("end."));
    }
}
