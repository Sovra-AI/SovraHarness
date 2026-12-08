//! Turning a conversation into the exact text a chat model was trained to read.
//!
//! Every model on the list reads the same layout (`ChatML`): each message
//! starts with `<|im_start|>` and its role and ends with `<|im_end|>`. The
//! layout is written here in plain code rather than by running the template
//! program that ships with a model, so nothing downloaded is ever executed.

use serde::{Deserialize, Serialize};

/// Starts a message.
pub const TURN_START: &str = "<|im_start|>";
/// Ends a message. The model writes it when its reply is complete.
pub const TURN_END: &str = "<|im_end|>";

/// Longest message a person can send.
pub const MAX_MESSAGE_CHARS: usize = 2_000;
/// Most messages kept in one conversation; older ones are dropped first.
pub const MAX_TURNS: usize = 12;
/// Most pieces of text a reply is written in, roughly words.
pub const MAX_REPLY_TOKENS: u32 = 320;
/// Most pieces of text the model reads at once when it replies. Older messages
/// are left out to stay inside it.
pub const MAX_CONTEXT_TOKENS: u32 = 1_536;
/// Longest reply kept, in characters.
pub const MAX_REPLY_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    Person,
    Model,
}

impl Speaker {
    fn role(self) -> &'static str {
        match self {
            Self::Person => "user",
            Self::Model => "assistant",
        }
    }
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatTurn {
    pub speaker: Speaker,
    pub text: String,
}

/// The text with the layout's markers made harmless, so a message can never
/// end its own turn early or pretend to be another speaker.
pub fn neutralise(text: &str) -> String {
    text.replace(TURN_START, "<| im_start |>")
        .replace(TURN_END, "<| im_end |>")
        .replace("<|endoftext|>", "<| endoftext |>")
}

/// The opening of one message: everything before its text.
pub fn turn_opening(role: &str) -> String {
    format!("{TURN_START}{role}\n")
}

/// The closing of one message, with the line break the layout puts after it.
pub fn turn_closing() -> String {
    format!("{TURN_END}\n")
}

/// A whole conversation ready for the model to write the next reply: the system
/// message, every turn, then the opening of the model's turn.
pub fn conversation(system: &str, turns: &[ChatTurn]) -> String {
    let mut text = String::new();
    text.push_str(&turn_opening("system"));
    text.push_str(&neutralise(system));
    text.push_str(&turn_closing());
    for turn in turns {
        text.push_str(&turn_opening(turn.speaker.role()));
        text.push_str(&neutralise(&turn.text));
        text.push_str(&turn_closing());
    }
    text.push_str(&turn_opening(Speaker::Model.role()));
    text
}

/// A message the person typed, checked.
pub fn check_message(text: &str) -> Result<(), super::TuneError> {
    let chars = text.trim().chars().count();
    if (1..=MAX_MESSAGE_CHARS).contains(&chars) {
        Ok(())
    } else {
        Err(super::TuneError::InvalidMessage)
    }
}

/// A reply as the person sees it: the end marker and anything after it removed,
/// spaces at the ends trimmed, and cut to [`MAX_REPLY_CHARS`].
pub fn clean_reply(text: &str) -> String {
    let text = text.split(TURN_END).next().unwrap_or_default();
    let text = text.split("<|endoftext|>").next().unwrap_or_default();
    text.trim().chars().take(MAX_REPLY_CHARS).collect()
}
