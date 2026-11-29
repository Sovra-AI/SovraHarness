use super::{
    AgentFile, AgentMode, AgentOverride, FileRule, Front, ModelChoice, agent_folders, agent_id,
    apply, default_agent, normalize_action, parse_agent_file, selectable,
};
use crate::code::RuleEffect;

fn text(value: &str) -> Front {
    Front::Text(value.to_owned())
}

fn map(entries: &[(&str, Front)]) -> Front {
    Front::Map(
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
    )
}

fn file(path: &str, front: &[(&str, Front)], body: &str) -> AgentFile {
    let Front::Map(front) = map(front) else {
        unreachable!("map builds a map")
    };
    AgentFile {
        folder: "/repo/.opencode".to_owned(),
        path: format!("/repo/.opencode/{path}"),
        front,
        body: body.to_owned(),
    }
}

fn rule(action: &str, resource: &str, effect: RuleEffect) -> FileRule {
    FileRule {
        action: action.to_owned(),
        resource: resource.to_owned(),
        effect,
    }
}

#[test]
fn ids_come_from_the_path_and_modes_are_primary() {
    let folder = "/repo/.opencode";
    assert_eq!(
        agent_id(folder, "/repo/.opencode/agents/review.md"),
        Some(("review".to_owned(), false))
    );
    assert_eq!(
        agent_id(folder, "/repo/.opencode/agent/team/strict.md"),
        Some(("team/strict".to_owned(), false))
    );
    assert_eq!(
        agent_id(folder, "/repo/.opencode/modes/focus.md"),
        Some(("focus".to_owned(), true))
    );
    assert_eq!(agent_id(folder, "/repo/.opencode/modes/deep/x.md"), None);
    assert_eq!(agent_id(folder, "/repo/.opencode/commands/x.md"), None);
    assert_eq!(agent_id(folder, "/repo/.opencode/agents/notes.txt"), None);
    assert_eq!(
        agent_folders(
            Some("/home/me/.config/opencode/"),
            &["/repo".to_owned(), "/repo/app".to_owned()]
        ),
        [
            "/home/me/.config/opencode",
            "/repo/.opencode",
            "/repo/app/.opencode"
        ]
    );
}

#[test]
fn native_files_set_fields_and_ordered_rules() {
    let parsed = parse_agent_file(&file(
        "agents/review.md",
        &[
            ("description", text("Reviews changes")),
            ("mode", text("subagent")),
            ("model", text("anthropic/claude-sonnet-5-5")),
            ("variant", text("high")),
            ("steps", Front::Number(12.0)),
            ("color", text("#12abEF")),
            (
                "permissions",
                Front::List(vec![
                    map(&[
                        ("action", text("edit")),
                        ("resource", text("*")),
                        ("effect", text("deny")),
                    ]),
                    map(&[
                        ("action", text("experimental_image_generate")),
                        ("resource", text("*")),
                        ("effect", text("ask")),
                    ]),
                ]),
            ),
        ],
        "\nYou review diffs.\n",
    ))
    .expect("parsed");
    assert_eq!(parsed.id, "review");
    assert_eq!(parsed.mode, Some(AgentMode::Subagent));
    assert_eq!(
        parsed.model,
        Some(ModelChoice {
            provider: "anthropic".to_owned(),
            model: "claude-sonnet-5-5".to_owned(),
            variant: Some("high".to_owned()),
        })
    );
    assert_eq!(parsed.steps, Some(12));
    assert_eq!(parsed.color.as_deref(), Some("#12abEF"));
    assert_eq!(parsed.system.as_deref(), Some("You review diffs."));
    assert_eq!(
        parsed.permissions,
        [
            rule("edit", "*", RuleEffect::Deny),
            rule("generate_image", "*", RuleEffect::Ask)
        ]
    );
}

#[test]
fn v1_files_migrate_tools_and_permission_maps_in_order() {
    let parsed = parse_agent_file(&file(
        "agent/docs.md",
        &[
            ("model", text("openai/gpt-6")),
            ("temperature", Front::Number(0.2)),
            ("maxSteps", Front::Number(5.0)),
            ("color", text("accent")),
            (
                "tools",
                map(&[("write", Front::Bool(false)), ("bash", Front::Bool(true))]),
            ),
            (
                "permission",
                map(&[
                    (
                        "bash",
                        map(&[("git push*", text("deny")), ("*", text("ask"))]),
                    ),
                    ("webfetch", text("allow")),
                ]),
            ),
        ],
        "Write the docs.",
    ))
    .expect("parsed");
    assert_eq!(parsed.steps, Some(5));
    assert_eq!(parsed.color.as_deref(), Some("#aaaaaa"));
    assert_eq!(parsed.system.as_deref(), Some("Write the docs."));
    // `bash` keeps its first position though `permission` replaced the `tools` value.
    assert_eq!(
        parsed.permissions,
        [
            rule("edit", "*", RuleEffect::Deny),
            rule("shell", "git push*", RuleEffect::Deny),
            rule("shell", "*", RuleEffect::Ask),
            rule("webfetch", "*", RuleEffect::Allow),
        ]
    );
    let blanket = parse_agent_file(&file(
        "agent/x.md",
        &[("prompt", text("p")), ("permission", text("ask"))],
        "",
    ))
    .expect("parsed");
    assert_eq!(blanket.permissions, [rule("*", "*", RuleEffect::Ask)]);
    assert_eq!(blanket.system.as_deref(), Some("p"));
}

