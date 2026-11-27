use super::{
    CodeToolOutcome, CodeToolRequest, EditError, TodoItem, TodoStatus, apply_edit, glob_patterns,
    number_lines, readable, validate_todos,
};
use crate::code::{
    CheckContext, PathPattern, PermissionMode, PermissionRule, ProjectPath, RuleEffect, RuleTarget,
    ToolAction,
};
use crate::terminal::HostOs;

const ROOT: &str = "/work/app";

fn context() -> CheckContext {
    CheckContext {
        mode: PermissionMode::Manual,
        sandboxed: false,
        os: HostOs::Linux,
    }
}

fn read(path: &str) -> CodeToolRequest {
    CodeToolRequest::Read {
        path: path.to_owned(),
        offset: 1,
        limit: 10,
    }
}

#[test]
fn requests_map_onto_the_permission_check() {
    assert_eq!(
        read("src/lib.rs").action(ROOT),
        Some(ToolAction::Read(ProjectPath::Inside(
            "src/lib.rs".to_owned()
        )))
    );
    assert_eq!(
        read("../secrets").action(ROOT),
        Some(ToolAction::Read(ProjectPath::Outside(
            "/work/secrets".to_owned()
        )))
    );
    let write = CodeToolRequest::Write {
        path: "/work/app/a.txt".to_owned(),
        content: String::new(),
    };
    assert_eq!(
        write.action(ROOT),
        Some(ToolAction::Edit(ProjectPath::Inside("a.txt".to_owned())))
    );
    let todo = CodeToolRequest::Todo { items: Vec::new() };
    assert_eq!(todo.action(ROOT), None);
    let glob = CodeToolRequest::Glob {
        pattern: "**/*.rs".to_owned(),
    };
    assert_eq!(
        glob.action(ROOT),
        Some(ToolAction::Read(ProjectPath::Inside(String::new())))
    );
}

#[test]
fn searches_hide_files_a_rule_hides() {
    let rules = [PermissionRule {
        effect: RuleEffect::Deny,
        target: RuleTarget::Read(PathPattern::new(".env").expect("pattern")),
    }];
    assert!(!readable(&rules, context(), ".env"));
    assert!(readable(&rules, context(), "src/main.rs"));
    let ask = [PermissionRule {
        effect: RuleEffect::Ask,
        target: RuleTarget::Read(PathPattern::new("private/**").expect("pattern")),
    }];
    assert!(!readable(&ask, context(), "private/notes.md"));
}

#[test]
fn declines_and_refusals_tell_the_model_not_to_retry() {
    let declined = CodeToolOutcome::Declined.report_for_model();
    assert_eq!(declined["status"], "declined");
    assert!(
        declined["message"]
            .as_str()
            .is_some_and(|m| m.contains("Don't retry"))
    );
    let refused = CodeToolOutcome::Refused("Plan mode doesn't edit.".to_owned()).report_for_model();
    assert_eq!(refused["status"], "refused");
    let done = CodeToolOutcome::Done("hi".to_owned()).report_for_model();
    assert_eq!(done["output"], "hi");
}

#[test]
fn an_edit_must_match_exactly_once() {
    let text = "fn a() {}\nfn b() {}\n";
    assert_eq!(
        apply_edit(text, "fn b() {}", "fn c() {}", false),
        Ok("fn a() {}\nfn c() {}\n".to_owned())
    );
    assert_eq!(
        apply_edit(text, "fn", "pub fn", false),
        Err(EditError::Ambiguous(2))
    );
    assert_eq!(
        apply_edit(text, "fn", "pub fn", true),
        Ok("pub fn a() {}\npub fn b() {}\n".to_owned())
    );
    assert_eq!(
        apply_edit(text, "fn z", "x", false),
        Err(EditError::NotFound)
    );
    assert_eq!(apply_edit(text, "", "x", false), Err(EditError::EmptyOld));
    assert_eq!(apply_edit(text, "a", "a", false), Err(EditError::NoChange));
}

#[test]
fn an_edit_tolerates_different_indentation() {
    let text = "impl A {\n    fn go(&self) {\n        run();\n    }\n}\n";
    let old = "fn go(&self) {\n  run();\n}";
    let new = "    fn go(&self) {\n        walk();\n    }";
    assert_eq!(
        apply_edit(text, old, new, false),
        Ok("impl A {\n    fn go(&self) {\n        walk();\n    }\n}\n".to_owned())
    );
}

#[test]
fn an_edit_keeps_windows_line_endings() {
    let text = "one\r\ntwo\r\nthree\r\n";
    assert_eq!(
        apply_edit(text, "two\nthree", "2\n3", false),
        Ok("one\r\n2\r\n3\r\n".to_owned())
    );
}

#[test]
fn globs_expand_braces_and_match_at_any_depth() {
    let patterns = glob_patterns("*.{ts,tsx}").expect("valid");
    let strings: Vec<&str> = patterns.iter().map(PathPattern::as_str).collect();
    assert_eq!(strings, ["**/*.ts", "**/*.tsx"]);
    assert!(patterns.iter().any(|p| p.matches("src/ui/App.tsx")));
    let anchored = glob_patterns("./src/*.rs").expect("valid");
    assert!(anchored[0].matches("src/lib.rs"));
    assert!(!anchored[0].matches("src/code/mod.rs"));
    assert!(glob_patterns("../*.rs").is_err());
    assert!(glob_patterns("src/{a,b").is_err());
    assert!(glob_patterns("  ").is_err());
}

#[test]
fn reads_number_lines_and_point_at_the_rest() {
    let text = "a\nb\nc\nd\n";
    assert_eq!(
        number_lines(text, 2, 2),
        "2\tb\n3\tc\n(lines 2–3 of 4; read again with offset 4 for more)"
    );
    assert_eq!(number_lines(text, 1, 10), "1\ta\n2\tb\n3\tc\n4\td\n");
    assert!(number_lines(text, 9, 1).contains("past the end"));
    assert_eq!(number_lines("", 1, 1), "(empty file)");
    let long = "x".repeat(super::MAX_LINE_CHARS + 5);
    assert!(number_lines(&long, 1, 1).ends_with("…\n"));
}

#[test]
fn todo_lists_are_bounded_with_one_item_in_progress() {
    let item = |status| TodoItem {
        content: "Write the parser".to_owned(),
        status,
    };
    assert!(validate_todos(&[item(TodoStatus::InProgress), item(TodoStatus::Pending)]).is_ok());
    assert!(validate_todos(&[item(TodoStatus::InProgress), item(TodoStatus::InProgress)]).is_err());
    let blank = TodoItem {
        content: " ".to_owned(),
        status: TodoStatus::Pending,
    };
    assert!(validate_todos(&[blank]).is_err());
    let many = vec![item(TodoStatus::Pending); super::MAX_TODOS + 1];
    assert!(validate_todos(&many).is_err());
}
