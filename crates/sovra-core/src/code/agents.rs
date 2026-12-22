//! `OpenCode`'s built-in agents as permission presets.
//!
//! `OpenCode` starts every agent from one default ruleset (`*:* allow`, then asks before
//! `.env` files) and appends the agent's own rules; the project's `opencode.json` rules
//! come after that. Sovra keeps the same order. Its permission *modes* stand in for the
//! `*:* allow` floor: a blanket allow means "the mode decides", so Manual still asks
//! before edits while Accept edits applies them, and a blanket deny or ask is literal.

use serde::{Deserialize, Serialize};

use super::{PathPattern, PermissionMode, PermissionRule, RuleEffect, RuleTarget};

/// One of `OpenCode`'s built-in agents. `build` and `plan` drive a session; `general`
/// and `explore` are the helpers a session may hand work to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CodeAgent {
    /// The default: everything the mode and rules allow.
    Build,
    /// Reads and asks questions; edits are refused until the plan is approved.
    Plan,
    /// A helper for research and multi-step work; cannot ask the person or spawn
    /// further helpers.
    General,
    /// A fast read-only helper for finding files and reading code.
    Explore,
}

impl CodeAgent {
    pub const ALL: [Self; 4] = [Self::Build, Self::Plan, Self::General, Self::Explore];

    /// The id `OpenCode` files and the `subagent` tool use.
    pub fn id(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Plan => "plan",
            Self::General => "general",
            Self::Explore => "explore",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|agent| agent.id() == id.trim())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Plan => "Plan",
            Self::General => "General",
            Self::Explore => "Explore",
        }
    }

    /// `OpenCode`'s description, which the model reads when choosing a helper.
    pub fn description(self) -> &'static str {
        match self {
            Self::Build => "The default agent. Executes tools based on configured permissions.",
            Self::Plan => {
                "Read-only agent for exploring the codebase and planning work before implementation."
            }
            Self::General => {
                "General-purpose agent for researching complex questions and executing multi-step tasks. Use this agent to execute multiple units of work in parallel."
            }
            Self::Explore => {
                "Fast agent specialized for exploring codebases. Use this when you need to quickly find files by patterns, search code for keywords, or answer questions about the codebase. Specify the desired thoroughness: \"quick\", \"medium\" or \"very thorough\"."
            }
        }
    }

    /// Whether the agent only runs as a helper of a session, never as the session.
    pub fn is_subagent(self) -> bool {
        match self {
            Self::Build | Self::Plan => false,
            Self::General | Self::Explore => true,
        }
    }

    /// The agent a session runs as: Plan mode is `OpenCode`'s plan agent; otherwise the
    /// project's `default_agent` when it names a session agent, else `build`.
    pub fn for_session(mode: PermissionMode, default_agent: Option<&str>) -> Self {
        match mode {
            PermissionMode::Plan => Self::Plan,
            PermissionMode::Manual
            | PermissionMode::AcceptEdits
            | PermissionMode::Auto
            | PermissionMode::Bypass => default_agent
                .and_then(Self::from_id)
                .filter(|agent| !agent.is_subagent())
                .unwrap_or(Self::Build),
        }
    }

    /// The default rules followed by this agent's own, in `OpenCode`'s order.
    pub fn rules(self) -> Vec<PermissionRule> {
        let mut rules = default_rules();
        match self {
            Self::Build => rules.push(tool(RuleEffect::Allow, "question")),
            Self::Plan => {
                rules.push(tool(RuleEffect::Allow, "question"));
                rules.push(edit(RuleEffect::Deny, "**"));
            }
            Self::General => {
                rules.push(tool(RuleEffect::Deny, "question"));
                rules.push(tool(RuleEffect::Deny, "subagent"));
            }
            Self::Explore => {
                rules.push(any(RuleEffect::Deny));
                rules.push(any_command(RuleEffect::Allow));
                rules.push(tool(RuleEffect::Allow, "grep"));
                rules.push(tool(RuleEffect::Allow, "glob"));
                rules.push(tool(RuleEffect::Allow, "webfetch"));
                rules.push(tool(RuleEffect::Allow, "websearch"));
                rules.push(read(RuleEffect::Allow, "**"));
                rules.extend(env_rules());
                rules.push(tool(RuleEffect::Deny, "subagent"));
                rules.push(outside(RuleEffect::Allow));
            }
        }
        rules
    }
}

/// `OpenCode`'s base policy: everything follows the mode, except that `.env` files ask
/// before they are read and `.env.example` files don't.
pub fn default_rules() -> Vec<PermissionRule> {
    let mut rules = vec![any(RuleEffect::Allow)];
    rules.extend(env_rules());
    rules
}

