//! Local recordings stay separate from the material a project can read or share.
pub const MAX_RECORDING_SECS: u64 = 7200;
pub const MAX_RECORDING_BYTES: u64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecordingSource {
    #[default]
    Microphone,
    System,
    Screen,
}

impl RecordingSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Microphone => "Microphone",
            Self::System => "Computer audio",
            Self::Screen => "Screen",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordingCommand {
    Start { id: String, source: RecordingSource },
    Stop,
    Cancel,
    OpenFolder { id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingStatus {
    pub id: String,
    pub source: RecordingSource,
    pub phase: RecordingPhase,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordingPhase {
    Starting,
    Running(u64),
    Saving,
    Saved(String),
    Failed(String),
    Cancelled,
}
impl RecordingPhase {
    pub fn active(&self) -> bool {
        matches!(self, Self::Starting | Self::Running(_) | Self::Saving)
    }
}
