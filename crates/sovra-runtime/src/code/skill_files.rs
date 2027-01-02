//! Finds a Code session's skill files before each turn, so a skill added or edited
//! between requests is picked up, as `OpenCode` watches its skill folders. The scan
//! runs on a blocking worker; the rules are in `sovra_core::code::skills`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sovra_core::code::skills::{self, CodeSkill, SkillFiles};

/// What a turn knows about skills.
#[derive(Debug, Default)]
pub(super) struct Found {
    pub(super) skills: Vec<CodeSkill>,
    /// `<skill_content>` blocks for skills the prompt names with `@id`.
    pub(super) mentioned: Vec<String>,
    /// The skills kept for the developer that they named, by id.
    pub(super) named: Vec<String>,
}

/// The folders outside the project that skills come from.
#[derive(Debug, Default)]
pub(super) struct Places {
    pub(super) home: Option<PathBuf>,
    /// The global `OpenCode` folder.
    pub(super) config: Option<PathBuf>,
    /// The skills installed on the Skills page.
    pub(super) library: Option<PathBuf>,
    /// The project's `skills` folders from `opencode.json`, as absolute paths.
    pub(super) extra: Vec<String>,
}

/// Skills under the home folder (`~/.claude`, `~/.agents`), the global `OpenCode`
/// folder and every folder from `root` (the git root) down to `folder`. `typed` is what
/// the developer typed of `prompt`.
pub(super) async fn discover(
    finder: Option<Arc<dyn SkillFiles>>,
    places: Places,
    root: PathBuf,
    folder: PathBuf,
    prompt: String,
    typed: String,
) -> Found {
    let Some(finder) = finder else {
        return Found::default();
    };
    let Places {
        home,
        config,
        library,
        extra,
    } = places;
    let scan = move || {
        let dirs = project_dirs(&root, &folder);
        let mut roots = skills::skill_roots(
            home.as_deref().and_then(Path::to_str),
            config.as_deref().and_then(Path::to_str),
            library.as_deref().and_then(Path::to_str),
            &dirs,
        );
        // The project's `skills` folders load last, so they win, as `OpenCode`'s do.
        for folder in extra {
            if !roots.contains(&folder) {
                roots.push(folder);
            }
        }
        let found = skills::merge(finder.discover(&roots));
        let mentioned = skills::mentioned(&prompt, &typed, &found)
            .into_iter()
            .map(|skill| skills::model_output(skill, &finder.sample_files(skill)))
            .collect();
        let named = skills::named_to_keep(&typed, &found);
        Found {
            skills: skills::for_this_request(found, &typed),
            mentioned,
            named,
        }
    };
    tokio::task::spawn_blocking(scan)
        .await
        .unwrap_or_else(|_| Found::default())
}

/// `root` and each folder below it down to `folder`, outermost first. A folder
/// outside `root` stands alone.
pub(super) fn project_dirs(root: &Path, folder: &Path) -> Vec<String> {
    let Ok(below) = folder.strip_prefix(root) else {
        return folder.to_str().map(str::to_owned).into_iter().collect();
    };
    let mut dirs = vec![root.to_path_buf()];
    let mut current = root.to_path_buf();
    for part in below.components() {
        current.push(part);
        dirs.push(current.clone());
    }
    dirs.iter()
        .filter_map(|dir| dir.to_str().map(str::to_owned))
        .collect()
}

/// The prompt the helper receives: the developer's words, then any skills they
/// named, as `OpenCode` adds them to the conversation.
pub(super) fn with_mentioned(prompt: &str, mentioned: &[String]) -> String {
    if mentioned.is_empty() {
        return prompt.to_owned();
    }
    let mut text = prompt.to_owned();
    for block in mentioned {
        text.push_str("\n\n");
        text.push_str(block);
    }
    text
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use std::sync::Arc;

    use sovra_core::code::skills::{CodeSkill, SkillFiles};

    use super::{Places, discover, project_dirs, with_mentioned};

    /// A Skills page library holding one skill with automatic use off.
    #[derive(Debug)]
    struct Library;

    impl SkillFiles for Library {
        fn discover(&self, roots: &[String]) -> Vec<CodeSkill> {
            assert!(roots.contains(&"/data/skills".to_owned()));
            vec![CodeSkill {
                id: "invoices".into(),
                name: "Invoices".into(),
                description: Some("Use for invoices.".into()),
                autoinvoke: Some(false),
                path: "/data/skills/invoices/SKILL.md".into(),
                content: "Ask for the client first.".into(),
            }]
        }
        fn sample_files(&self, _: &CodeSkill) -> Vec<String> {
            Vec::new()
        }
    }

    #[tokio::test]
    async fn a_skill_kept_for_the_person_reaches_a_turn_only_when_they_name_it() {
        let turn = |prompt: &str, typed: &str| {
            discover(
                Some(Arc::new(Library)),
                Places {
                    library: Some("/data/skills".into()),
                    ..Places::default()
                },
                "/repo".into(),
                "/repo".into(),
                prompt.to_owned(),
                typed.to_owned(),
            )
        };
        for (prompt, typed) in [
            ("Write my invoices", "Write my invoices"),
            // Somebody else's words in the request.
            ("@invoices for May", ""),
            ("@invoices for May", "for May"),
        ] {
            let unnamed = turn(prompt, typed).await;
            assert!(unnamed.skills.is_empty(), "{:?}", unnamed.skills);
            assert_eq!(unnamed.mentioned, Vec::<String>::new());
            assert_eq!(unnamed.named, Vec::<String>::new());
        }
        let named = turn("@invoices for May", "@invoices for May").await;
        assert_eq!(named.named, ["invoices"]);
        assert_eq!(named.skills.len(), 1, "and its files can be read");
        assert!(named.mentioned[0].contains("Ask for the client first."));
    }

    #[test]
    fn project_dirs_run_from_the_git_root_down() {
        assert_eq!(
            project_dirs(Path::new("/repo"), Path::new("/repo/crates/app")),
            ["/repo", "/repo/crates", "/repo/crates/app"]
        );
        assert_eq!(
            project_dirs(Path::new("/repo"), Path::new("/repo")),
            ["/repo"]
        );
        assert_eq!(
            project_dirs(Path::new("/repo"), Path::new("/elsewhere")),
            ["/elsewhere"]
        );
    }

    #[test]
    fn named_skills_follow_the_prompt() {
        assert_eq!(with_mentioned("Fix it", &[]), "Fix it");
        assert_eq!(
            with_mentioned(
                "Use @lint",
                &["<skill_content name=\"lint\">…</skill_content>".to_owned()]
            ),
            "Use @lint\n\n<skill_content name=\"lint\">…</skill_content>"
        );
    }
}
