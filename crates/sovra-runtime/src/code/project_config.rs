//! Finds and reads `opencode.json(c)` files for a session: the global one, then every
//! one from the project root down to the session folder (`opencode.json`,
//! `opencode.jsonc`, `.opencode/opencode.json(c)`), nearer files last so their rules
//! win. `{file:path}` values are filled from bounded reads next to the file; `{env:}`
//! values are left empty, since the runtime never reads the environment itself.

use std::path::{Path, PathBuf};

use sovra_core::code::{
    MAX_CONFIG_BYTES, Placeholder, ProjectConfig, fill, parse_config, placeholders,
};

const NAMES: [&str; 4] = [
    "opencode.json",
    "opencode.jsonc",
    ".opencode/opencode.json",
    ".opencode/opencode.jsonc",
];
/// A `{file:…}` value is a token or a short text, never a document.
const MAX_FILE_VALUE_BYTES: u64 = 16 * 1024;

/// The merged config for a session in `folder`, with the files it came from, in the
/// order they were applied. Unreadable files are reported in `problems`, not fatal.
#[derive(Debug, Default)]
pub(super) struct Loaded {
    pub(super) config: ProjectConfig,
    pub(super) files: Vec<PathBuf>,
    pub(super) problems: Vec<String>,
}

pub(super) async fn load(folder: PathBuf, root: PathBuf, global: Option<PathBuf>) -> Loaded {
    tokio::task::spawn_blocking(move || read_all(&folder, &root, global.as_deref()))
        .await
        .unwrap_or_default()
}

fn read_all(folder: &Path, root: &Path, global: Option<&Path>) -> Loaded {
    let mut loaded = Loaded::default();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(global) = global {
        candidates.push(global.join("opencode.json"));
        candidates.push(global.join("opencode.jsonc"));
    }
    let mut ancestors: Vec<&Path> = folder
        .ancestors()
        .take_while(|path| path.starts_with(root))
        .collect();
    ancestors.reverse();
    for ancestor in ancestors {
        for name in NAMES {
            candidates.push(ancestor.join(name));
        }
    }
    for path in candidates {
        let text = match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    loaded
                        .problems
                        .push(format!("{} could not be read: {error}.", path.display()));
                    continue;
                }
            },
            _ => continue,
        };
        if text.len() > MAX_CONFIG_BYTES {
            loaded
                .problems
                .push(format!("{} is larger than 256 KiB.", path.display()));
            continue;
        }
        let dir = path.parent().unwrap_or(root);
        let mut text = text;
        for placeholder in placeholders(&text) {
            let value = match &placeholder {
                Placeholder::Env(_) => None,
                Placeholder::File(relative) => file_value(dir, relative),
            };
            text = fill(&text, &placeholder, value.as_deref());
        }
        match parse_config(&text) {
            Ok(config) => {
                merge(&mut loaded.config, config);
                loaded.files.push(path);
            }
            Err(message) => loaded
                .problems
                .push(format!("{}: {message}", path.display())),
        }
    }
    loaded
}

/// A later file's rules follow an earlier file's (so they win), its lists are
/// appended, and its scalars replace.
fn merge(into: &mut ProjectConfig, next: ProjectConfig) {
    into.permissions.extend(next.permissions);
    into.instructions.extend(next.instructions);
    into.unsupported.extend(next.unsupported);
    if next.model.is_some() {
        into.model = next.model;
    }
    if next.default_agent.is_some() {
        into.default_agent = next.default_agent;
    }
    if next.snapshots.is_some() {
        into.snapshots = next.snapshots;
    }
    if next.formatter.is_some() {
        into.formatter = next.formatter;
    }
    if next.worktree_directory.is_some() {
        into.worktree_directory = next.worktree_directory;
    }
}

/// The trimmed content of a small file next to the config; `None` when it can't be
/// read, which leaves the value empty as `OpenCode` does.
fn file_value(dir: &Path, relative: &str) -> Option<String> {
    let path = if relative.starts_with('~') {
        return None;
    } else {
        dir.join(relative)
    };
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_VALUE_BYTES {
        return None;
    }
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::code::{RuleEffect, RuleTarget};

    #[test]
    fn nearer_files_append_rules_and_replace_scalars() {
        let temp = tempfile::tempdir().unwrap();
        let global = temp.path().join("global");
        let root = temp.path().join("repo");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::create_dir_all(root.join("app/.opencode")).unwrap();
        std::fs::write(
            global.join("opencode.json"),
            r#"{"model":"g/model","permissions":[{"action":"read","resource":"*.env","effect":"ask"}]}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("opencode.jsonc"),
            "{ // root\n \"permissions\": [{\"action\":\"shell\",\"resource\":\"git push *\",\"effect\":\"deny\"}], \"snapshots\": false }",
        )
        .unwrap();
        std::fs::write(root.join("app/token.txt"), "s3cret\n").unwrap();
        std::fs::write(
            root.join("app/.opencode/opencode.json"),
            r#"{"model":"{file:../token.txt}","permissions":[{"action":"edit","resource":"*","effect":"allow"}]}"#,
        )
        .unwrap();
        std::fs::write(root.join("app/opencode.json"), "{ broken").unwrap();
        let loaded = read_all(&root.join("app"), &root, Some(&global));
        let effects: Vec<RuleEffect> = loaded.config.permissions.iter().map(|r| r.effect).collect();
        assert_eq!(
            effects,
            [RuleEffect::Ask, RuleEffect::Deny, RuleEffect::Allow]
        );
        assert!(matches!(
            loaded.config.permissions[2].target,
            RuleTarget::Edit(_)
        ));
        assert_eq!(loaded.config.model.as_deref(), Some("s3cret"));
        assert_eq!(loaded.config.snapshots, Some(false));
        assert_eq!(loaded.files.len(), 3);
        assert_eq!(loaded.problems.len(), 1, "{:?}", loaded.problems);
        assert!(loaded.problems[0].contains("app/opencode.json"));
    }
}
