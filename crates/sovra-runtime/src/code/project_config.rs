//! Finds and reads `opencode.json(c)` files for a session: the global one, then every
//! one from the project root down to the session folder (`opencode.json`,
//! `opencode.jsonc`, `.opencode/opencode.json(c)`), nearer files last so their rules
//! win. Placeholder reads are bounded; environment and home are supplied by the
//! composition root rather than read independently by the runtime.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sovra_core::code::{
    ConfigVariables, MAX_CONFIG_BYTES, Placeholder, ProjectConfig, fill, parse_config, placeholders,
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
/// order they were applied. A caller must validate before using any of the settings.
#[derive(Debug, Default)]
pub(super) struct Loaded {
    pub(super) config: ProjectConfig,
    pub(super) files: Vec<PathBuf>,
    pub(super) problems: Vec<String>,
    /// Settings Sovra does not use, by the file that has them; `true` marks the
    /// person's own (global) file rather than one in the project.
    pub(super) unused: Vec<(PathBuf, bool, Vec<String>)>,
}

impl Loaded {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.problems.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "Fix the project configuration before continuing:\n{}",
                self.problems.join("\n")
            ))
        }
    }

    /// The notes on settings Sovra does not use: the person's own file's, then the
    /// project's, each naming its file (the home folder written `~`).
    pub(super) fn unused_notes(&self, home: Option<&Path>) -> (Option<String>, Option<String>) {
        let note = |global: bool| {
            let files: Vec<_> = self
                .unused
                .iter()
                .filter(|(_, own, keys)| *own == global && !keys.is_empty())
                .collect();
            let first = files.first()?;
            let mut keys: Vec<String> =
                files.iter().flat_map(|(_, _, keys)| keys.clone()).collect();
            keys.sort();
            keys.dedup();
            let shown = match home.and_then(|home| first.0.strip_prefix(home).ok()) {
                Some(rest) => format!("~/{}", rest.display()),
                None if global => first.0.display().to_string(),
                None => first.0.file_name().map_or_else(
                    || first.0.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                ),
            };
            Some(sovra_core::code::unused_settings_note(
                &shown, global, &keys,
            ))
        };
        (note(true), note(false))
    }
}

pub(super) async fn load(
    folder: PathBuf,
    root: PathBuf,
    global: Option<PathBuf>,
    home: Option<PathBuf>,
    variables: Arc<ConfigVariables>,
) -> Loaded {
    tokio::task::spawn_blocking(move || {
        read_all(
            &folder,
            &root,
            global.as_deref(),
            home.as_deref(),
            &variables,
        )
    })
    .await
    .unwrap_or_else(|_| Loaded {
        problems: vec!["Project configuration could not be loaded.".into()],
        ..Loaded::default()
    })
}

