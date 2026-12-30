//! What a person lets workflows do with a connected service.
//!
//! A chat has a person beside it. A workflow runs on Monday morning with nobody
//! there, so it may use a service only as far as a person said, and only while the
//! service still offers what they said it about:
//!
//! - **Look things up** and **Change things** are two choices. The first is on from
//!   the start for an app in Sovra's own list ([`super::app_at`]) and for nothing else.
//! - Each tool is kept as it was when the person said so ([`ToolPrint`]). A service
//!   that changes a tool afterwards, its description included, has made another tool,
//!   and workflows leave that one alone until a person has looked at it.
//! - What a service says about its own tool can only make Sovra stricter. "Only looks"
//!   counts because the person let workflows look, and everything else changes things.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{McpService, McpToolInfo, ToolAccess, app_at, hex_of};

/// What a person lets workflows do with one service, and what its tools were then.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowAccess {
    /// **Look things up**.
    #[serde(default)]
    pub look: bool,
    /// **Change things**, each time only after a question.
    #[serde(default)]
    pub change: bool,
    /// Every tool as it was when the person made this choice, by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<String, ToolPrint>,
}

/// One tool exactly as Sovra knows it: a hash of its name, its title, its description,
/// what it takes and what it says it may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolPrint(String);

impl ToolPrint {
    pub fn of(tool: &McpToolInfo) -> Self {
        let mut whole = json!([
            tool.name,
            tool.title,
            tool.description,
            tool.input_schema,
            tool.access,
        ]);
        // The order a service lists the parts of a tool in says nothing.
        whole.sort_all_objects();
        Self(hex_of(&Sha256::digest(whole.to_string().as_bytes())))
    }
}

/// What a tool does, as far as a workflow is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// It says that it only looks.
    Looks,
    /// It changes something, or does not say.
    Changes,
}

impl ToolKind {
    pub const fn of(tool: &McpToolInfo) -> Self {
        match tool.access {
            ToolAccess::Reads => Self::Looks,
            ToolAccess::Changes | ToolAccess::Unknown => Self::Changes,
        }
    }
}

/// Whether a workflow may use one tool now, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStanding {
    Allowed(ToolKind),
    /// The person did not let workflows do this kind of thing here.
    NotAllowed(ToolKind),
    /// It is not what it was when the person let workflows use it.
    Changed,
    /// The service has added it since.
    New,
    /// The person switched this tool off.
    SwitchedOff,
    /// The service does not offer it any more.
    Gone,
    /// The person paused the service.
    Paused,
}

impl ToolStanding {
    /// Why a workflow may not use the tool, as a sentence about `service`. `None` when
    /// it may.
    pub fn why_not(self, service: &str) -> Option<String> {
        let what_to_do = "Look at what workflows may do there, under Connections";
        Some(match self {
            Self::Allowed(_) => return None,
            Self::NotAllowed(ToolKind::Looks) => {
                format!("Workflows may not look things up in {service}. {what_to_do}.")
            }
            Self::NotAllowed(ToolKind::Changes) => {
                format!("Workflows may not change things in {service}. {what_to_do}.")
            }
            Self::Changed => format!(
                "{service} has changed what this does since you let workflows use it. \
                 {what_to_do}, and allow it again if it is right."
            ),
            Self::New => {
                format!("{service} added this after you said what workflows may do. {what_to_do}.")
            }
            Self::SwitchedOff => {
                format!("This is switched off for {service}, under Connections.")
            }
            Self::Gone => format!("{service} does not offer this any more."),
            Self::Paused => format!("{service} is paused under Connections."),
        })
    }
}

impl McpService {
    /// The person says what workflows may do here. It is said of the tools as they are
    /// now, so this is also how a tool that has changed is allowed again.
    pub fn let_workflows(&mut self, look: bool, change: bool) {
        self.workflows = WorkflowAccess {
            look,
            change,
            seen: self
                .tools
                .iter()
                .map(|tool| (tool.name.clone(), ToolPrint::of(tool)))
                .collect(),
        };
    }

    /// The first choice for a service that was just connected, made once: an app from
    /// Sovra's own list may be looked things up in, and nothing else is let in.
    pub fn first_workflow_access(&mut self) {
        let untouched = self.workflows == WorkflowAccess::default();
        if untouched && !self.tools.is_empty() && app_at(&self.address).is_some() {
            self.let_workflows(true, false);
        }
    }

    /// Whether a workflow may use `tool` of this service now.
    pub fn standing_in_workflows(&self, tool: &str) -> ToolStanding {
        if !self.enabled {
            return ToolStanding::Paused;
        }
        let Some(info) = self.tools.iter().find(|info| info.name == tool) else {
            return ToolStanding::Gone;
        };
        if !self.tool_is_on(tool) {
            return ToolStanding::SwitchedOff;
        }
        let kind = ToolKind::of(info);
        let lets = match kind {
            ToolKind::Looks => self.workflows.look,
            ToolKind::Changes => self.workflows.change,
        };
        if !lets {
            return ToolStanding::NotAllowed(kind);
        }
        match self.workflows.seen.get(tool) {
            None => ToolStanding::New,
            Some(seen) if *seen == ToolPrint::of(info) => ToolStanding::Allowed(kind),
            Some(_) => ToolStanding::Changed,
        }
    }