/// The rules one session checks against: the agent's, then the project's configured
/// rules, so a later project rule narrows or widens an agent rule as `OpenCode` does.
pub fn session_rules(agent: CodeAgent, configured: &[PermissionRule]) -> Vec<PermissionRule> {
    let mut rules = agent.rules();
    rules.extend(configured.iter().cloned());
    rules
}

fn env_rules() -> [PermissionRule; 3] {
    [
        read(RuleEffect::Ask, "**/*.env"),
        read(RuleEffect::Ask, "**/*.env.*"),
        read(RuleEffect::Allow, "**/*.env.example"),
    ]
}

fn any(effect: RuleEffect) -> PermissionRule {
    PermissionRule {
        effect,
        target: RuleTarget::Any,
    }
}

fn any_command(effect: RuleEffect) -> PermissionRule {
    PermissionRule {
        effect,
        target: RuleTarget::AnyCommand,
    }
}

fn outside(effect: RuleEffect) -> PermissionRule {
    PermissionRule {
        effect,
        target: RuleTarget::Outside {
            folder: "/".to_owned(),
        },
    }
}

fn read(effect: RuleEffect, pattern: &str) -> PermissionRule {
    PermissionRule {
        effect,
        target: RuleTarget::Read(PathPattern::new(pattern).expect("built-in patterns are valid")),
    }
}

fn edit(effect: RuleEffect, pattern: &str) -> PermissionRule {
    PermissionRule {
        effect,
        target: RuleTarget::Edit(PathPattern::new(pattern).expect("built-in patterns are valid")),
    }
}

