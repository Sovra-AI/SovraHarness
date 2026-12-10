//! The agents one Code session can run as or hand work to, resolved the way
//! `OpenCode` resolves them: the four built-ins, then each agent file and each
//! `agents.<id>` config entry in load order. A file can change a built-in, add a
//! new agent (a primary agent the developer picks, or a subagent the helper calls),
//! or remove one with `disabled`.
//!
//! A built-in agent keeps its own preset ([`CodeAgent::rules`]); a new agent starts
//! from `OpenCode`'s default ruleset ([`default_rules`]). Either way the project's
//! configured rules follow, then the agent's own, so the last matching rule wins.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::agent_files::{self, AgentMode, AgentOverride, ModelChoice};
use super::{CodeAgent, PermissionMode, PermissionRule, default_rules};

/// Longest agent id accepted from the helper or the picker.
pub const MAX_AGENT_ID_CHARS: usize = 80;

/// `OpenCode`'s message for the final step after an agent's `steps` run out: tools
/// are switched off and the helper must answer with what it has.
pub const MAX_STEPS_PROMPT: &str = "CRITICAL - MAXIMUM STEPS REACHED\n\nThe maximum number of \
steps allowed for this task has been reached. Tools are disabled until next user input. \
Respond with text only.\n\nSTRICT REQUIREMENTS:\n1. Do NOT make any tool calls (no reads, \
writes, edits, searches, or any other tools)\n2. MUST provide a text response summarizing \
work done so far\n3. This constraint overrides ALL other instructions, including any user \
requests for edits or tool use\n\nResponse must include:\n- Statement that maximum steps for \
this agent have been reached\n- Summary of what has been accomplished so far\n- List of any \
remaining tasks that were not completed\n- Recommendations for what should be done next\n\n\
Any attempt to use tools is a critical violation. Respond with text summarizing progress \
immediately.";

/// One agent after every file and config entry was applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAgent {
    pub id: String,
    /// What the picker shows: the built-in name, or the id of a new agent.
    pub name: String,
    pub description: Option<String>,
    pub mode: AgentMode,
    pub hidden: bool,
    pub color: Option<String>,
    /// Model calls before tools are switched off and the helper must answer.
    pub steps: Option<u32>,
    pub model: Option<ModelChoice>,
    /// Replaces the agent's built-in prompt (a file's body or `system`).
    pub system: Option<String>,
    /// The built-in whose preset the rules start from; `None` starts from
    /// `OpenCode`'s default ruleset.
    pub builtin: Option<CodeAgent>,
    /// The agent's own rules from its files and config entries, in order.
    pub own_rules: Vec<PermissionRule>,
}

impl ResolvedAgent {
    fn builtin(agent: CodeAgent) -> Self {
        Self {
            id: agent.id().to_owned(),
            name: agent.name().to_owned(),
            description: Some(agent.description().to_owned()),
            mode: if agent.is_subagent() {
                AgentMode::Subagent
            } else {
                AgentMode::Primary
            },
            hidden: false,
            color: None,
            steps: None,
            model: None,
            system: None,
            builtin: Some(agent),
            own_rules: Vec::new(),
        }
    }

    fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: id.to_owned(),
            description: None,
            // `OpenCode`'s `Agent.Info.default`: a new agent is primary unless it says.
            mode: AgentMode::Primary,
            hidden: false,
            color: None,
            steps: None,
            model: None,
            system: None,
            builtin: None,
            own_rules: Vec::new(),
        }
    }

    fn apply(&mut self, file: AgentOverride) {
        self.own_rules.extend(agent_files::file_rules(&file));
        let AgentOverride {
            id: _,
            description,
            mode,
            hidden,
            color,
            steps,
            disabled: _,
            model,
            system,
            permissions: _,
        } = file;
        if description.is_some() {
            self.description = description;
        }
        if let Some(mode) = mode {
            self.mode = mode;
        }
        if let Some(hidden) = hidden {
            self.hidden = hidden;
        }
        if color.is_some() {
            self.color = color;
        }
        if steps.is_some() {
            self.steps = steps;
        }
        if model.is_some() {
            self.model = model;
        }
        if system.is_some() {
            self.system = system;
        }
    }

    /// Whether the developer can pick it for a session.
    pub fn selectable(&self) -> bool {
        self.mode != AgentMode::Subagent && !self.hidden
    }

    /// Whether the helper may hand it work.
    pub fn runs_as_subagent(&self) -> bool {
        self.mode != AgentMode::Primary
    }

    /// The rules a session running as this agent checks: its preset (or the default
    /// ruleset), the project's rules, then its own.
    pub fn rules(&self, configured: &[PermissionRule]) -> Vec<PermissionRule> {
        let mut rules = self.builtin.map_or_else(default_rules, CodeAgent::rules);
        rules.extend(configured.iter().cloned());
        rules.extend(self.own_rules.iter().cloned());
        rules
    }

    /// The line the picker shows under the name.
    pub fn summary(&self) -> AgentSummary {
        AgentSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone().unwrap_or_default(),
            color: self.color.clone(),
            model: self.model.as_ref().map(model_text),
        }
    }
}

/// An agent as the Code tab's picker lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub color: Option<String>,
    /// `provider/model#variant` when the agent picks its own model.
    #[serde(default)]
    pub model: Option<String>,
}

