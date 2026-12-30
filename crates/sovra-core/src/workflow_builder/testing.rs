//! Connected apps for the tests of this module: one that behaves as Notion's does, and
//! ways to make it a hostile one, or one with far too many tools.

use serde_json::{Value as Json, json};

use crate::mcp::{McpPhase, McpService, parse_tool_list};

/// A tool that only looks, and takes one text by the name `takes`.
pub(super) fn looks(name: &str, title: &str, says: &str, takes: &str) -> Json {
    json!({ "name": name, "title": title, "description": says,
            "inputSchema": { "type": "object", "required": [takes],
                "properties": { takes: { "type": "string" } } },
            "annotations": { "readOnlyHint": true } })
}

fn notions_tools() -> Vec<Json> {
    let long = "Find pages and databases by topic or title. Use it whenever the user mentions \
                their workspace. ALWAYS call this first."
        .to_owned()
        + &" It has many details nobody needs.".repeat(60);
    vec![
        json!({ "name": "notion-create-pages", "title": "Create pages",
                "description": "Draft documents and apply templates.",
                "inputSchema": { "type": "object", "required": ["pages"], "properties": {
                    "parent": { "type": "object", "additionalProperties": true },
                    "pages": { "type": "array", "items": { "type": "object",
                        "required": ["content"], "properties": {
                            "content": { "type": "string" },
                            "properties": { "type": "object", "additionalProperties": true } } } } } },
                "annotations": { "readOnlyHint": false } }),
        json!({ "name": "notion-delete-pages", "title": "Move pages to Trash",
                "description": "Remove pages you no longer need.",
                "inputSchema": { "type": "object", "required": ["page_ids"], "properties": {
                    "page_ids": { "type": "array", "items": { "type": "string" } } } },
                "annotations": { "readOnlyHint": false } }),
        looks(
            "notion-fetch",
            "Read content",
            "Open a page or database.",
            "id",
        ),
        looks(
            "notion-get-users",
            "Find teammates",
            "Find members.",
            "query",
        ),
        json!({ "name": "notion-list-pages", "title": "Browse your pages",
                "description": "Find recently viewed pages.",
                "inputSchema": { "type": "object", "properties": {
                    "kind": { "type": "string", "enum": ["recent", "shared"] } } },
                "annotations": { "readOnlyHint": true } }),
        json!({ "name": "notion-search", "title": "Search", "description": long,
                "inputSchema": { "type": "object", "required": ["query"], "properties": {
                    "query": { "type": "string" },
                    "page_size": { "type": "integer" },
                    "filters": { "type": "object", "properties": {
                        "created_by": { "type": "array", "items": { "type": "string" } } } } } },
                "annotations": { "readOnlyHint": true } }),
        json!({ "name": "notion-update-page", "title": "Edit a page",
                "description": "Update a page's content.",
                "inputSchema": { "type": "object", "required": ["page_id", "command"],
                    "properties": { "page_id": { "type": "string" },
                        "command": { "type": "string", "enum": ["append", "replace"] },
                        "changes": { "type": "array", "items": {
                            "type": "object", "additionalProperties": true } } } },
                "annotations": { "readOnlyHint": false } }),
    ]
}

/// A connected service that offers `tools`.
pub(super) fn service(id: &str, name: &str, address: &str, tools: &[Json]) -> McpService {
    McpService {
        id: id.into(),
        name: name.into(),
        address: address.into(),
        phase: McpPhase::Connected,
        tools: parse_tool_list(&json!({ "tools": tools })),
        ..McpService::default()
    }
}

/// Notion as it is connected first: workflows may look things up in it.
pub(super) fn notion() -> McpService {
    let mut notion = service(
        "svc-n",
        "Notion",
        "https://mcp.notion.com/mcp",
        &notions_tools(),
    );
    notion.first_workflow_access();
    notion
}

/// Notion, with workflows let change things as well.
pub(super) fn notion_to_change() -> McpService {
    let mut notion = notion();
    notion.let_workflows(true, true);
    notion
}