fn tool(effect: RuleEffect, action: &str) -> PermissionRule {
    PermissionRule {
        effect,
        target: RuleTarget::Tool {
            action: action.to_owned(),
            pattern: "*".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{CodeAgent, default_rules, session_rules};
    use crate::code::{
        AskReason, Catastrophe, CheckContext, Decision, DenyReason, PermissionMode, PermissionRule,
        PermissionSet, ProjectPath, RuleEffect, RuleTarget, ToolAction, decide,
    };
    use crate::terminal::HostOs;

    fn set(agent: CodeAgent, configured: &[PermissionRule]) -> PermissionSet {
        PermissionSet {
            rules: session_rules(agent, configured),
            approvals: Vec::new(),
        }
    }

    fn context(mode: PermissionMode) -> CheckContext {
        CheckContext {
            mode,
            sandboxed: true,
            os: HostOs::Linux,
        }
    }

    fn read(path: &str) -> ToolAction {
        ToolAction::Read(ProjectPath::Inside(path.to_owned()))
    }

    fn tool(action: &str, read_only: bool) -> ToolAction {
        ToolAction::Tool {
            action: action.to_owned(),
            resource: "x".to_owned(),
            read_only,
        }
    }

    #[test]
    fn env_files_ask_before_they_are_read_and_examples_do_not() {
        let set = set(CodeAgent::Build, &[]);
        let manual = context(PermissionMode::Manual);
        let auto = context(PermissionMode::Auto);
        for path in [".env", "config/.env.local", "apps/web/prod.env"] {
            assert_eq!(
                decide(&set, &read(path), manual),
                Decision::Ask(AskReason::Rule),
                "{path}"
            );
            // Auto never asks; passwords and keys are on its catastrophic list.
            assert_eq!(
                decide(&set, &read(path), auto),
                Decision::Deny(DenyReason::Catastrophic(Catastrophe::Secrets)),
                "{path}"
            );
        }
        for mode in [manual, auto] {
            assert_eq!(decide(&set, &read(".env.example"), mode), Decision::Allow);
            assert_eq!(decide(&set, &read("src/main.rs"), mode), Decision::Allow);
        }
        assert_eq!(default_rules().len(), 4);
    }

    #[test]
    fn the_mode_still_decides_edits_and_commands_under_the_defaults() {
        let set = set(CodeAgent::Build, &[]);
        let edit = ToolAction::Edit(ProjectPath::Inside("src/lib.rs".into()));
        assert_eq!(
            decide(&set, &edit, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&set, &edit, context(PermissionMode::AcceptEdits)),
            Decision::Allow
        );
        let command = ToolAction::Command {
            command: "cargo test".into(),
            directories: Vec::new(),
            reads: Vec::new(),
        };
        assert_eq!(
            decide(&set, &command, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&set, &command, context(PermissionMode::Auto)),
            Decision::Allow
        );
    }

    #[test]
    fn plan_denies_edits_and_both_session_agents_may_ask_questions() {
        let plan = set(CodeAgent::Plan, &[]);
        assert_eq!(
            decide(
                &plan,
                &ToolAction::Edit(ProjectPath::Inside("src/lib.rs".into())),
                context(PermissionMode::Plan)
            ),
            Decision::Deny(DenyReason::PlanMode)
        );
        for agent in [CodeAgent::Build, CodeAgent::Plan] {
            assert_eq!(
                decide(
                    &set(agent, &[]),
                    &tool("question", false),
                    context(PermissionMode::Manual)
                ),
                Decision::Allow,
                "{agent:?}"
            );
        }
    }

    #[test]
    fn general_cannot_ask_the_person_or_spawn_helpers() {
        let general = set(CodeAgent::General, &[]);
        let bypass = context(PermissionMode::Bypass);
        assert_eq!(
            decide(&general, &tool("question", false), bypass),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(&general, &tool("subagent", false), bypass),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(&general, &read("src/lib.rs"), bypass),
            Decision::Allow
        );
    }

    #[test]
    fn explore_only_reads_searches_fetches_and_runs_commands_the_mode_allows() {
        let explore = set(CodeAgent::Explore, &[]);
        let auto = context(PermissionMode::Auto);
        assert_eq!(
            decide(
                &explore,
                &ToolAction::Edit(ProjectPath::Inside("src/lib.rs".into())),
                auto
            ),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(&explore, &tool("subagent", false), auto),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(&explore, &tool("question", false), auto),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(
                &explore,
                &ToolAction::Connected {
                    service_id: "figma".into(),
                    tool: "get_file".into(),
                    read_only: true,
                },
                auto
            ),
            Decision::Deny(DenyReason::Rule)
        );
        for action in ["grep", "glob", "webfetch", "websearch"] {
            assert_eq!(
                decide(&explore, &tool(action, true), auto),
                Decision::Allow,
                "{action}"
            );
        }
        assert_eq!(decide(&explore, &read("src/lib.rs"), auto), Decision::Allow);
        assert_eq!(
            decide(&explore, &read(".env"), auto),
            Decision::Deny(DenyReason::Catastrophic(Catastrophe::Secrets))
        );
        assert_eq!(
            decide(
                &explore,
                &ToolAction::Read(ProjectPath::Outside("/etc/hosts".into())),
                auto
            ),
            Decision::Allow
        );
        let command = ToolAction::Command {
            command: "rg TODO".into(),
            directories: Vec::new(),
            reads: Vec::new(),
        };
        assert_eq!(decide(&explore, &command, auto), Decision::Allow);
        assert_eq!(
            decide(&explore, &command, context(PermissionMode::Manual)),
            Decision::Allow,
            "read-only commands never ask"
        );
        assert_eq!(
            decide(
                &explore,
                &ToolAction::Command {
                    command: "cargo build".into(),
                    directories: Vec::new(),
                    reads: Vec::new(),
                },
                context(PermissionMode::Manual)
            ),
            Decision::Ask(AskReason::Mode)
        );
    }

    #[test]
    fn project_rules_come_after_the_agent_and_win() {
        let configured = [PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Read(crate::code::PathPattern::new("**/*.env").expect("pattern")),
        }];
        let set = set(CodeAgent::Build, &configured);
        assert_eq!(
            decide(&set, &read(".env"), context(PermissionMode::Manual)),
            Decision::Allow
        );
        assert_eq!(set.rules.len(), default_rules().len() + 2);
    }

    #[test]
    fn the_session_agent_follows_the_mode_then_the_default_agent() {
        assert_eq!(
            CodeAgent::for_session(PermissionMode::Plan, Some("build")),
            CodeAgent::Plan
        );
        assert_eq!(
            CodeAgent::for_session(PermissionMode::Manual, None),
            CodeAgent::Build
        );
        assert_eq!(
            CodeAgent::for_session(PermissionMode::Manual, Some("plan")),
            CodeAgent::Plan
        );
        // Helpers can't drive a session; a typo falls back to build.
        assert_eq!(
            CodeAgent::for_session(PermissionMode::Auto, Some("explore")),
            CodeAgent::Build
        );
        assert_eq!(
            CodeAgent::for_session(PermissionMode::Auto, Some("builder")),
            CodeAgent::Build
        );
        assert_eq!(CodeAgent::from_id(" general "), Some(CodeAgent::General));
        assert!(CodeAgent::General.is_subagent() && CodeAgent::Explore.is_subagent());
        assert!(!CodeAgent::Build.is_subagent() && !CodeAgent::Plan.is_subagent());
    }
}
