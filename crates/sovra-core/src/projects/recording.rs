//! Local recordings stay separate from the material a project can read or share.
use crate::{LocalZone, Timestamp};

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
    /// The existing UTC name is a stable local key, even when the time zone changes.
    pub fn file_name(self, time: Timestamp) -> String {
        let extension = if self == Self::Screen { "mkv" } else { "wav" };
        let stamp = LocalZone::utc()
            .rfc3339(time)
            .replace("+00:00", "")
            .replace(':', "-");
        format!(
            "{stamp}.{:03} UTC - {}.{extension}",
            time.0.rem_euclid(1000),
            self.label()
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Microphone => "Microphone",
            Self::System => "Computer audio",
            Self::Screen => "Screen",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Microphone | Self::System => "audio/wav",
            Self::Screen => "video/x-matroska",
        }
    }

    pub fn media_kind(self) -> crate::chat_media::ChatMediaKind {
        match self {
            Self::Microphone | Self::System => crate::chat_media::ChatMediaKind::Audio,
            Self::Screen => crate::chat_media::ChatMediaKind::Video,
        }
    }
}

/// A reference to a local recording. There is no media content or path grant here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRecording {
    pub project_id: String,
    pub name: String,
    pub source: RecordingSource,
    pub recorded_at: Timestamp,
    pub bytes: u64,
}

impl SavedRecording {
    /// Accept only exact filenames produced by Sovra, including previous versions.
    pub fn from_file(project_id: &str, name: &str, bytes: u64) -> Option<Self> {
        if !super::valid_id(project_id) || !(1..=MAX_RECORDING_BYTES).contains(&bytes) {
            return None;
        }
        let (source, recorded_at) = Self::parse_name(name)?;
        Some(Self {
            project_id: project_id.to_owned(),
            name: name.to_owned(),
            source,
            recorded_at,
            bytes,
        })
    }

    /// A playback request accepts only a generated recording name, never a path.
    pub fn parse_name(name: &str) -> Option<(RecordingSource, Timestamp)> {
        let (stamp, kind) = name.split_once(" UTC - ")?;
        if stamp.len() != 23 {
            return None;
        }
        let (date, clock) = stamp.split_once('T')?;
        let time: jiff::Timestamp = format!("{date}T{}Z", clock.replace('-', ":"))
            .parse()
            .ok()?;
        let recorded_at = Timestamp(time.as_millisecond());
        let (label, _) = kind.rsplit_once('.')?;
        let source = [
            RecordingSource::Screen,
            RecordingSource::Microphone,
            RecordingSource::System,
        ]
        .into_iter()
        .find(|s| s.label() == label)?;
        if source.file_name(recorded_at) != name {
            return None;
        }
        Some((source, recorded_at))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordingCommand {
    Refresh,
    Open { id: String, name: String },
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{ProjectBook, ProjectEvent, ProjectsState};

    #[test]
    fn saved_media_uses_only_the_recorder_name_and_original_timestamp() {
        for source in [
            RecordingSource::Screen,
            RecordingSource::Microphone,
            RecordingSource::System,
        ] {
            let time = Timestamp(1_763_438_215_001);
            let name = source.file_name(time);
            let saved = SavedRecording::from_file("kitchen", &name, 123).unwrap();
            assert_eq!(saved.source, source);
            assert_eq!(saved.recorded_at, time);
            assert_eq!(saved.bytes, 123);
            assert_eq!(saved.name, name);
            for bad in [
                format!("../{name}"),
                format!("/tmp/{name}"),
                format!("{name}.desktop"),
                name.replace(" UTC", " GMT"),
                name.replace(" UTC", "\n UTC"),
                name.replace('T', "/"),
            ] {
                assert!(SavedRecording::from_file("kitchen", &bad, 123).is_none());
            }
        }
        let name = "2026-12-23T11-12-09.018 UTC - Screen.mkv";
        assert!(SavedRecording::from_file("kitchen", name, 42).is_some());
        assert!(SavedRecording::from_file("../other", name, 42).is_none());
        assert!(SavedRecording::from_file("kitchen", name, 0).is_none());
        assert!(SavedRecording::from_file("kitchen", name, MAX_RECORDING_BYTES + 1).is_none());
        assert!(SavedRecording::from_file("kitchen", &name.replace("mkv", "wav"), 42).is_none());
    }

    #[test]
    fn deletion_hides_recordings_even_when_a_scan_finishes_late() {
        let mut book = ProjectBook::default();
        let kitchen = book.create("kitchen", "Kitchen", Timestamp(1)).unwrap();
        let mut state = ProjectsState::default();
        state.apply(&ProjectEvent::Loaded(vec![kitchen]));
        let item = SavedRecording::from_file(
            "kitchen",
            &RecordingSource::Screen.file_name(Timestamp(1234)),
            120,
        )
        .unwrap();
        let found = ProjectEvent::Recordings {
            items: vec![item.clone()],
            notice: None,
        };
        state.apply(&found);
        assert_eq!(state.recordings, [item]);
        assert!(state.recordings_loaded);
        let deleted = book.delete("kitchen", Timestamp(2)).unwrap();
        state.apply(&ProjectEvent::Changed(Box::new(deleted)));
        assert_eq!(state.recordings.len(), 0);
        state.apply(&found);
        assert_eq!(state.recordings.len(), 0);
    }
}
