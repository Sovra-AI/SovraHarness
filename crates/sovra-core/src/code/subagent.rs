//! The Code helper's `subagent` tool: hand a self-contained task to a helper agent
//! (`explore` for fast read-only searching, `general` for multi-step work) that runs
//! with its own fresh conversation and that agent's rules, and get its final report
//! back. One level deep, as `OpenCode`: a subagent can't start another (its rules deny
//! `subagent`). Unlike `OpenCode` 2.4, the call waits for the child to finish instead of
//! reporting back in the background, because the Code session has no way yet to add a
//! message to a running turn.

use std::fmt::Write as _;

use super::CodeAgent;

/// Longest task text a parent may hand over.
pub const MAX_SUBAGENT_PROMPT_CHARS: usize = 32 * 1024;
/// Longest label shown for a subagent task.
pub const MAX_SUBAGENT_LABEL_CHARS: usize = 80;

/// One task for a subagent. The agent id is checked against the session's
/// [`super::agent_registry::AgentRegistry`] when the task runs, since custom
/// subagents come from the project's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentRequest {
    pub agent: String,
    /// A short label for the transcript (3–5 words).
    pub description: String,
    pub prompt: String,
}

impl SubagentRequest {
    /// Checks the helper's arguments: an agent id, a label, a task.
    pub fn new(agent: &str, description: &str, prompt: &str) -> Result<Self, String> {
        let agent = agent.trim();
        if !super::agent_registry::valid_agent_id(agent) {
            let known: Vec<&str> = subagents().map(CodeAgent::id).collect();
            return Err(format!(
                "Unknown agent: {agent}. Use one of: {}.",
                known.join(", ")
            ));
        }
        if CodeAgent::from_id(agent).is_some_and(|builtin| !builtin.is_subagent()) {
            return Err(format!("Agent {agent} cannot run as a subagent."));
        }
        let description = description.trim();
        if description.is_empty() || description.chars().count() > MAX_SUBAGENT_LABEL_CHARS {
            return Err(format!(
                "description must be a short label of 1 to {MAX_SUBAGENT_LABEL_CHARS} characters."
            ));
        }
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err("prompt must say what the subagent should do.".to_owned());
        }
        if prompt.chars().count() > MAX_SUBAGENT_PROMPT_CHARS {
            return Err(format!(
                "prompt is over {MAX_SUBAGENT_PROMPT_CHARS} characters; give the subagent the essentials."
            ));
        }
        Ok(Self {
            agent: agent.to_owned(),
            description: description.to_owned(),
            prompt: prompt.to_owned(),
        })
    }
}

/// The built-in agents a parent can hand work to.
pub fn subagents() -> impl Iterator<Item = CodeAgent> {
    CodeAgent::ALL
        .into_iter()
        .filter(|agent| agent.is_subagent())
}

/// The tool description, listing the built-in helpers with `OpenCode`'s
/// descriptions; a project's own subagents are listed in the instructions.
pub fn tool_description() -> String {
    let mut text = String::from(
        "Spawns an agent in a child session to work on the specified task, and returns its \
         final report when it finishes. New child sessions start with fresh context, so \
         include all relevant context and instructions in the prompt. Use it for searches \
         across a large codebase (explore) or for a self-contained piece of multi-step work \
         (general), and keep doing non-overlapping work yourself afterwards. Available agents:",
    );
    for agent in subagents() {
        let _ = write!(text, "\n- {}: {}", agent.id(), agent.description());
    }
    text
}

/// What the parent reads: the child's final report, marked as a subagent result.
pub fn result_text(request: &SubagentRequest, report: &str) -> String {
    let report = report.trim();
    let report = if report.is_empty() {
        "(The subagent finished without a report.)"
    } else {
        report
    };
    format!(
        "<subagent_result agent=\"{}\" task=\"{}\">\n{report}\n</subagent_result>",
        request.agent, request.description
    )
}

/// Remove only the envelope added by [`result_text`], before bounding output for the transcript.
pub fn report_body(result: &str) -> &str {
    result
        .strip_prefix("<subagent_result ")
        .and_then(|s| s.split_once(">\n"))
        .and_then(|(_, body)| body.strip_suffix("\n</subagent_result>"))
        .unwrap_or(result)
}

#[cfg(test)]
mod tests {
    use super::{CodeAgent, SubagentRequest, result_text, subagents, tool_description};

    #[test]
    fn only_helper_agents_take_tasks() {
        let ok = SubagentRequest::new(
            "explore",
            "Find the router",
            "Find where routes are defined.",
        )
        .expect("explore");
        assert_eq!(ok.agent, "explore");
        assert!(SubagentRequest::new("build", "x", "y").is_err());
        assert!(SubagentRequest::new("plan", "x", "y").is_err());
        // A project's own subagent is checked against its registry when it runs.
        assert!(SubagentRequest::new("docs-writer", "x", "y").is_ok());
        assert!(
            SubagentRequest::new("two words", "x", "y")
                .is_err_and(|error| error.contains("explore") && error.contains("general"))
        );
        assert!(SubagentRequest::new("general", " ", "y").is_err());
        assert!(SubagentRequest::new("general", "Label", " ").is_err());
        let ids: Vec<&str> = subagents().map(CodeAgent::id).collect();
        assert_eq!(ids, ["general", "explore"]);
    }

    #[test]
    fn the_description_lists_each_helper_and_results_are_marked() {
        let text = tool_description();
        assert!(text.contains("\n- explore: Fast agent specialized for exploring codebases."));
        assert!(text.contains("\n- general: General-purpose agent"));
        let request =
            SubagentRequest::new("explore", "Find the router", "Find routes.").expect("valid");
        assert_eq!(
            result_text(&request, "  routes are in src/app.rs:12  "),
            "<subagent_result agent=\"explore\" task=\"Find the router\">\nroutes are in src/app.rs:12\n</subagent_result>"
        );
        assert!(result_text(&request, "").contains("without a report"));
        assert_eq!(
            super::report_body(&result_text(&request, "One\nTwo")),
            "One\nTwo"
        );
        assert_eq!(super::report_body("One"), "One");
    }
}
