use super::{AgentRegistry, MAX_STEPS_PROMPT, model_text, valid_agent_id};
use crate::code::agent_files::{AgentMode, AgentOverride, FileRule, ModelChoice};
use crate::code::{
    CheckContext, CodeAgent, Decision, DenyReason, PermissionMode, PermissionSet, ProjectPath,
    RuleEffect, ToolAction, decide, default_rules,
};
use crate::terminal::HostOs;

fn file(id: &str) -> AgentOverride {
    AgentOverride {
        id: id.to_owned(),
        ..AgentOverride::default()
    }
}

fn ids<'a>(agents: impl IntoIterator<Item = &'a super::ResolvedAgent>) -> Vec<&'a str> {
    agents.into_iter().map(|agent| agent.id.as_str()).collect()
}

#[test]
fn the_builtins_resolve_with_their_presets() {
    let registry = AgentRegistry::default();
    assert_eq!(ids(registry.all()), ["build", "plan", "general", "explore"]);
    assert_eq!(ids(registry.selectable(None)), ["build", "plan"]);
    assert_eq!(ids(registry.subagents()), ["explore", "general"]);
    let build = registry.get("build").expect("build");
    assert_eq!(build.rules(&[]), CodeAgent::Build.rules());
    assert_eq!(build.name, "Build");
}

#[test]
fn a_new_agent_is_primary_and_starts_from_the_default_rules() {
    let reviewer = AgentOverride {
        description: Some("Reviews changes".into()),
        system: Some("You review code.".into()),
        steps: Some(3),
        model: Some(ModelChoice {
            provider: "anthropic".into(),
            model: "claude".into(),
            variant: Some("high".into()),
        }),
        permissions: vec![FileRule {
            action: "edit".into(),
            resource: "*".into(),
            effect: RuleEffect::Deny,
        }],
        ..file("reviewer")
    };
    let registry = AgentRegistry::resolve([reviewer]);
    let agent = registry.get("reviewer").expect("reviewer");
    assert_eq!(agent.mode, AgentMode::Primary);
    assert_eq!(agent.builtin, None);
    assert_eq!(agent.steps, Some(3));
    assert_eq!(agent.system.as_deref(), Some("You review code."));
    let rules = agent.rules(&[]);
    assert_eq!(rules[..default_rules().len()], default_rules()[..]);
    assert_eq!(rules.len(), default_rules().len() + 1);
    assert_eq!(
        ids(registry.selectable(None)),
        ["build", "plan", "reviewer"]
    );
    assert!(registry.subagent("reviewer").is_err(), "primary-only");
    let summary = agent.summary();
    assert_eq!(summary.model.as_deref(), Some("anthropic/claude#high"));
    assert_eq!(summary.description, "Reviews changes");

    // Its own deny rule beats the mode for edits.
    let set = PermissionSet {
        rules,
        approvals: Vec::new(),
    };
    let context = CheckContext {
        mode: PermissionMode::Bypass,
        sandboxed: true,
        os: HostOs::Linux,
    };
    assert_eq!(
        decide(
            &set,
            &ToolAction::Edit(ProjectPath::Inside("src/lib.rs".into())),
            context
        ),
        Decision::Deny(DenyReason::Rule)
    );
}

#[test]
fn subagents_hidden_agents_and_the_helper_list() {
    let docs = AgentOverride {
        mode: Some(AgentMode::Subagent),
        description: Some("Writes docs".into()),
        ..file("docs")
    };
    let secret = AgentOverride {
        mode: Some(AgentMode::All),
        hidden: Some(true),
        ..file("secret")
    };
    let registry = AgentRegistry::resolve([docs, secret]);
    assert_eq!(ids(registry.subagents()), ["docs", "explore", "general"]);
    // Hidden agents can still be called by id, as in `OpenCode`.
    assert!(registry.subagent("secret").is_ok());
    assert!(
        registry
            .subagent("wizard")
            .is_err_and(|error| error.contains("docs") && error.contains("explore"))
    );
    assert!(registry.subagent("build").is_err());
    let text = registry.extra_subagents(|_| true).expect("listed");
    assert!(text.contains("\n- docs: Writes docs"));
    assert!(!text.contains("explore") && !text.contains("secret"));
    assert_eq!(registry.extra_subagents(|id| id != "docs"), None);
    assert_eq!(ids(registry.selectable(None)), ["build", "plan"]);
}

#[test]
fn disabling_and_overriding_builtins() {
    let files = [
        AgentOverride {
            disabled: true,
            ..file("explore")
        },
        AgentOverride {
            steps: Some(9),
            hidden: Some(true),
            ..file("plan")
        },
    ];
    let registry = AgentRegistry::resolve(files);
    assert!(registry.get("explore").is_none());
    let plan = registry.get("plan").expect("plan");
    assert_eq!(plan.steps, Some(9));
    assert_eq!(plan.builtin, Some(CodeAgent::Plan));
    assert_eq!(ids(registry.selectable(None)), ["build"]);

    // A later file brings a disabled built-in back with its preset.
    let back = AgentRegistry::resolve([
        AgentOverride {
            disabled: true,
            ..file("explore")
        },
        AgentOverride {
            description: Some("Mine".into()),
            ..file("explore")
        },
    ]);
    let explore = back.get("explore").expect("back");
    assert_eq!(explore.builtin, Some(CodeAgent::Explore));
    assert_eq!(explore.mode, AgentMode::Subagent);
    assert_eq!(explore.description.as_deref(), Some("Mine"));
}

#[test]
fn the_session_agent_follows_plan_mode_the_pick_and_the_default() {
    let registry = AgentRegistry::resolve([
        file("reviewer"),
        AgentOverride {
            mode: Some(AgentMode::Subagent),
            ..file("docs")
        },
    ]);
    let pick = |mode, chosen, default| {
        registry
            .session_agent(mode, chosen, default)
            .map(|agent| agent.id.as_str())
    };
    assert_eq!(pick(PermissionMode::Manual, None, None), Some("build"));
    assert_eq!(
        pick(PermissionMode::Manual, Some("reviewer"), None),
        Some("reviewer")
    );
    assert_eq!(
        pick(PermissionMode::Plan, Some("reviewer"), None),
        Some("plan")
    );
    assert_eq!(
        pick(PermissionMode::Auto, None, Some("reviewer")),
        Some("reviewer")
    );
    // A subagent or an unknown pick falls back to the default.
    assert_eq!(
        pick(PermissionMode::Auto, Some("docs"), None),
        Some("build")
    );
    assert_eq!(
        pick(PermissionMode::Auto, Some("gone"), Some("plan")),
        Some("plan")
    );
    assert_eq!(
        ids(registry.selectable(Some("reviewer"))),
        ["reviewer", "build", "plan"]
    );

    let none = AgentRegistry::resolve([
        AgentOverride {
            disabled: true,
            ..file("build")
        },
        AgentOverride {
            disabled: true,
            ..file("plan")
        },
    ]);
    assert_eq!(none.session_agent(PermissionMode::Manual, None, None), None);
}

#[test]
fn ids_and_model_text() {
    assert!(valid_agent_id("review/strict"));
    assert!(valid_agent_id("docs-writer_2"));
    assert!(!valid_agent_id(""));
    assert!(!valid_agent_id("two words"));
    assert!(!valid_agent_id(&"a".repeat(81)));
    let model = ModelChoice {
        provider: "openai".into(),
        model: "gpt".into(),
        variant: None,
    };
    assert_eq!(model_text(&model), "openai/gpt");
    assert!(MAX_STEPS_PROMPT.starts_with("CRITICAL - MAXIMUM STEPS REACHED"));
}
