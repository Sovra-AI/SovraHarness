//! Opt-in development control: typed UI requests and pure validation.

use serde::{Deserialize, Serialize};

/// Bounds keep local clients from monopolising the UI thread or allocating freely.
pub const MAX_TEXT_BYTES: usize = 4096;
/// Maximum prompt size for atomic phone send requests (`SendChat` / `SendCode`).
pub const MAX_SEND_TEXT_BYTES: usize = 32 * 1024;
pub const MAX_TARGET_BYTES: usize = 2048;
pub const MAX_ELEMENTS: usize = 1000;
/// A control's name. Longer names are cut.
pub const MAX_LABEL_CHARS: usize = 1024;
/// Something that is read rather than pressed: a reply, a change, command output.
pub const MAX_READING_CHARS: usize = 12_000;
/// All the long reading labels of one observation together, so a long conversation
/// cannot grow a reply without bound. Past it, reading labels are cut like names.
/// Kept modest: a phone asks every two seconds, and away from home the answer travels
/// through a relay that throttles a computer sending too much.
pub const MAX_READING_BYTES: usize = 128 * 1024;
/// Ends a label that was cut, so a reader can tell there was more.
pub const CUT_MARK: char = '…';

/// Roles whose label is content to read, not the name of a control. AccessKit role
/// names, as an observation prints them.
pub fn is_reading_role(role: Option<&str>) -> bool {
    matches!(
        role,
        Some(
            "Article"
                | "Comment"
                | "Code"
                | "Figure"
                | "Terminal"
                | "Note"
                | "Status"
                | "Alert"
                | "Legend"
                // How long a turn has run: it changes every second while a helper works.
                | "Timer"
        )
    )
}

/// Bounds the labels of one observation. Elements are offered in the order they are
/// reported (what is on screen first), so what the person is looking at keeps its
/// whole text when the allowance runs out.
#[derive(Debug, Clone)]
pub struct LabelBudget {
    reading_bytes_left: usize,
}

impl Default for LabelBudget {
    fn default() -> Self {
        Self {
            reading_bytes_left: MAX_READING_BYTES,
        }
    }
}

impl LabelBudget {
    pub fn bound(&mut self, role: Option<&str>, label: &str) -> String {
        if is_reading_role(role) && self.reading_bytes_left > 0 {
            let read = cut(label, MAX_READING_CHARS);
            if read.len() <= self.reading_bytes_left {
                self.reading_bytes_left -= read.len();
                return read;
            }
            // The allowance ends inside this label: it keeps a name's worth.
            self.reading_bytes_left = 0;
        }
        cut(label, MAX_LABEL_CHARS)
    }
}

/// At most `limit` characters, ending with [`CUT_MARK`] when there were more.
fn cut(label: &str, limit: usize) -> String {
    match label.char_indices().nth(limit) {
        Some((end, _)) => {
            let mut cut = label[..end].to_owned();
            cut.push(CUT_MARK);
            cut
        }
        None => label.to_owned(),
    }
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

/// Bounded JPEG encoded by the phone. Never include the photograph in diagnostics.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PhonePhoto(pub String);

impl std::fmt::Debug for PhonePhoto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhonePhoto([redacted])")
    }
}

/// Input goes through native hit testing and key bindings; there is no evaluation
/// endpoint, arbitrary command dispatch, filesystem access, or remote mode switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiRequest {
    AttachPhoto {
        chat: String,
        jpeg: PhonePhoto,
    },
    /// A paired phone can resume a chat in its own project or start one there.
    OpenProjectChat {
        project: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
    },
    /// Atomically populate and submit the active Chat composer in one round-trip.
    SendChat {
        /// Expected chat session id, required for project chats and attachments.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
        text: String,
        #[serde(default)]
        expect_attachments: bool,
    },
    /// Atomically submit a message to the active Code session in one round-trip.
    SendCode {
        /// Optional expected code session id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        text: String,
    },
    Inspect {},
    Screenshot {},
    Click {
        target: String,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
    },
    Scroll {
        target: String,
        lines: i16,
    },
    /// Press at one point of an observed control, move to another and let go:
    /// selecting text, dragging an edge. Each point is `[across, down]` in
    /// thousandths of the control's own box, so `[0, 500]` is the middle of its
    /// left edge.
    Drag {
        target: String,
        from: [u16; 2],
        to: [u16; 2],
    },
}