#[test]
fn bad_frontmatter_skips_the_file() {
    for front in [
        vec![("mode", text("boss"))],
        vec![("model", text("no-slash"))],
        vec![("steps", Front::Number(0.0))],
        vec![(
            "permissions",
            Front::List(vec![map(&[("action", text("edit"))])]),
        )],
        vec![
            ("tools", map(&[("edit", text("maybe"))])),
            ("prompt", text("p")),
        ],
        vec![
            (
                "permission",
                map(&[("websearch", map(&[("*", text("ask"))]))]),
            ),
            ("prompt", text("p")),
        ],
    ] {
        assert!(
            parse_agent_file(&file("agents/bad.md", &front, "")).is_err(),
            "{front:?}"
        );
    }
    let bad_colour =
        parse_agent_file(&file("agents/c.md", &[("color", text("red"))], "")).expect("kept");
    assert_eq!(bad_colour.color, None);
}

#[test]
fn later_files_override_fields_append_rules_and_disable() {
    let mut agents = vec![AgentOverride {
        id: "build".to_owned(),
        description: Some("Builds things".to_owned()),
        system: Some("Built-in prompt".to_owned()),
        permissions: vec![rule("*", "*", RuleEffect::Allow)],
        ..AgentOverride::default()
    }];
    let files = [
        AgentOverride {
            id: "build".to_owned(),
            steps: Some(40),
            permissions: vec![rule("shell", "rm *", RuleEffect::Deny)],
            ..AgentOverride::default()
        },
        AgentOverride {
            id: "review".to_owned(),
            mode: Some(AgentMode::Subagent),
            ..AgentOverride::default()
        },
        AgentOverride {
            id: "plan".to_owned(),
            ..AgentOverride::default()
        },
        AgentOverride {
            id: "plan".to_owned(),
            disabled: true,
            ..AgentOverride::default()
        },
    ];
    apply(&mut agents, files);
    let ids: Vec<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
    assert_eq!(ids, ["build", "review"]);
    let build = &agents[0];
    assert_eq!(build.description.as_deref(), Some("Builds things"));
    assert_eq!(build.system.as_deref(), Some("Built-in prompt"));
    assert_eq!(build.steps, Some(40));
    assert_eq!(
        build.permissions,
        [
            rule("*", "*", RuleEffect::Allow),
            rule("shell", "rm *", RuleEffect::Deny)
        ]
    );
    assert!(!selectable(&agents[1]));
}

#[test]
fn the_default_agent_is_configured_then_build_then_the_first_selectable() {
    let agent = |id: &str, mode: Option<AgentMode>| AgentOverride {
        id: id.to_owned(),
        mode,
        ..AgentOverride::default()
    };
    let agents = vec![
        agent("explore", Some(AgentMode::Subagent)),
        agent("plan", Some(AgentMode::Primary)),
        agent("build", None),
    ];
    let id = |configured| default_agent(configured, &agents).map(|agent| agent.id.as_str());
    assert_eq!(id(Some("plan")), Some("plan"));
    assert_eq!(id(Some("explore")), Some("build"));
    assert_eq!(id(Some("missing")), Some("build"));
    assert_eq!(id(None), Some("build"));
    let without_build = &agents[..2];
    assert_eq!(
        default_agent(None, without_build).map(|agent| agent.id.as_str()),
        Some("plan")
    );
    assert_eq!(normalize_action("apply_patch"), "edit");
    assert_eq!(normalize_action("task"), "subagent");
}

#[test]
fn file_rules_become_session_rules_and_unknown_ones_are_dropped() {
    use crate::code::{PermissionRule, RuleTarget};
    let agent = AgentOverride {
        id: "build".to_owned(),
        permissions: vec![
            rule("webfetch", "https://docs.rs/*", RuleEffect::Allow),
            rule("shell", "*", RuleEffect::Ask),
            rule("teleport", "*", RuleEffect::Deny),
        ],
        ..AgentOverride::default()
    };
    assert_eq!(
        super::file_rules(&agent),
        [
            PermissionRule {
                effect: RuleEffect::Allow,
                target: RuleTarget::Tool {
                    action: "webfetch".to_owned(),
                    pattern: "https://docs.rs/*".to_owned(),
                },
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::AnyCommand,
            },
        ]
    );
    let layered = super::layered([
        agent.clone(),
        AgentOverride {
            steps: Some(3),
            ..agent
        },
    ]);
    assert_eq!(layered.len(), 1);
    assert_eq!(layered[0].permissions.len(), 6);
    assert_eq!(layered[0].steps, Some(3));
}
