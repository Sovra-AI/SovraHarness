//! Opt-in development control: typed UI requests and pure validation.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Bounds keep local clients from monopolising the UI thread or allocating freely.
pub const MAX_TEXT_BYTES: usize = 4096;
pub const MAX_TARGET_BYTES: usize = 2048;
pub const MAX_ELEMENTS: usize = 1000;

/// The opaque target a client sends back to act on a control: the generation it was
/// observed under, then a digest of the control's place in the window. A full element
/// path runs to hundreds of bytes and was most of every snapshot, which a phone on a
/// slow mobile link could not receive before the deadline; sixteen hex digits name a
/// control just as uniquely for one window, and the UI still rejects an ambiguous match.
pub fn compact_target(generation: &str, path: &str) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(path.as_bytes());
    let mut target = String::with_capacity(generation.len() + 17);
    target.push_str(generation);
    target.push(':');
    for byte in &digest[..8] {
        // Writing into a String cannot fail.
        let _ = write!(target, "{byte:02x}");
    }
    target
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevelopmentState {
    pub enabled: bool,
    /// Changes on every activation, including application restarts.
    pub generation: Option<String>,
    pub error: Option<String>,
    /// Executable and arguments only; never the private endpoint or its credential.
    pub connection_command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevelopmentCommand {
    SetEnabled(bool),
    UiReply {
        generation: String,
        request_id: u64,
        result: Result<serde_json::Value, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevelopmentEvent {
    State(DevelopmentState),
    UiRequest {
        generation: String,
        request_id: u64,
        request: UiRequest,
        deadline: std::time::Instant,
    },
}

/// Input goes through native hit testing and key bindings; there is no evaluation
/// endpoint, arbitrary command dispatch, filesystem access, or remote mode switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiRequest {
    Inspect {},
    Screenshot {},
    Click { target: String },
    Type { text: String },
    Key { key: String },
    Scroll { target: String, lines: i16 },
}

impl UiRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Inspect {} | Self::Screenshot {} => Ok(()),
            Self::Click { target } | Self::Scroll { target, .. }
                if target.is_empty() || target.len() > MAX_TARGET_BYTES =>
            {
                Err("target must be a nonempty ID from inspect, at most 2048 bytes")
            }
            Self::Scroll { lines, .. } if lines.unsigned_abs() > 100 => {
                Err("scroll must be between -100 and 100 lines")
            }
            Self::Type { text } if text.len() > MAX_TEXT_BYTES || text.contains('\0') => {
                Err("text must be at most 4096 bytes and contain no NUL")
            }
            Self::Key { key } if key.is_empty() || key.len() > 80 => {
                Err("key must be a nonempty GPUI keystroke of at most 80 bytes")
            }
            Self::Click { .. } | Self::Type { .. } | Self::Key { .. } | Self::Scroll { .. } => {
                Ok(())
            }
        }
    }
}

impl DevelopmentState {
    pub fn apply(&mut self, event: &DevelopmentEvent) {
        match event {
            DevelopmentEvent::State(state) => *self = state.clone(),
            DevelopmentEvent::UiRequest { .. } => {}
        }
    }

    pub fn accepts(&self, generation: &str) -> bool {
        self.enabled && self.generation.as_deref() == Some(generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_targets_are_short_stable_and_distinct() {
        let path = "[View(EntityId(1v1)), Name(\"root\"), Name(\"sovra-shell\")]";
        let target = compact_target("gen", path);
        assert_eq!(target.len(), "gen:".len() + 16);
        assert!(target.starts_with("gen:"));
        assert_eq!(
            target,
            compact_target("gen", path),
            "same control, same target"
        );
        assert_ne!(
            target,
            compact_target("other", path),
            "a new generation renames it"
        );
        assert_ne!(
            target,
            compact_target("gen", "[View(EntityId(1v1)), Name(\"root\")]")
        );
        assert!(target[4..].bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn access_requires_enabled_and_current_generation() {
        let mut state = DevelopmentState::default();
        assert!(!state.accepts("first"));
        state.apply(&DevelopmentEvent::State(DevelopmentState {
            enabled: true,
            generation: Some("first".into()),
            ..DevelopmentState::default()
        }));
        assert!(state.accepts("first"));
        assert!(!state.accepts("stale"));
        state.apply(&DevelopmentEvent::State(DevelopmentState::default()));
        assert!(!state.accepts("first"));
    }

    #[test]
    fn requests_are_bounded_and_reject_extra_fields() {
        assert!(
            UiRequest::Type {
                text: "x".repeat(MAX_TEXT_BYTES)
            }
            .validate()
            .is_ok()
        );
        assert!(
            UiRequest::Type {
                text: "x".repeat(MAX_TEXT_BYTES + 1)
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::Scroll {
                target: "pane".into(),
                lines: i16::MIN
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::Click {
                target: String::new()
            }
            .validate()
            .is_err()
        );
        assert!(
            serde_json::from_str::<UiRequest>(r#"{"action":"inspect","enable":true}"#).is_err()
        );
    }
}