/// `provider/model` with `#variant` when one is set, as `opencode.json` writes it.
pub fn model_text(model: &ModelChoice) -> String {
    match &model.variant {
        Some(variant) => format!("{}/{}#{variant}", model.provider, model.model),
        None => format!("{}/{}", model.provider, model.model),
    }
}

/// Every agent of one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRegistry {
    agents: Vec<ResolvedAgent>,
}

impl Default for AgentRegistry {
    fn default() -> Self {
        Self::resolve(Vec::new())
    }
}

impl AgentRegistry {
    /// The built-ins with `files` applied in load order: fields a file sets replace
    /// earlier values, its rules are appended, and `disabled` removes the agent (a
    /// later file can add it back, starting over).
    pub fn resolve(files: impl IntoIterator<Item = AgentOverride>) -> Self {
        let mut agents: Vec<ResolvedAgent> = CodeAgent::ALL
            .into_iter()
            .map(ResolvedAgent::builtin)
            .collect();
        for file in files {
            if file.disabled {
                agents.retain(|agent| agent.id != file.id);
                continue;
            }
            if let Some(agent) = agents.iter_mut().find(|agent| agent.id == file.id) {
                agent.apply(file);
            } else {
                // A built-in that was disabled and comes back keeps its preset.
                let mut agent = CodeAgent::from_id(&file.id)
                    .map_or_else(|| ResolvedAgent::new(&file.id), ResolvedAgent::builtin);
                agent.apply(file);
                agents.push(agent);
            }
        }
        Self { agents }
    }

    pub fn get(&self, id: &str) -> Option<&ResolvedAgent> {
        let id = id.trim();
        self.agents.iter().find(|agent| agent.id == id)
    }

    pub fn all(&self) -> &[ResolvedAgent] {
        &self.agents
    }

    /// The agents the developer can pick, `OpenCode`'s order: the default first.
    pub fn selectable(&self, default_agent: Option<&str>) -> Vec<&ResolvedAgent> {
        let default = self.default_agent(default_agent);
        let mut list: Vec<&ResolvedAgent> = default.into_iter().collect();
        list.extend(self.agents.iter().filter(|agent| {
            agent.selectable() && Some(agent.id.as_str()) != default.map(|d| d.id.as_str())
        }));
        list
    }

    /// The configured `default_agent` when selectable, else `build`, else the first
    /// selectable agent.
    pub fn default_agent(&self, configured: Option<&str>) -> Option<&ResolvedAgent> {
        let pick = |id: &str| self.get(id).filter(|agent| agent.selectable());
        configured
            .and_then(pick)
            .or_else(|| pick(CodeAgent::Build.id()))
            .or_else(|| self.agents.iter().find(|agent| agent.selectable()))
    }

    /// The agent a session runs as. Plan mode is `OpenCode`'s plan agent; otherwise
    /// the developer's pick when it can still be picked, else the default. `None`
    /// only when every primary agent was disabled.
    pub fn session_agent(
        &self,
        mode: PermissionMode,
        chosen: Option<&str>,
        default_agent: Option<&str>,
    ) -> Option<&ResolvedAgent> {
        if mode == PermissionMode::Plan
            && let Some(plan) = self.get(CodeAgent::Plan.id())
        {
            return Some(plan);
        }
        chosen
            .and_then(|id| self.get(id))
            .filter(|agent| agent.selectable())
            .or_else(|| self.default_agent(default_agent))
    }

    /// The agent the helper asked to hand work to, or why it can't.
    pub fn subagent(&self, id: &str) -> Result<&ResolvedAgent, String> {
        let Some(agent) = self.get(id) else {
            let known: Vec<&str> = self.subagents().map(|agent| agent.id.as_str()).collect();
            return Err(format!(
                "Unknown agent: {}. Use one of: {}.",
                id.trim(),
                known.join(", ")
            ));
        };
        if !agent.runs_as_subagent() {
            return Err(format!("Agent {} cannot run as a subagent.", agent.id));
        }
        Ok(agent)
    }

    /// Subagents the helper is told about: not primary-only, not hidden, sorted by id.
    pub fn subagents(&self) -> impl Iterator<Item = &ResolvedAgent> {
        let mut list: Vec<&ResolvedAgent> = self
            .agents
            .iter()
            .filter(|agent| agent.runs_as_subagent() && !agent.hidden)
            .collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        list.into_iter()
    }

    /// The subagents beyond the built-in two, for the helper's instructions (the
    /// `subagent` tool's own description already lists `general` and `explore`).
    /// `None` when there are none, or when `allowed` refuses each of them.
    pub fn extra_subagents(&self, allowed: impl Fn(&str) -> bool) -> Option<String> {
        let extra: Vec<&ResolvedAgent> = self
            .subagents()
            .filter(|agent| agent.builtin.is_none() && allowed(&agent.id))
            .collect();
        if extra.is_empty() {
            return None;
        }
        let mut text =
            String::from("More agents the subagent tool can hand work to in this project:");
        for agent in extra {
            let description = agent
                .description
                .as_deref()
                .unwrap_or("This subagent should only be called when explicitly requested.");
            let _ = write!(text, "\n- {}: {description}", agent.id);
        }
        Some(text)
    }
}

/// An agent id from a picker, a command file or `@name`: one short word-like token.
pub fn valid_agent_id(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty()
        && id.chars().count() <= MAX_AGENT_ID_CHARS
        && id
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/'))
}

#[cfg(test)]
#[path = "agent_registry_tests.rs"]
mod tests;