impl UiRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::AttachPhoto { chat, jpeg } => {
                if chat.is_empty()
                    || chat.len() > 256
                    || jpeg.0.is_empty()
                    || jpeg.0.len() > 224 * 1024
                {
                    return Err("Choose a smaller photo and reopen the chat.");
                }
                Ok(())
            }
            Self::OpenProjectChat { project, chat } => {
                if !crate::projects::valid_id(project) {
                    return Err("Choose a project from Projects.");
                }
                validate_optional_id(chat.as_deref())
            }
            Self::SendChat {
                chat,
                text,
                expect_attachments,
            } => {
                if *expect_attachments && chat.is_none() {
                    return Err("chat must be provided when expect_attachments is true");
                }
                validate_optional_id(chat.as_deref())?;
                if text.len() > MAX_SEND_TEXT_BYTES || text.contains('\0') {
                    return Err("text must be at most 32768 bytes and contain no NUL");
                }
                if !*expect_attachments && text.trim().is_empty() {
                    return Err("text must be non-blank");
                }
                Ok(())
            }
            Self::SendCode { session, text } => {
                validate_optional_id(session.as_deref())?;
                if text.trim().is_empty() || text.len() > MAX_SEND_TEXT_BYTES || text.contains('\0')
                {
                    return Err("text must be non-blank, at most 32768 bytes, and contain no NUL");
                }
                Ok(())
            }
            Self::Click { target } | Self::Scroll { target, .. } | Self::Drag { target, .. }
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
            Self::Drag { from, to, .. } if from.iter().chain(to).any(|part| *part > 1000) => {
                Err("drag points are thousandths of the target, 0 to 1000")
            }
            Self::Inspect {}
            | Self::Screenshot {}
            | Self::Click { .. }
            | Self::Type { .. }
            | Self::Key { .. }
            | Self::Scroll { .. }
            | Self::Drag { .. } => Ok(()),
        }
    }
}

