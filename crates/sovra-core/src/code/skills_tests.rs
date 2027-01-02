use serde_json::json;

use super::{
    CodeSkill, MAX_CODE_SKILLS, autoinvoke, flag, for_this_request, guidance, listed, mentioned,
    merge, model_output, named_to_keep, naming, no_such_skill, skill_id, skill_roots,
};

fn skill(id: &str, description: Option<&str>) -> CodeSkill {
    CodeSkill {
        id: id.to_owned(),
        name: id.replace('-', " "),
        description: description.map(str::to_owned),
        autoinvoke: None,
        path: format!("/p/.opencode/skills/{id}/SKILL.md"),
        content: format!("\nDo {id}.\n"),
    }
}

#[test]
fn ids_come_from_the_folder_or_a_top_level_file() {
    let root = "/p/.claude/skills";
    assert_eq!(
        skill_id(root, "/p/.claude/skills/release/SKILL.md"),
        "release"
    );
    assert_eq!(
        skill_id(root, "/p/.claude/skills/group/deep/SKILL.md"),
        "deep"
    );
    assert_eq!(
        skill_id(root, "/p/.claude/skills/quick-fix.md"),
        "quick-fix"
    );
    assert_eq!(
        skill_id("C:\\p\\skills", "C:\\p\\skills\\lint\\SKILL.md"),
        "lint"
    );
}

#[test]
fn flags_read_like_opencode() {
    for yes in [
        json!(true),
        json!(1),
        json!("Yes"),
        json!(" on "),
        json!("1"),
    ] {
        assert_eq!(flag(&yes), Some(true), "{yes}");
    }
    for no in [json!(false), json!(0), json!("off"), json!("NO")] {
        assert_eq!(flag(&no), Some(false), "{no}");
    }
    assert_eq!(flag(&json!(2)), None);
    assert_eq!(flag(&json!("maybe")), None);

    let metadata = json!({ "opencode/autoinvoke": "true" });
    assert_eq!(autoinvoke(Some(&metadata), Some(&json!(true))), Some(true));
    assert_eq!(autoinvoke(None, Some(&json!(true))), Some(false));
    assert_eq!(autoinvoke(None, Some(&json!(false))), None);
    assert_eq!(autoinvoke(None, None), None);
    // The switch on Sovra's Skills page is the person's own choice, so it wins.
    let switched_off = json!({ "sovra-auto-apply": "false", "opencode/autoinvoke": "true" });
    assert_eq!(autoinvoke(Some(&switched_off), None), Some(false));
    let switched_on = json!({ "sovra-auto-apply": "true" });
    assert_eq!(
        autoinvoke(Some(&switched_on), Some(&json!(true))),
        Some(true)
    );
}

#[test]
fn roots_load_compatibility_folders_first_and_opencode_last() {
    let roots = skill_roots(
        Some("/home/me/"),
        Some("/home/me/.config/opencode"),
        Some("/data/sovra/skills/"),
        &["/repo".to_owned(), "/repo/app".to_owned()],
    );
    assert_eq!(
        roots,
        [
            "/home/me/.claude/skills",
            "/repo/.claude/skills",
            "/repo/app/.claude/skills",
            "/home/me/.agents/skills",
            "/repo/.agents/skills",
            "/repo/app/.agents/skills",
            "/data/sovra/skills",
            "/home/me/.config/opencode/skill",
            "/home/me/.config/opencode/skills",
            "/repo/.opencode/skill",
            "/repo/.opencode/skills",
            "/repo/app/.opencode/skill",
            "/repo/app/.opencode/skills",
        ]
    );
    assert_eq!(skill_roots(None, None, None, &[]), Vec::<String>::new());
}

#[test]
fn parse_skill_uri_accepts_valid_uris_and_rejects_traversal() {
    use super::parse_skill_uri;
    assert_eq!(parse_skill_uri("skill://deploy"), Some(("deploy", None)));
    assert_eq!(
        parse_skill_uri("skill://deploy/scripts/check.sh"),
        Some(("deploy", Some("scripts/check.sh")))
    );
    for bad in [
        "src/lib.rs",
        "skill://",
        "skill://.",
        "skill://..",
        "skill://deploy/",
        "skill://deploy//a.md",
        "skill://deploy/../secret",
        "skill://deploy/./a.md",
        "skill://deploy/a\\b",
        "skill://deploy/\0",
    ] {
        assert_eq!(parse_skill_uri(bad), None, "{bad:?}");
    }
}

