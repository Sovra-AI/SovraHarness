use std::fs;
use std::path::Path;

use sovra_core::code::skills::{MAX_CODE_SKILL_BYTES, SkillFiles, merge};

use super::LocalSkillFiles;

fn write(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("folders");
    fs::write(path, content).expect("write");
}

fn root_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn finds_skill_folders_and_top_level_files_and_skips_hidden_or_ignored() {
    let dir = tempfile::tempdir().expect("temp");
    let root = dir.path().join("skills");
    write(
        &root,
        "release/SKILL.md",
        "---\nname: Release\ndescription: Ship a version\n---\nBump, tag, push.\n",
    );
    write(&root, "release/scripts/tag.sh", "git tag");
    write(
        &root,
        "group/audit/SKILL.md",
        "---\ndescription: Check deps\n---\nRun cargo deny.\n",
    );
    write(
        &root,
        "quick-fix.md",
        "---\ndescription: Small fixes\n---\nKeep it small.\n",
    );
    write(&root, "group/notes.md", "not a skill: below the top level");
    write(
        &root,
        ".hidden/SKILL.md",
        "---\ndescription: hidden\n---\nx",
    );
    write(
        &root,
        "node_modules/pkg/SKILL.md",
        "---\ndescription: vendored\n---\nx",
    );
    write(
        &root,
        "a/b/c/d/e/f/g/SKILL.md",
        "---\ndescription: too deep\n---\nx",
    );

    let skills = merge(LocalSkillFiles.discover(&[root_string(&root)]));
    let ids: Vec<&str> = skills.iter().map(|skill| skill.id.as_str()).collect();
    assert_eq!(ids, ["audit", "quick-fix", "release"]);
    let release = &skills[2];
    assert_eq!(release.name, "Release");
    assert_eq!(release.description.as_deref(), Some("Ship a version"));
    assert_eq!(release.content.trim(), "Bump, tag, push.");
    assert_eq!(skills[0].name, "audit");

    let files = LocalSkillFiles.sample_files(release);
    assert_eq!(files.len(), 1);
    assert!(files[0].ends_with("release/scripts/tag.sh"));
    assert_eq!(
        LocalSkillFiles.sample_files(&skills[1]),
        Vec::<String>::new()
    );
}

#[test]
fn later_roots_override_and_missing_roots_are_skipped() {
    let dir = tempfile::tempdir().expect("temp");
    let global = dir.path().join("home/.claude/skills");
    let project = dir.path().join("repo/.opencode/skills");
    write(&global, "lint/SKILL.md", "---\ndescription: global\n---\nG");
    write(
        &project,
        "lint/SKILL.md",
        "---\ndescription: project\n---\nP",
    );
    let roots = [
        root_string(&global),
        root_string(&dir.path().join("missing")),
        root_string(&project),
    ];
    let skills = merge(LocalSkillFiles.discover(&roots));
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].description.as_deref(), Some("project"));
}

#[test]
fn a_skill_switched_off_on_the_skills_page_is_not_offered() {
    let dir = tempfile::tempdir().expect("temp");
    let other_app = dir.path().join("home/.claude/skills");
    let library = dir.path().join("data/skills");
    let project = dir.path().join("repo/.opencode/skills");
    let saved = |enabled: bool| {
        format!("---\ndescription: Saved\nmetadata:\n  sovra-enabled: \"{enabled}\"\n---\nS")
    };
    write(
        &other_app,
        "lint/SKILL.md",
        "---\ndescription: Other\n---\nO",
    );
    write(&library, "lint/SKILL.md", &saved(false));
    write(&library, "notes/SKILL.md", &saved(true));
    let found = |roots: &[&Path]| -> Vec<(String, Option<String>)> {
        let roots: Vec<String> = roots.iter().map(|root| root_string(root)).collect();
        merge(LocalSkillFiles.discover(&roots))
            .into_iter()
            .map(|skill| (skill.id, skill.description))
            .collect()
    };
    let notes = ("notes".to_owned(), Some("Saved".to_owned()));
    // Nor does one of the same name take its place from another app's folder.
    assert_eq!(found(&[&library]), std::slice::from_ref(&notes));
    assert_eq!(found(&[&other_app, &library]), std::slice::from_ref(&notes));
    // The project's own skill is another one, which nobody switched off.
    write(&project, "lint/SKILL.md", "---\ndescription: Own\n---\nP");
    let own = ("lint".to_owned(), Some("Own".to_owned()));
    assert_eq!(found(&[&other_app, &library, &project]), [own, notes]);
}

#[test]
fn frontmatter_is_lenient_like_opencode() {
    let dir = tempfile::tempdir().expect("temp");
    let root = dir.path().join("skills");
    // Claude skills often have an unquoted colon, which isn't valid YAML.
    write(
        &root,
        "colon/SKILL.md",
        "---\nname: colon\ndescription: Use when: the build fails\ndisable-model-invocation: yes\n---\nBody",
    );
    write(&root, "plain/SKILL.md", "No frontmatter at all.\n");
    write(
        &root,
        "meta/SKILL.md",
        "---\ndescription: Listed\nmetadata:\n  opencode/autoinvoke: \"false\"\nunknown-key: [1, 2]\n---\nBody",
    );
    write(&root, "big/SKILL.md", &"x".repeat(MAX_CODE_SKILL_BYTES + 1));

    let skills = merge(LocalSkillFiles.discover(&[root_string(&root)]));
    let ids: Vec<&str> = skills.iter().map(|skill| skill.id.as_str()).collect();
    assert_eq!(ids, ["colon", "meta", "plain"]);
    let colon = &skills[0];
    assert_eq!(
        colon.description.as_deref(),
        Some("Use when: the build fails")
    );
    assert_eq!(colon.autoinvoke, Some(false));
    assert_eq!(skills[1].autoinvoke, Some(false));
    let plain = &skills[2];
    assert_eq!(plain.description, None);
    assert_eq!(plain.content, "No frontmatter at all.\n");
}

#[cfg(unix)]
#[test]
fn linked_skill_folders_are_followed() {
    let dir = tempfile::tempdir().expect("temp");
    let shared = dir.path().join("shared/deploy");
    write(&shared, "SKILL.md", "---\ndescription: Deploy\n---\nGo");
    let root = dir.path().join("skills");
    fs::create_dir_all(&root).expect("root");
    std::os::unix::fs::symlink(&shared, root.join("deploy")).expect("link");
    let skills = LocalSkillFiles.discover(&[root_string(&root)]);
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].id, "deploy");
}
