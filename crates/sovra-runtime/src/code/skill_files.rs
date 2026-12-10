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
/// folder and every folder from `root` (the git root) down to `folder`.
pub(super) async fn discover(
    finder: Option<Arc<dyn SkillFiles>>,
    places: Places,
    root: PathBuf,
    folder: PathBuf,
    prompt: String,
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
        let mentioned = skills::mentioned(&prompt, &found)
            .into_iter()
            .map(|skill| skills::model_output(skill, &finder.sample_files(skill)))
            .collect();
        Found {
            skills: found,
            mentioned,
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

    use super::{project_dirs, with_mentioned};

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