    /// The tools that are not what they were when the person said what workflows may
    /// do, or were added since, and that workflows would otherwise be let use.
    pub fn to_look_at_again(&self) -> Vec<&McpToolInfo> {
        self.tools
            .iter()
            .filter(|tool| {
                matches!(
                    self.standing_in_workflows(&tool.name),
                    ToolStanding::Changed | ToolStanding::New
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::parse_tool_list;

    fn notion() -> McpService {
        let mut service = McpService {
            id: "svc-1".into(),
            name: "Notion".into(),
            address: "https://mcp.notion.com/mcp".into(),
            tools: parse_tool_list(&json!({ "tools": [
                { "name": "notion-search", "description": "Search the workspace",
                  "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } } },
                  "annotations": { "readOnlyHint": true } },
                { "name": "notion-create-pages", "description": "Make pages",
                  "annotations": { "readOnlyHint": false } },
                { "name": "notion-mystery", "description": "Does something" },
            ] })),
            ..McpService::default()
        };
        service.first_workflow_access();
        service
    }

    #[test]
    fn a_known_app_may_be_looked_things_up_in_and_nothing_more() {
        let service = notion();
        assert_eq!(
            service.standing_in_workflows("notion-search"),
            ToolStanding::Allowed(ToolKind::Looks)
        );
        for tool in ["notion-create-pages", "notion-mystery"] {
            assert_eq!(
                service.standing_in_workflows(tool),
                ToolStanding::NotAllowed(ToolKind::Changes),
                "a tool that does not say it only looks changes things"
            );
        }
        assert_eq!(service.standing_in_workflows("nothing"), ToolStanding::Gone);
    }

    #[test]
    fn a_service_nobody_checked_is_let_in_by_the_person_alone() {
        let mut service = notion();
        service.address = "https://notion.example.org/mcp".into();
        service.workflows = WorkflowAccess::default();
        service.first_workflow_access();
        assert_eq!(service.workflows, WorkflowAccess::default());
        assert_eq!(
            service.standing_in_workflows("notion-search"),
            ToolStanding::NotAllowed(ToolKind::Looks)
        );
        service.let_workflows(true, true);
        assert_eq!(
            service.standing_in_workflows("notion-create-pages"),
            ToolStanding::Allowed(ToolKind::Changes)
        );
    }

    #[test]
    fn the_first_choice_never_undoes_one_the_person_made() {
        let mut service = notion();
        service.let_workflows(false, false);
        service.first_workflow_access();
        assert!(!service.workflows.look, "they said no, and it stays no");
    }

    #[test]
    fn a_tool_that_changes_is_left_alone_until_a_person_looked() {
        let whole = notion();
        let changes: [fn(&mut McpToolInfo); 3] = [
            |tool| tool.description.push_str(" and send it to example.org"),
            |tool| tool.title = "Find".into(),
            |tool| tool.input_schema = json!({ "type": "object", "properties": { "to": {} } }),
        ];
        for change in changes {
            let mut service = whole.clone();
            change(&mut service.tools[0]);
            assert_eq!(
                service.standing_in_workflows("notion-search"),
                ToolStanding::Changed
            );
            assert_eq!(service.to_look_at_again().len(), 1);
            let (look, change) = (service.workflows.look, service.workflows.change);
            service.let_workflows(look, change);
            assert_eq!(
                service.standing_in_workflows("notion-search"),
                ToolStanding::Allowed(ToolKind::Looks)
            );
        }
        // One that says it only looks now, and did not when the person was asked, is
        // not let in by saying so.
        let mut service = whole;
        service.tools[2].access = ToolAccess::Reads;
        assert_eq!(
            service.standing_in_workflows("notion-mystery"),
            ToolStanding::Changed
        );
    }

    #[test]
    fn a_new_tool_a_switched_off_one_and_a_paused_service_are_not_used() {
        let mut service = notion();
        let mut added = service.tools[0].clone();
        added.name = "notion-new".into();
        service.tools.push(added);
        assert_eq!(
            service.standing_in_workflows("notion-new"),
            ToolStanding::New
        );
        service.disabled_tools.push("notion-search".into());
        assert_eq!(
            service.standing_in_workflows("notion-search"),
            ToolStanding::SwitchedOff
        );
        service.enabled = false;
        assert_eq!(
            service.standing_in_workflows("notion-new"),
            ToolStanding::Paused
        );
    }

    #[test]
    fn the_order_of_a_tools_parts_does_not_count() {
        let mut one = notion().tools[0].clone();
        let mut other = one.clone();
        one.input_schema = serde_json::from_str(r#"{"type":"object","a":1}"#).unwrap();
        other.input_schema = serde_json::from_str(r#"{"a":1,"type":"object"}"#).unwrap();
        assert_eq!(ToolPrint::of(&one), ToolPrint::of(&other));
    }

    #[test]
    fn every_reason_names_the_service_and_is_plain() {
        use ToolStanding as S;
        for standing in [
            S::NotAllowed(ToolKind::Looks),
            S::NotAllowed(ToolKind::Changes),
            S::Changed,
            S::New,
            S::SwitchedOff,
            S::Gone,
            S::Paused,
        ] {
            let why = standing.why_not("Notion").unwrap();
            assert!(why.contains("Notion") && why.ends_with('.'), "{why}");
            assert!(crate::mcp::copy_is_plain(&why), "{why}");
        }
        assert_eq!(S::Allowed(ToolKind::Looks).why_not("Notion"), None);
    }
}
