//! The `show_pool_card` action: a helper reports a computer-pool reading and the
//! reply gets the matching native card.
//!
//! The words and the join-secret rule live in `sovra_core::pool`; this module only
//! reads the helper's request and finds the card again in the tool's result.

use std::sync::Arc;

use adk_core::{Part, Tool, ToolContext};
use serde_json::{Value, json};
use sovra_core::AgUiWidget;
use sovra_core::pool::{PoolActivity, PoolCard, SHOW_POOL_CARD_TOOL_NAME, pool_card};

/// The action, offered wherever the other native cards are.
pub(crate) fn tool() -> Arc<dyn Tool> {
    Arc::new(ShowPoolCard)
}

struct ShowPoolCard;

#[async_trait::async_trait]
impl Tool for ShowPoolCard {
    fn name(&self) -> &'static str {
        SHOW_POOL_CARD_TOOL_NAME
    }

    fn description(&self) -> &'static str {
        "Show a computer-pool card on this reply. Use only while helping with a computer pool, after a command has shown the real state. card=setup: the three setup steps. card=computers: every computer the pool knows, after adding one or checking on the pool. card=job: one job, where it was placed, and how it is going. Call it again as things change; the newer card replaces the older one of the same kind. Never put the pool's join token or invite contents in any field. Never invent computers, progress, or results."
    }

    fn parameters_schema(&self) -> Option<Value> {
        let step = json!({"type": "string", "enum": ["waiting", "working", "done"]});
        let cards = json!({"type": "array", "items": {"type": "string"}, "description": "Graphics card names, such as \"RTX 4090\"."});
        Some(json!({
            "type": "object",
            "required": ["card"],
            "properties": {
                "card": {"type": "string", "enum": ["setup", "computers", "job"]},
                "install": step,
                "start": step,
                "join_this_computer": step,
                "computers": {
                    "type": "array",
                    "description": "card=computers: each computer.",
                    "items": {
                        "type": "object",
                        "required": ["name", "reachable"],
                        "properties": {
                            "name": {"type": "string"},
                            "reachable": {"type": "boolean", "description": "False when it has stopped responding."},
                            "processors": {"type": "integer", "minimum": 0},
                            "memory": {"type": "string", "description": "Plain words, such as \"64 GB\"."},
                            "graphics_cards": cards,
                            "busy_with": {"type": "string", "description": "What it is running; empty when idle."}
                        }
                    }
                },
                "program": {"type": "string", "description": "card=job: the program's name."},
                "phase": {"type": "string", "enum": ["waiting", "running", "finished", "failed", "moved"]},
                "placements": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["computer"],
                        "properties": {"computer": {"type": "string"}, "graphics_cards": cards}
                    }
                },
                "progress_percent": {"type": "integer", "minimum": 0, "maximum": 100},
                "result_files": {"type": "array", "items": {"type": "string"}, "description": "Files brought back, once finished."},
                "moved_to": {"type": "string", "description": "The computer the job moved to."}
            }
        }))
    }

    async fn execute(&self, _ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        Ok(respond(args))
    }
}

/// The action's result. A bad request goes back to the helper to fix, not to
/// the person as an error.
fn respond(args: Value) -> Value {
    match serde_json::from_value::<PoolActivity>(args) {
        Ok(activity) => json!({"shown": true, "card": pool_card(&activity)}),
        Err(error) => json!({"shown": false, "error": error.to_string()}),
    }
}

/// Pool cards that this event's `show_pool_card` results carry.
pub(crate) fn widgets(event: &adk_core::Event) -> Vec<AgUiWidget> {
    let Some(content) = &event.llm_response.content else {
        return Vec::new();
    };
    content
        .parts
        .iter()
        .filter_map(|part| {
            let Part::FunctionResponse {
                function_response, ..
            } = part
            else {
                return None;
            };
            if function_response.name != SHOW_POOL_CARD_TOOL_NAME {
                return None;
            }
            let response = &function_response.response;
            if response.get("shown").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            serde_json::from_value::<PoolCard>(response.get("card")?.clone())
                .ok()
                .map(AgUiWidget::Pool)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_core::{Content, FunctionResponseData, LlmResponse};

    const SECRET: &str = "da1.f1a9c0.JOIN-SECRET-9f3e";

    fn result_event(name: &str, response: Value) -> adk_core::Event {
        let mut event = adk_core::Event::new("inv");
        event.llm_response = LlmResponse {
            content: Some(Content {
                role: "function".into(),
                parts: vec![Part::FunctionResponse {
                    function_response: FunctionResponseData::new(name, response),
                    id: None,
                    annotations: None,
                }],
            }),
            ..LlmResponse::default()
        };
        event
    }

    #[test]
    fn a_reading_becomes_a_card_on_the_reply_without_the_secret() {
        let result = respond(json!({
            "card": "computers",
            "computers": [
                {"name": "Desk", "reachable": true, "processors": 16, "memory": "64 GB",
                 "graphics_cards": ["RTX 4090"], "busy_with": format!("train.py {SECRET}")},
                {"name": "Spare laptop", "reachable": false}
            ]
        }));
        assert_eq!(result["shown"], true);
        assert!(!result.to_string().contains(SECRET));
        let widgets = widgets(&result_event(SHOW_POOL_CARD_TOOL_NAME, result));
        let [AgUiWidget::Pool(card)] = widgets.as_slice() else {
            panic!("one pool card: {widgets:?}");
        };
        let facts = card.facts().join("\n");
        assert!(
            facts.contains("Desk · Can be reached · 16 processors"),
            "{facts}"
        );
        assert!(facts.contains("Spare laptop · Lost"), "{facts}");
    }

    #[test]
    fn a_bad_request_goes_back_to_the_helper_and_shows_nothing() {
        let result = respond(json!({"card": "job"}));
        assert_eq!(result["shown"], false);
        assert!(
            result["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty())
        );
        assert_eq!(
            widgets(&result_event(SHOW_POOL_CARD_TOOL_NAME, result)),
            Vec::new()
        );
    }

    #[test]
    fn other_tools_results_are_not_read_as_pool_cards() {
        let card = pool_card(&PoolActivity::Computers(
            sovra_core::pool::ComputersActivity { computers: vec![] },
        ));
        let event = result_event("render_card", json!({"shown": true, "card": card}));
        assert_eq!(widgets(&event), Vec::new());
    }
}
