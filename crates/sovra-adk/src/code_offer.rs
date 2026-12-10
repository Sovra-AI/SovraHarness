//! The `open_code` action: the chat helper understood that the person wants to
//! make software, and the reply gets an **Open in Code** card.
//!
//! The words and the checks live in `sovra_core::code::entry`; this module only
//! reads the helper's request and finds the card again in the tool's result. The
//! card does nothing until the person presses it.

use std::sync::Arc;

use adk_core::{Part, Tool, ToolContext};
use serde_json::{Value, json};
use sovra_core::AgUiWidget;
use sovra_core::code::DEVICE_MODELS;
use sovra_core::code::entry::{CodeOffer, OPEN_CODE_DESCRIPTION, OPEN_CODE_TOOL_NAME};

/// The action, offered wherever the other native cards are.
pub(crate) fn tool() -> Arc<dyn Tool> {
    Arc::new(OpenCode)
}

struct OpenCode;

#[async_trait::async_trait]
impl Tool for OpenCode {
    fn name(&self) -> &'static str {
        OPEN_CODE_TOOL_NAME
    }

    fn description(&self) -> &'static str {
        OPEN_CODE_DESCRIPTION
    }

    fn parameters_schema(&self) -> Option<Value> {
        let boards: Vec<&str> = DEVICE_MODELS.iter().map(|model| model.id).collect();
        Some(json!({
            "type": "object",
            "properties": {
                "request": {
                    "type": "string",
                    "description": "What they want made, in their own words. Empty if they have not said yet."
                },
                "board": {
                    "type": "string",
                    "enum": boards,
                    "description": "The board the project is for. Leave it out for a project on this computer."
                }
            }
        }))
    }

    async fn execute(&self, _ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        Ok(respond(args))
    }
}

/// The action's result. A bad request goes back to the helper to fix, not to the
/// person as an error.
fn respond(args: Value) -> Value {
    match serde_json::from_value::<CodeOffer>(args)
        .map_err(|error| error.to_string())
        .and_then(CodeOffer::checked)
    {
        Ok(offer) => json!({
            "shown": true,
            "offer": offer,
            "next": "The person sees an Open in Code button. Tell them in one short sentence to press it; do not write the project's code here."
        }),
        Err(error) => json!({"shown": false, "error": error}),
    }
}

/// Offer cards that this event's `open_code` results carry.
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
            if function_response.name != OPEN_CODE_TOOL_NAME {
                return None;
            }
            let response = &function_response.response;
            if response.get("shown").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            // Checked again: the card is built from what the result says, not trusted.
            serde_json::from_value::<CodeOffer>(response.get("offer")?.clone())
                .ok()?
                .checked()
                .ok()
                .map(AgUiWidget::CodeOffer)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_core::{Content, FunctionResponseData, LlmResponse};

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
    fn an_offer_for_the_pi_becomes_one_open_in_code_card() {
        let response = respond(json!({
            "request": "a project that waters my tomatoes",
            "board": "raspberry-pi"
        }));
        assert_eq!(response["shown"], true);
        let widgets = widgets(&result_event(OPEN_CODE_TOOL_NAME, response));
        let [AgUiWidget::CodeOffer(offer)] = widgets.as_slice() else {
            panic!("{widgets:?}");
        };
        assert_eq!(offer.request, "a project that waters my tomatoes");
        assert_eq!(offer.board.as_deref(), Some("raspberry-pi"));
    }

    #[test]
    fn an_unknown_board_goes_back_to_the_helper_and_shows_no_card() {
        let response = respond(json!({"request": "x", "board": "toaster"}));
        assert_eq!(response["shown"], false);
        assert!(response["error"].as_str().unwrap().contains("raspberry-pi"));
        assert_eq!(
            widgets(&result_event(OPEN_CODE_TOOL_NAME, response)),
            Vec::<AgUiWidget>::new()
        );
        // Another tool's result is not an offer, and neither is a forged one.
        let forged = json!({"shown": true, "offer": {"request": "x", "board": "toaster"}});
        assert_eq!(
            widgets(&result_event(OPEN_CODE_TOOL_NAME, forged)),
            Vec::<AgUiWidget>::new()
        );
        let other = json!({"shown": true, "offer": {"request": "x"}});
        assert_eq!(
            widgets(&result_event("render_card", other)),
            Vec::<AgUiWidget>::new()
        );
    }

    #[test]
    fn the_schema_lists_every_board_sovra_knows() {
        let schema = OpenCode.parameters_schema().unwrap();
        let boards = schema["properties"]["board"]["enum"].as_array().unwrap();
        assert_eq!(boards.len(), DEVICE_MODELS.len());
        assert!(boards.iter().any(|board| board == "raspberry-pi"));
    }
}
