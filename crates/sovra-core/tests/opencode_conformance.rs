//! The same cases are executed by `bun tests/opencode-reference.ts ../opencode`
//! against the pinned upstream source. These tests need neither Bun nor network.

use serde::Deserialize;
use serde_json::Value;
use sovra_core::{
    code::{
        CheckContext, Decision, PermissionMode, PermissionSet, ProjectPath, ToolAction, decide,
        parse_config,
    },
    terminal::HostOs,
};

#[derive(Deserialize)]
struct Fixtures {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    os: String,
    action: String,
    resource: String,
    rules: Value,
    approvals: Value,
    expected: String,
}

#[test]
fn permissions_match_the_pinned_opencode_fixtures() {
    let fixtures: Fixtures =
        serde_json::from_str(include_str!("fixtures/opencode-permissions.json"))
            .expect("fixture JSON");
    for case in fixtures.cases {
        let parse = |rules| {
            parse_config(&serde_json::json!({"permissions":rules}).to_string())
                .expect("supported fixture config")
                .permissions
        };
        let rules = PermissionSet {
            rules: parse(case.rules),
            approvals: parse(case.approvals),
        };
        let os = match case.os.as_str() {
            "linux" => HostOs::Linux,
            "macos" => HostOs::MacOs,
            "windows" => HostOs::Windows,
            other => panic!("Unknown fixture OS {other}"),
        };
        let action = match case.action.as_str() {
            "read" => ToolAction::Read(ProjectPath::Inside(case.resource)),
            "edit" => ToolAction::Edit(ProjectPath::Inside(case.resource)),
            "shell" => ToolAction::Command {
                command: case.resource,
                directories: Vec::new(),
                reads: Vec::new(),
            },
            _ => ToolAction::Tool {
                action: case.action,
                resource: case.resource,
                read_only: true,
            },
        };
        let result = decide(
            &rules,
            &action,
            CheckContext {
                mode: PermissionMode::Manual,
                sandboxed: false,
                os,
            },
        );
        let actual = match result {
            Decision::Allow => "allow",
            Decision::Ask(_) => "ask",
            Decision::Deny(_) => "deny",
        };
        assert_eq!(actual, case.expected, "{}", case.name);
    }
}