fn read_all(
    folder: &Path,
    root: &Path,
    global: Option<&Path>,
    home: Option<&Path>,
    variables: &ConfigVariables,
) -> Loaded {
    let mut loaded = Loaded::default();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(global) = global {
        candidates.push(global.join("opencode.json"));
        candidates.push(global.join("opencode.jsonc"));
    }
    let own_files = candidates.len();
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
    for (at, path) in candidates.into_iter().enumerate() {
        let text = match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => match read_bounded(&path, MAX_CONFIG_BYTES as u64) {
                Ok(text) => text,
                Err(error) => {
                    loaded
                        .problems
                        .push(format!("{} could not be read: {error}.", path.display()));
                    continue;
                }
            },
            Ok(_) => {
                loaded
                    .problems
                    .push(format!("{} is not a configuration file.", path.display()));
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                loaded.problems.push(format!(
                    "{} could not be inspected: {error}.",
                    path.display()
                ));
                continue;
            }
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
                Placeholder::Env(name) => variables.get(name).map(str::to_owned),
                Placeholder::File(relative) => file_value(dir, relative, home),
            };
            text = fill(&text, &placeholder, value.as_deref());
        }
        match parse_config(&text) {
            Ok(mut config) => {
                // Skill folders are relative to the file that names them.
                config.skills = config
                    .skills
                    .iter()
                    .filter_map(|path| skill_folder(dir, path, home))
                    .collect();
                if !config.unsupported.is_empty() {
                    loaded
                        .unused
                        .push((path.clone(), at < own_files, config.unsupported.clone()));
                }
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
    into.agents.extend(next.agents);
    for command in next.commands {
        into.commands.retain(|known| known.name != command.name);
        into.commands.push(command);
    }
    let (compaction, more) = (&mut into.compaction, next.compaction);
    compaction.auto = more.auto.or(compaction.auto);
    compaction.buffer = more.buffer.or(compaction.buffer);
    compaction.keep_tokens = more.keep_tokens.or(compaction.keep_tokens);
    let (output, more) = (&mut into.tool_output, next.tool_output);
    output.max_lines = more.max_lines.or(output.max_lines);
    output.max_bytes = more.max_bytes.or(output.max_bytes);
    for skill in next.skills {
        if !into.skills.contains(&skill) {
            into.skills.push(skill);
        }
    }
}

/// One `skills` entry as an absolute folder: `~/` is the home folder, a relative
/// path is beside the config file. Web addresses are not fetched.
fn skill_folder(dir: &Path, path: &str, home: Option<&Path>) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        tracing::warn!(%path, "skill source on the web skipped");
        return None;
    }
    let folder = if let Some(relative) = path.strip_prefix("~/") {
        home?.join(relative)
    } else if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        dir.join(path)
    };
    folder.to_str().map(str::to_owned)
}

/// The trimmed content of a small file next to the config; `None` when it can't be
/// read, which leaves the value empty as `OpenCode` does.
fn file_value(dir: &Path, relative: &str, home: Option<&Path>) -> Option<String> {
    let path = if let Some(relative) = relative.strip_prefix("~/") {
        home?.join(relative)
    } else if relative.starts_with('~') {
        return None;
    } else {
        dir.join(relative)
    };
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_VALUE_BYTES {
        return None;
    }
    read_bounded(&path, MAX_FILE_VALUE_BYTES)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn read_bounded(path: &Path, limit: u64) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text)?;
    if text.len() as u64 > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file exceeds configuration size limit",
        ));
    }
    Ok(text)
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
        let loaded = read_all(
            &root.join("app"),
            &root,
            Some(&global),
            None,
            &ConfigVariables::default(),
        );
        let effects: Vec<RuleEffect> = loaded.config.permissions.iter().map(|r| r.effect).collect();
        assert_eq!(
            effects,
            [RuleEffect::Ask, RuleEffect::Deny, RuleEffect::Allow]
        );
        assert!(matches!(
            loaded.config.permissions[2].target,
            RuleTarget::Tool { ref action, .. } if action == "edit"
        ));
        assert_eq!(loaded.config.model.as_deref(), Some("s3cret"));
        assert_eq!(loaded.config.snapshots, Some(false));
        assert_eq!(loaded.files.len(), 3);
        assert_eq!(loaded.problems.len(), 1, "{:?}", loaded.problems);
        assert!(loaded.problems[0].contains("app/opencode.json"));
    }

    #[test]
    fn environment_and_home_file_placeholders_use_injected_values() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let home = temp.path().join("home");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("rules.txt"), "line 1\n\"line 2\"\n").unwrap();
        std::fs::write(root.join("opencode.json"), r#"{"instructions":["{file:~/rules.txt}"],"model":"{env:MODEL}","default_agent":"{env:UNSET}"}"#).unwrap();
        let variables = ConfigVariables::new(std::collections::BTreeMap::from([(
            "MODEL".into(),
            "provider/model".into(),
        )]));
        let loaded = read_all(&root, &root, None, Some(&home), &variables);
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(loaded.config.model.as_deref(), Some("provider/model"));
        assert_eq!(loaded.config.instructions, ["line 1\n\"line 2\""]);
        assert_eq!(loaded.config.default_agent, None);
        std::fs::write(
            home.join("too-large.txt"),
            "x".repeat(usize::try_from(MAX_FILE_VALUE_BYTES).unwrap() + 1),
        )
        .unwrap();
        assert_eq!(file_value(&root, "~/too-large.txt", Some(&home)), None);
    }
}