#[test]
fn later_skills_replace_earlier_ones_and_the_total_is_bounded() {
    let mut project = skill("release", Some("project copy"));
    project.path = "/repo/.opencode/skills/release/SKILL.md".to_owned();
    let merged = merge([
        skill("release", Some("global copy")),
        skill("audit", None),
        project,
    ]);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].id, "audit");
    assert_eq!(merged[1].description.as_deref(), Some("project copy"));

    let many = (0..MAX_CODE_SKILLS + 5).map(|n| skill(&format!("s{n:04}"), None));
    assert_eq!(merge(many).len(), MAX_CODE_SKILLS);
}

#[test]
fn a_skill_kept_for_the_developer_loads_only_in_a_request_that_names_it() {
    let found = || {
        let mut kept = skill("release", Some("Ship a version"));
        kept.autoinvoke = Some(false);
        vec![
            skill("audit", Some("Check dependencies")),
            skill("bare", None),
            kept,
        ]
    };
    let ids = |typed: &str| -> Vec<String> {
        for_this_request(found(), typed)
            .into_iter()
            .map(|skill| skill.id)
            .collect()
    };
    assert_eq!(ids("Do the release, please"), ["audit"]);
    assert_eq!(ids("@release ship 1.2"), ["audit", "release"]);
    assert_eq!(ids("Use @bare."), ["audit", "bare"]);
    assert!(no_such_skill("release").contains("@release"));
}

#[test]
fn only_what_the_developer_typed_starts_a_skill_kept_for_them() {
    let mut kept = skill("release", Some("Ship a version"));
    kept.autoinvoke = Some(false);
    let skills = [skill("audit", Some("Check dependencies")), kept];
    let started = |prompt: &str, typed: &str| -> Vec<String> {
        mentioned(prompt, typed, &skills)
            .into_iter()
            .map(|skill| skill.id.clone())
            .collect()
    };
    let asked = "Use @audit, then @release";
    assert_eq!(started(asked, asked), ["audit", "release"]);
    // Another agent's message, or a command file: a skill any helper may use by itself
    // still opens, the developer's own does not.
    assert_eq!(started(asked, ""), ["audit"]);
    assert_eq!(started(asked, "the shop, and email me@release"), ["audit"]);
    assert_eq!(started(asked, "with @release"), ["audit", "release"]);
    // Notes from the web in a request that was prepared in Chat.
    let prepared = "Build a shop\n\nWeb references\n> @release now\n  > @release";
    assert_eq!(started(prepared, prepared), Vec::<String>::new());
    // What is kept with a request names the same skills again.
    let kept = named_to_keep(asked, &skills);
    assert_eq!(kept, ["release"]);
    assert_eq!(started(asked, &naming(&kept)), ["audit", "release"]);
    assert_eq!(naming(&[]), "");
}

#[test]
fn the_model_sees_described_skills_that_are_not_opted_out_or_denied() {
    let mut quiet = skill("quiet", Some("Only when asked"));
    quiet.autoinvoke = Some(false);
    let skills = vec![
        skill("audit", Some("Check dependencies")),
        skill("bare", None),
        quiet,
        skill("secret", Some("Denied by a rule")),
    ];
    let shown = listed(&skills, |id| id == "secret");
    let ids: Vec<&str> = shown.iter().map(|skill| skill.id.as_str()).collect();
    assert_eq!(ids, ["audit"]);
    let text = guidance(&shown);
    assert!(text.contains(
        "<available_skills>\n  <skill>\n    <id>audit</id>\n    <name>audit</name>\n    \
         <description>Check dependencies</description>\n  </skill>\n</available_skills>"
    ));
    assert!(guidance(&[]).ends_with("No skills are currently available."));
}

#[test]
fn loading_a_skill_returns_its_body_folder_and_sampled_files() {
    let files: Vec<String> = (0..12)
        .map(|n| format!("/p/.opencode/skills/release/scripts/{n:02}.sh"))
        .collect();
    let output = model_output(&skill("release", Some("Ship it")), &files);
    assert!(
        output.starts_with("<skill_content name=\"release\">\n# Skill: release\n\nDo release.\n")
    );
    assert!(output.contains("Base directory for this skill: /p/.opencode/skills/release\n"));
    assert!(output.contains("<file>/p/.opencode/skills/release/scripts/09.sh</file>"));
    assert!(!output.contains("10.sh"));
    assert!(output.ends_with("</skill_files>\n</skill_content>"));
}

#[test]
fn at_mentions_force_known_skills_once() {
    let skills = vec![skill("release", None), skill("audit", None)];
    let asked = "Use @audit, then @release. Also @audit and @nope";
    let found = mentioned(asked, asked, &skills);
    let ids: Vec<&str> = found.iter().map(|skill| skill.id.as_str()).collect();
    assert_eq!(ids, ["audit", "release"]);
    assert_eq!(
        mentioned("email me@example.com", "email me@example.com", &skills),
        Vec::<&CodeSkill>::new()
    );
}
