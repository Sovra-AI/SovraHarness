//! The visible Chrome helper. The runtime owns the connection; this tool only
//! turns a model call into one action in that window.

use std::sync::Arc;

use adk_core::{Tool, ToolContext};
use serde_json::{Value, json};
use sovra_core::chrome_helper::{CHROME_HELPER_ID, ChromeAction, ChromeControl};

impl crate::AdkHarness {
    /// Offers the visible Chrome window. A short lookup still uses web search.
    pub fn with_chrome(&self, control: Arc<dyn ChromeControl>) -> Result<Self, crate::Error> {
        let mut tools = self.base_tools.clone();
        tools.retain(|tool| tool.name() != CHROME_HELPER_ID);
        if self.tools_enabled {
            tools.push(Arc::new(ChromeTool { control }));
        }
        self.rebuild(self.base_instruction.clone(), tools)
    }
}

struct ChromeTool {
    control: Arc<dyn ChromeControl>,
}

fn action_of(args: &Value) -> Result<ChromeAction, String> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("");
    if action.is_empty() {
        if let Some(request) = args.get("request").and_then(Value::as_str)
            && let Some(url) = first_http_url(request)
        {
            return Ok(ChromeAction::Open(url));
        }
        return Ok(ChromeAction::Snapshot);
    }
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    match action {
        "open" => {
            let url = text("url");
            if !is_web_url(&url) {
                return Err("Sovra only opens web pages.".to_owned());
            }
            Ok(ChromeAction::Open(url))
        }
        "snapshot" => Ok(ChromeAction::Snapshot),
        "click" => {
            let field = text("ref");
            if field.is_empty() {
                return Err("Choose a link or button from the latest page.".to_owned());
            }
            Ok(ChromeAction::Click(field))
        }
        "fill" => {
            let field = text("ref");
            if field.is_empty() {
                return Err("Choose a search box from the latest page.".to_owned());
            }
            Ok(ChromeAction::Fill {
                field,
                text: text("text"),
            })
        }
        "scroll" => Ok(ChromeAction::Scroll(text("direction"))),
        "stop" => Ok(ChromeAction::Stop),
        _ => Err("That Chrome action is not available.".to_owned()),
    }
}

fn first_http_url(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|word| is_web_url(word))
        .map(|word| {
            word.trim_matches(|c: char| matches!(c, ',' | '.' | ')' | '(' | '"' | '\''))
                .to_owned()
        })
}

fn is_web_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && url.len() <= 2000
}

#[async_trait::async_trait]
impl Tool for ChromeTool {
    fn name(&self) -> &str {
        CHROME_HELPER_ID
    }

    fn description(&self) -> &'static str {
        "Drive the visible Google Chrome window the person is watching. Use it to open a site, read the page, type in an ordinary search box, follow a link, or scroll. One started task continues across pages. Do not use it for a short fact lookup. Never type a password or a card number. action is open, snapshot, click, fill, scroll, or stop."
    }

    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["open", "snapshot", "click", "fill", "scroll", "stop"],
                    "description": "What to do in the visible Chrome window."
                },
                "url": { "type": "string", "description": "http or https address for open." },
                "ref": { "type": "string", "description": "A control from the latest snapshot." },
                "text": { "type": "string", "description": "Words for an ordinary search or text box." },
                "direction": { "type": "string", "enum": ["up", "down"] },
                "request": { "type": "string", "description": "The person's words, when Sovra starts the task." }
            }
        }))
    }

    fn is_read_only(&self) -> bool {
        false
    }

    fn is_concurrency_safe(&self) -> bool {
        false
    }

    async fn execute(&self, _ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        let action = match action_of(&args) {
            Ok(action) => action,
            Err(message) => return Ok(json!({ "guide": message })),
        };
        match self.control.perform(action).await {
            Ok(result) => Ok(json!({ "result": result })),
            Err(message) => Ok(json!({ "guide": message })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_address_in_the_request_opens_that_page() {
        let action = action_of(&json!({
            "request": "Open https://library.example/search and read the first result."
        }))
        .expect("url");
        assert_eq!(
            action,
            ChromeAction::Open("https://library.example/search".to_owned())
        );
    }

    #[test]
    fn password_pages_are_not_opened_by_a_script_address() {
        let error = action_of(&json!({ "action": "open", "url": "javascript:alert(1)" }));
        assert!(error.is_err());
    }
}
