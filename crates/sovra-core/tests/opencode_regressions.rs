//! Behavioral regressions discovered by the local `OpenCode` comparison.

use sovra_core::{
    code::{
        CheckContext, CodeToolRequest, Decision, DenyReason, PermissionMode, PermissionSet,
        Placeholder, ProjectPath, ToolAction, decide, fill, parse_config, placeholders,
    },
    terminal::HostOs,
};

fn context() -> CheckContext {
    CheckContext {
        mode: PermissionMode::AcceptEdits,
        sandboxed: false,
        os: HostOs::Linux,
    }
}

fn policy(action: &str, resource: &str) -> PermissionSet {
    let config = parse_config(
        &serde_json::json!({"permissions": [
            {"action": action, "resource": resource, "effect": "deny"}
        ]})
        .to_string(),
    )
    .expect("valid config");
    assert!(config.unsupported.is_empty(), "action must be supported");
    PermissionSet {
        rules: config.permissions,
        approvals: Vec::new(),
    }
}

#[test]
fn denied_command_is_not_downgraded_to_an_outside_folder_prompt() {
    let action = ToolAction::Command {
        command: "git push".into(),
        directories: vec![ProjectPath::Outside("/another/project".into())],
        reads: Vec::new(),
    };
    assert_eq!(
        decide(&policy("shell", "git push *"), &action, context()),
        Decision::Deny(DenyReason::Rule)
    );
}

#[test]
fn every_directory_is_checked_even_when_the_first_needs_approval() {
    let action = ToolAction::Command {
        command: "pwd".into(),
        directories: vec![
            ProjectPath::Outside("/another/project".into()),
            ProjectPath::Outside("/private/key".into()),
        ],
        reads: Vec::new(),
    };
    assert_eq!(
        decide(
            &policy("external_directory", "/private/*"),
            &action,
            context()
        ),
        Decision::Deny(DenyReason::Rule)
    );
}

#[test]
fn file_permission_wildcards_cross_folder_separators() {
    let action = ToolAction::Read(ProjectPath::Inside("secrets/nested/key".into()));
    assert_eq!(
        decide(&policy("read", "secrets/*"), &action, context()),
        Decision::Deny(DenyReason::Rule)
    );
}

#[test]
fn search_and_todo_requests_use_their_action_rules() {
    for (name, request) in [
        (
            "glob",
            CodeToolRequest::Glob {
                hidden: false,
                path: String::new(),
                pattern: "**/*.rs".into(),
                limit: 20,
            },
        ),
        (
            "grep",
            CodeToolRequest::Grep {
                case_sensitive: true,
                literal: false,
                pattern: "secret".into(),
                path: "src".into(),
                include: None,
                limit: 20,
            },
        ),
        ("todowrite", CodeToolRequest::Todo { items: Vec::new() }),
    ] {
        let action = request
            .action("/project")
            .expect("tool needs a permission action");
        assert_eq!(
            decide(&policy(name, "*"), &action, context()),
            Decision::Deny(DenyReason::Rule),
            "{name}"
        );
    }
}

#[test]
fn mixed_placeholders_are_discovered_in_source_order() {
    assert_eq!(
        placeholders(r#"{"instructions":["{file:rules.md}"],"model":"{env:MODEL}"}"#),
        [
            Placeholder::File("rules.md".into()),
            Placeholder::Env("MODEL".into())
        ]
    );
}

#[test]
fn placeholder_values_cannot_break_or_inject_json() {
    let value = "model\\path\n\"quoted\"\t\r";
    let text = fill(
        r#"{"model":"prefix {env:MODEL} suffix"}"#,
        &Placeholder::Env("MODEL".into()),
        Some(value),
    );
    assert_eq!(
        parse_config(&text).expect("escaped JSON").model.as_deref(),
        Some(format!("prefix {value} suffix").as_str())
    );
}

#[test]
fn search_actions_also_keep_the_folder_permission() {
    let request = CodeToolRequest::Grep {
        case_sensitive: true,
        literal: false,
        pattern: "needle".into(),
        path: "/outside".into(),
        include: None,
        limit: 10,
    };
    let actions = request.actions("/project");
    assert_eq!(actions.len(), 2);
    assert!(
        matches!(&actions[1], ToolAction::Read(ProjectPath::Outside(path)) if path == "/outside")
    );
}

#[test]
fn imported_file_rules_follow_host_case_and_separator_semantics() {
    let rules = policy("read", "secrets/*");
    let action = ToolAction::Read(ProjectPath::Inside("SECRETS\\nested\\key".into()));
    for os in [HostOs::Windows, HostOs::MacOs] {
        assert_eq!(
            decide(&rules, &action, CheckContext { os, ..context() }),
            Decision::Deny(DenyReason::Rule)
        );
    }
    assert_eq!(decide(&rules, &action, context()), Decision::Allow);
}

#[test]
fn explicit_line_ending_edits_change_only_the_matched_text() {
    use sovra_core::code::apply_edit;
    assert_eq!(
        apply_edit("a\r\nb\r\n", "a\r\nb\r\n", "a\nb\n", false).unwrap(),
        "a\nb\n"
    );
    assert_eq!(
        apply_edit("a\nb\n", "a\nb\n", "a\r\nb\r\n", false).unwrap(),
        "a\r\nb\r\n"
    );
    assert_eq!(
        apply_edit("a\r\nb\r\n", "a\r\n", "a\n", false).unwrap(),
        "a\nb\r\n"
    );
}
