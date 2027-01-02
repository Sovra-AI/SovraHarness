//! Capability providers: the real tools behind roster specialists.
//!
//! `sovra-core` decides which specialists a turn may offer from the set of
//! [`Capability`]s present ([`sovra_core::available_specialists`]). A provider
//! supplies one capability's ADK tools, the procedure every specialist it equips
//! follows, and an optional routing rule for the orchestrator. Adding an
//! integration is one struct, one `impl CapabilityProvider`, and one line where
//! the harness collects providers; the orchestrator itself never names a
//! specialist.

use std::sync::Arc;

use adk_core::Tool;
use sovra_core::{Capability, WEB_SEARCH_AGENT_ID};

use crate::required_delegation::FirstCall;
use crate::web_search::{self, SearchClient};

/// Reuse the turn's granted readers without handing helpers proposal, UI or
/// connected-service tools. Cloning the handles preserves scope and revocation.
pub(crate) fn shared_knowledge_tools(
    tools: &[Arc<dyn Tool>],
) -> impl Iterator<Item = Arc<dyn Tool>> + '_ {
    tools
        .iter()
        .filter(|tool| {
            tool.is_read_only()
                && (crate::file_index::TOOL_NAMES.contains(&tool.name())
                    || matches!(
                        tool.name(),
                        crate::recall::LOOKUP_NAME
                            | "read_attachment"
                            | crate::source_analysis::ANALYZE
                            | crate::source_analysis::SEARCH
                    ))
        })
        .cloned()
}

pub(crate) trait CapabilityProvider: Send + Sync {
    fn capability(&self) -> Capability;

    /// Fresh tool handles for one equipped specialist.
    fn tools(&self) -> Vec<Arc<dyn Tool>>;

    /// How an equipped specialist uses these tools; appended to its instruction.
    fn procedure(&self) -> String;

    /// When the orchestrator should reach for this capability, in addition to
    /// the specialist descriptions it already reads. `None` when those suffice.
    fn routing_rule(&self) -> Option<String>;

    /// The call an equipped specialist must make before answering, so a model
    /// that skips its tools still answers from real results. `None` when the
    /// specialist may answer without calling anything.
    fn first_call(&self) -> Option<FirstCall> {
        None
    }
}

/// Account integrations share tool registration; policy stays with each toolset.
pub(crate) struct ConnectedToolsProvider {
    pub capability: Capability,
    pub tools: Vec<Arc<dyn Tool>>,
    pub procedure: String,
    pub routing: String,
    pub first_tool: Option<&'static str>,
}

impl CapabilityProvider for ConnectedToolsProvider {
    fn capability(&self) -> Capability {
        self.capability
    }
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools.clone()
    }
    fn procedure(&self) -> String {
        self.procedure.clone()
    }
    fn routing_rule(&self) -> Option<String> {
        Some(self.routing.clone())
    }
    fn first_call(&self) -> Option<FirstCall> {
        self.first_tool.map(|name| FirstCall::Tool {
            name,
            args: |_| serde_json::json!({}),
        })
    }
}

/// Built-in keyless web search plus page reading.
pub(crate) struct WebSearchProvider {
    client: SearchClient,
}

impl WebSearchProvider {
    pub(crate) fn new(client: SearchClient) -> Self {
        Self { client }
    }
}

impl CapabilityProvider for WebSearchProvider {
    fn capability(&self) -> Capability {
        Capability::WebSearch
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        web_search::agent_tools(&self.client)
    }

    fn procedure(&self) -> String {
        web_search::web_search_instruction("")
    }

    fn first_call(&self) -> Option<FirstCall> {
        Some(FirstCall::Tool {
            name: web_search::WEB_SEARCH_TOOL_NAME,
            args: |request| serde_json::json!({ "queries": [request] }),
        })
    }

    fn routing_rule(&self) -> Option<String> {
        Some(format!(
            "When the user asks you to search or look something up, or the answer depends on \
             current or checkable facts (news, prices, opening hours, sports results, weather, \
             or anything after your training data), call {WEB_SEARCH_AGENT_ID} or a more \
             specific web-backed specialist before you answer, even if files are attached and \
             even if the topic mentions rust or code. Then cite only the titles and URLs it \
             returns. Greetings and questions you can answer reliably from general knowledge \
             are answered by you directly. A question about the user's own records, such as \
             a reading, a budget, a date or a person in their files, is not a web question: \
             when connected-folder passages or file tools are present, answer from those and \
             search the web only if the user asks for the web."
        ))
    }
}

/// Tool names that belong to a provider and must never sit on the parent.
pub(crate) fn is_provider_tool(name: &str) -> bool {
    web_search::is_search_tool(name)
        || crate::documents::is_reader_tool(name)
        || crate::communications::TOOL_NAMES.contains(&name)
        || crate::google::TOOL_NAMES.contains(&name)
        || crate::microsoft::TOOL_NAMES.contains(&name)
        || crate::github::TOOL_NAMES.contains(&name)
        || crate::notebooklm::TOOL_NAMES.contains(&name)
        || crate::storage::TOOL_NAMES.contains(&name)
        || crate::schedules::TOOL_NAMES.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: the Microsoft tools were missing here, so all of them stayed on
    /// the orchestrator as well as on the Microsoft specialist.
    #[test]
    fn every_connected_account_tool_belongs_to_a_provider() {
        let sets: [&[&str]; 7] = [
            &crate::communications::TOOL_NAMES,
            &crate::google::TOOL_NAMES,
            crate::microsoft::TOOL_NAMES,
            &crate::github::TOOL_NAMES,
            &crate::notebooklm::TOOL_NAMES,
            &crate::storage::TOOL_NAMES,
            &crate::schedules::TOOL_NAMES,
        ];
        for name in sets.iter().flat_map(|names| names.iter()) {
            assert!(is_provider_tool(name), "{name} would stay on the parent");
        }
    }

    #[test]
    fn web_provider_equips_search_and_reading_and_routes_current_facts() {
        let provider = WebSearchProvider::new(
            SearchClient::built_in(None, web_search::test_dns()).expect("offline build"),
        );
        assert_eq!(provider.capability(), Capability::WebSearch);
        let names: Vec<String> = provider
            .tools()
            .iter()
            .map(|tool| tool.name().to_owned())
            .collect();
        assert_eq!(names, ["web_search", "read_web_page"]);
        assert!(names.iter().all(|name| is_provider_tool(name)));
        let rule = provider.routing_rule().expect("web routing rule");
        assert!(rule.contains(WEB_SEARCH_AGENT_ID));
        assert!(rule.contains("opening hours"));
        assert!(provider.procedure().contains("web_search"));
    }
}
