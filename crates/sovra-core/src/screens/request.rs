//! Messages a screen's page may send. The page is untrusted: every message is
//! bounded and checked here before the runtime looks at it.

use serde::Deserialize;
use serde_json::Value;

use crate::plugins::{MAX_WORKSPACE_MESSAGE_BYTES, check_workspace_state};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenRequest {
    pub version: u32,
    pub request_id: u32,
    pub action: ScreenAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScreenAction {
    /// One of the screen's own sources, with any extra details.
    Data {
        name: String,
        arguments: Value,
    },
    /// The choices this screen remembered last time.
    Recall {},
    Remember {
        value: Value,
    },
    /// Put words in the chat box.
    Ask {
        text: String,
    },
    OpenLink {
        url: String,
    },
    /// The page settled; `problems` lists what went wrong on the way.
    Loaded {
        problems: Vec<String>,
    },
    Problem {
        message: String,
    },
    Picked {
        part: String,
    },
}

impl ScreenRequest {
    pub fn parse(message: &str) -> Result<Self, String> {
        if message.len() > MAX_WORKSPACE_MESSAGE_BYTES {
            return Err("This screen sent too much at once.".into());
        }
        let mut request: Self = serde_json::from_str(message)
            .map_err(|_| "This screen sent something Sovra does not understand.".to_owned())?;
        if request.version != 1 || request.request_id == 0 {
            return Err("This screen sent something Sovra does not understand.".into());
        }
        match &mut request.action {
            ScreenAction::Data { arguments, .. } => {
                if arguments.is_null() {
                    *arguments = Value::Object(serde_json::Map::new());
                }
                if !arguments.is_object() || arguments.to_string().len() > super::MAX_ARGUMENT_BYTES
                {
                    return Err("The details for sovra.data() must be a small object.".into());
                }
            }
            ScreenAction::Remember { value } => {
                check_workspace_state(value).map_err(|_| {
                    "sovra.remember() keeps one object no larger than 64 KB.".to_owned()
                })?;
            }
            ScreenAction::Ask { text } => *text = plain(text, 2_000),
            ScreenAction::OpenLink { url } => {
                // A link leaves this computer, so it is shown whole and must be what it looks like.
                let safe = url.len() <= 2_000
                    && url.starts_with("https://")
                    && url.bytes().all(|byte| byte.is_ascii_graphic())
                    && !url["https://".len()..]
                        .split(['/', '?', '#'])
                        .next()
                        .is_none_or(|host| host.is_empty() || host.contains('@'));
                if !safe {
                    return Err("Only ordinary https:// links can be opened.".into());
                }
            }
            ScreenAction::Loaded { problems } => {
                problems.truncate(8);
                for problem in problems {
                    *problem = plain(problem, 500);
                }
            }
            ScreenAction::Problem { message } => *message = plain(message, 500),
            ScreenAction::Picked { part } => *part = plain(part, 160),
            ScreenAction::Recall {} => {}
        }
        Ok(request)
    }
}

/// Page text shown in Sovra's own controls: one short line, no control characters.
fn plain(text: &str, max: usize) -> String {
    let words: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(max).collect()
}