fn validate_optional_id(id: Option<&str>) -> Result<(), &'static str> {
    if let Some(id) = id
        && (id.trim().is_empty() || id.len() > 256 || id.chars().any(char::is_control))
    {
        return Err("id must be 1 to 256 bytes without control characters");
    }
    Ok(())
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
    fn project_chat_requires_bounded_identifiers() {
        for invalid in ["", " ", "a\nb", &"a".repeat(257)] {
            for (project, chat) in [(invalid, None), ("one", Some(invalid.to_owned()))] {
                assert!(
                    UiRequest::OpenProjectChat {
                        project: project.into(),
                        chat,
                    }
                    .validate()
                    .is_err()
                );
            }
        }
        assert!(
            UiRequest::OpenProjectChat {
                project: "../one".into(),
                chat: None,
            }
            .validate()
            .is_err()
        );
        let new: UiRequest =
            serde_json::from_str(r#"{"action":"open_project_chat","project":"one"}"#).unwrap();
        assert_eq!(
            new,
            UiRequest::OpenProjectChat {
                project: "one".into(),
                chat: None
            }
        );
        assert!(new.validate().is_ok());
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
    fn what_is_read_keeps_far_more_text_than_a_control_name() {
        let long = "é".repeat(MAX_READING_CHARS + 50);
        let mut budget = LabelBudget::default();
        // A button's name is short however long the text behind it.
        let name = budget.bound(Some("Button"), &long);
        assert_eq!(name.chars().count(), MAX_LABEL_CHARS + 1);
        assert!(name.ends_with(CUT_MARK));
        // An unlabelled-role element is a name too.
        assert_eq!(
            budget.bound(None, &long).chars().count(),
            MAX_LABEL_CHARS + 1
        );
        // A reply is read: it keeps its text up to the reading limit, cut on a character.
        let reply = budget.bound(Some("Article"), &long);
        assert_eq!(reply.chars().count(), MAX_READING_CHARS + 1);
        assert!(reply.ends_with(CUT_MARK));
        // Text that fits is returned as it is, with no mark.
        assert_eq!(budget.bound(Some("Article"), "Done."), "Done.");
        assert_eq!(budget.bound(Some("Button"), "Send"), "Send");
    }

    #[test]
    fn a_long_conversation_cannot_grow_one_observation_without_bound() {
        let reply = "x".repeat(MAX_READING_CHARS);
        let mut budget = LabelBudget::default();
        let mut total = 0;
        let mut full = 0;
        for _ in 0..200 {
            let bounded = budget.bound(Some("Article"), &reply);
            total += bounded.len();
            if bounded.len() == reply.len() {
                full += 1;
            } else {
                assert_eq!(bounded.chars().count(), MAX_LABEL_CHARS + 1);
            }
        }
        // What is on screen comes first and keeps its whole text; the rest is cut short.
        assert_eq!(full, MAX_READING_BYTES / MAX_READING_CHARS);
        assert!(total <= MAX_READING_BYTES + 200 * (MAX_LABEL_CHARS + CUT_MARK.len_utf8()));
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
        let drag = |to: [u16; 2]| UiRequest::Drag {
            target: "pane".into(),
            from: [0, 500],
            to,
        };
        assert!(drag([1000, 500]).validate().is_ok());
        assert!(drag([1001, 500]).validate().is_err());
        assert!(
            serde_json::from_str::<UiRequest>(
                r#"{"action":"drag","target":"pane","from":[0,500],"to":[1000,500]}"#
            )
            .is_ok()
        );
        assert!(
            serde_json::from_str::<UiRequest>(r#"{"action":"inspect","enable":true}"#).is_err()
        );
    }

    #[test]
    fn atomic_send_requests_validate_bounds_ids_and_blanks() {
        assert!(
            UiRequest::SendChat {
                chat: Some("chat-1".into()),
                text: "x".repeat(MAX_SEND_TEXT_BYTES),
                expect_attachments: false,
            }
            .validate()
            .is_ok()
        );
        assert!(
            UiRequest::SendChat {
                chat: None,
                text: "x".repeat(MAX_SEND_TEXT_BYTES + 1),
                expect_attachments: false,
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendChat {
                chat: None,
                text: "   \n  ".into(),
                expect_attachments: false,
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendChat {
                chat: None,
                text: "with photo".into(),
                expect_attachments: true,
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendChat {
                chat: Some("chat-1".into()),
                text: String::new(),
                expect_attachments: true,
            }
            .validate()
            .is_ok()
        );
        assert!(
            UiRequest::SendChat {
                chat: Some("chat\n1".into()),
                text: "hi".into(),
                expect_attachments: false,
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendChat {
                chat: None,
                text: "bad\0text".into(),
                expect_attachments: false,
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendCode {
                session: Some("code-1".into()),
                text: "Run tests".into(),
            }
            .validate()
            .is_ok()
        );
        assert!(
            UiRequest::SendCode {
                session: None,
                text: " ".into(),
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendCode {
                session: Some("code-1".into()),
                text: "x".repeat(MAX_SEND_TEXT_BYTES + 1),
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendCode {
                session: Some(String::new()),
                text: "Run tests".into(),
            }
            .validate()
            .is_err()
        );
        assert!(
            UiRequest::SendCode {
                session: None,
                text: "a\0b".into(),
            }
            .validate()
            .is_err()
        );
    }
}
