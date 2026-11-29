use std::fs;
use std::path::Path;

use sovra_core::code::RuleEffect;
use sovra_core::code::agent_files::{AgentFiles, Front, parse_all};

use super::LocalAgentFiles;

fn write(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("folders");
    fs::write(path, content).expect("write");
}

#[test]
fn finds_agents_recursively_and_modes_at_the_top_level_only() {
    let dir = tempfile::tempdir().expect("temp");
    let config = dir.path().join(".opencode");
    write(
        &config,
        "agents/review.md",
        "---\ndescription: Reviews\n---\nReview it.\n",
    );
    write(&config, "agent/team/strict.md", "Be strict.\n");
    write(
        &config,
        "modes/focus.md",
        "---\ndescription: Focus\n---\nFocus.\n",
    );
    write(&config, "modes/deep/ignored.md", "x");
    write(&config, "agents/node_modules/pkg.md", "x");
    write(&config, "agents/notes.txt", "x");

    let found = LocalAgentFiles.read(&[config.to_string_lossy().into_owned()]);
    let (agents, skipped) = parse_all(&found);
    assert_eq!(skipped, Vec::<(String, String)>::new());
    let ids: Vec<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
    assert_eq!(ids, ["team/strict", "review", "focus"]);
    assert_eq!(agents[0].system.as_deref(), Some("Be strict."));
    assert_eq!(agents[0].description, None);
    assert_eq!(
        agents[2].mode,
        Some(sovra_core::code::agent_files::AgentMode::Primary)
    );
}

#[test]
fn frontmatter_keeps_the_authors_key_order() {
    let dir = tempfile::tempdir().expect("temp");
    let config = dir.path().join("opencode");
    write(
        &config,
        "agent/docs.md",
        "---\nprompt: Write docs\npermission:\n  bash:\n    \"zz *\": deny\n    \"aa *\": ask\n    \"*\": allow\n---\n",
    );
    let found = LocalAgentFiles.read(&[config.to_string_lossy().into_owned()]);
    let Some(Front::Map(permission)) = found.files[0]
        .front
        .iter()
        .find(|(key, _)| key == "permission")
        .map(|(_, value)| value.clone())
    else {
        panic!("{found:?}");
    };
    let Front::Map(bash) = &permission[0].1 else {
        panic!("{permission:?}");
    };
    let order: Vec<&str> = bash.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(order, ["zz *", "aa *", "*"]);
    let (agents, _) = parse_all(&found);
    let effects: Vec<(&str, RuleEffect)> = agents[0]
        .permissions
        .iter()
        .map(|rule| (rule.resource.as_str(), rule.effect))
        .collect();
    assert_eq!(
        effects,
        [
            ("zz *", RuleEffect::Deny),
            ("aa *", RuleEffect::Ask),
            ("*", RuleEffect::Allow)
        ]
    );
}

#[test]
fn unquoted_colons_are_retried_and_broken_files_are_reported() {
    let dir = tempfile::tempdir().expect("temp");
    let config = dir.path().join("opencode");
    write(
        &config,
        "agents/fixer.md",
        "---\ndescription: Use when: the build fails\nmode: subagent\n---\nFix the build.\n",
    );
    write(
        &config,
        "agents/open.md",
        "---\ndescription: never closed\n",
    );
    write(&config, "agents/wrong.md", "---\nmode: boss\n---\nx");
    let found = LocalAgentFiles.read(&[config.to_string_lossy().into_owned()]);
    let (agents, skipped) = parse_all(&found);
    let ids: Vec<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
    assert_eq!(ids, ["fixer"]);
    assert_eq!(
        agents[0].description.as_deref(),
        Some("Use when: the build fails")
    );
    let reasons: Vec<&str> = skipped.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(reasons.len(), 2, "{skipped:?}");
    assert!(
        skipped
            .iter()
            .any(|(path, reason)| path.ends_with("open.md") && reason.contains("closing"))
    );
    assert!(
        skipped
            .iter()
            .any(|(path, reason)| path.ends_with("wrong.md") && reason.contains("mode"))
    );
}

#[test]
fn missing_folders_are_empty() {
    let found = LocalAgentFiles.read(&["/definitely/not/here".to_owned()]);
    assert_eq!(found.files.len(), 0);
    assert_eq!(found.skipped.len(), 0);
}
