//! Finds slash-command files for a session (`.opencode/commands/**/*.md` from the
//! folder up to the project root, plus a global folder) and runs a command's shell
//! blocks. Bounded walks; nothing outside those folders is read.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sovra_core::code::{SlashCommand, SlashCommandSource, command_name, parse_command};
use tokio::io::AsyncReadExt as _;

/// Nested command folders are allowed, but not without end.
const MAX_DEPTH: usize = 6;
/// Command files per session, across every source.
const MAX_FILES: usize = 200;
/// A shell block gathers context (`git status`), it is not a build.
const BLOCK_TIMEOUT: Duration = Duration::from_secs(30);
/// Output per block that lands in the prompt.
const MAX_BLOCK_OUTPUT: u64 = 16 * 1024;

/// Folder names `OpenCode` reads, newest name first.
const FOLDERS: [&str; 2] = ["commands", "command"];

/// The commands for a session in `folder`: nearer project files override farther
/// ones, and any project file overrides a global one with the same name.
pub(super) async fn discover(
    folder: PathBuf,
    root: PathBuf,
    global: Option<PathBuf>,
) -> Vec<SlashCommand> {
    tokio::task::spawn_blocking(move || scan(&folder, &root, global.as_deref()))
        .await
        .unwrap_or_default()
}

fn scan(folder: &Path, root: &Path, global: Option<&Path>) -> Vec<SlashCommand> {
    let mut found: Vec<SlashCommand> = Vec::new();
    let mut add = |path: &Path, source: SlashCommandSource| {
        for command in read_folder(path, source) {
            if let Some(existing) = found.iter_mut().find(|c| c.name == command.name) {
                *existing = command;
            } else {
                found.push(command);
            }
        }
    };
    if let Some(global) = global {
        add(global, SlashCommandSource::Global);
    }
    // Farthest first, so the nearest folder's file wins.
    let mut ancestors: Vec<&Path> = folder
        .ancestors()
        .take_while(|p| p.starts_with(root))
        .collect();
    ancestors.reverse();
    for ancestor in ancestors {
        for name in FOLDERS {
            add(
                &ancestor.join(".opencode").join(name),
                SlashCommandSource::Project,
            );
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn read_folder(base: &Path, source: SlashCommandSource) -> Vec<SlashCommand> {
    let mut commands = Vec::new();
    let mut pending = vec![(base.to_path_buf(), 0usize)];
    let mut seen = 0;
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if seen >= MAX_FILES {
                return commands;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if file_name.starts_with('.') || file_name == "node_modules" {
                continue;
            }
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            seen += 1;
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let Some(name) = command_name(&relative.to_string_lossy()) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            match parse_command(&name, &text, source) {
                Ok(command) => commands.push(command),
                Err(message) => {
                    tracing::warn!(%message, path = %path.display(), "slash command skipped");
                }
            }
        }
    }
    commands
}

/// Runs one `` !`…` `` block in the project folder through the host shell and returns
/// its output, bounded and trimmed.
/// `mark` is the run's mark ([`super::leftovers`]).
pub(super) async fn run_block(
    folder: &Path,
    command: &str,
    mark: Option<(std::ffi::OsString, std::ffi::OsString)>,
) -> Result<String, String> {
    let mut process = if cfg!(windows) {
        let mut process = tokio::process::Command::new("cmd");
        process.arg("/C").arg(command);
        process
    } else {
        let mut process = tokio::process::Command::new("sh");
        process.arg("-c").arg(command);
        process
    };
    process.envs(mark);
    process
        .current_dir(folder)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    crate::terminal::own_process_group(&mut process);
    let mut child = process
        .spawn()
        .map_err(|error| format!("Could not run `{command}`: {error}"))?;
    let _group = crate::terminal::GroupGuard::new(child.id());
    let stdout = child
        .stdout
        .take()
        .ok_or("Could not read the command's output.")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Could not read the command's output.")?;
    let run = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut stdout = stdout.take(MAX_BLOCK_OUTPUT);
        let mut stderr = stderr.take(MAX_BLOCK_OUTPUT);
        let (a, b) = tokio::join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err));
        a.and(b).map_err(|error| error.to_string())?;
        drop(stdout);
        drop(stderr);
        let status = child.wait().await.map_err(|error| error.to_string())?;
        let mut text = String::from_utf8_lossy(&out).trim().to_owned();
        if !status.success() {
            let error = String::from_utf8_lossy(&err).trim().to_owned();
            if !error.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&error);
            }
        }
        Ok::<_, String>(text)
    };
    tokio::time::timeout(BLOCK_TIMEOUT, run)
        .await
        .map_err(|_| format!("`{command}` took too long and was stopped."))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearer_project_files_override_farther_and_global_ones() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let global = temp.path().join("global");
        for (dir, body) in [
            (global.join("review.md"), "global review"),
            (global.join("only-global.md"), "g"),
            (root.join(".opencode/commands/review.md"), "root review"),
            (root.join(".opencode/command/legacy.md"), "legacy"),
            (root.join("app/.opencode/commands/review.md"), "app review"),
            (root.join("app/.opencode/commands/team/plan.md"), "plan"),
            (root.join("app/.opencode/commands/.hidden.md"), "hidden"),
            (
                root.join("app/.opencode/commands/notes.txt"),
                "not a command",
            ),
        ] {
            std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
            std::fs::write(dir, body).unwrap();
        }
        let found = scan(&root.join("app"), &root, Some(&global));
        let names: Vec<(&str, &str, SlashCommandSource)> = found
            .iter()
            .map(|c| (c.name.as_str(), c.template.as_str(), c.source))
            .collect();
        assert_eq!(
            names,
            [
                ("legacy", "legacy", SlashCommandSource::Project),
                ("only-global", "g", SlashCommandSource::Global),
                ("review", "app review", SlashCommandSource::Project),
                ("team/plan", "plan", SlashCommandSource::Project),
            ]
        );
    }

    #[tokio::test]
    async fn blocks_run_in_the_folder_with_bounded_output() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("marker.txt"), "x").unwrap();
        let listing = run_block(temp.path(), "ls", None).await.unwrap();
        assert!(listing.contains("marker.txt"));
        let failed = run_block(temp.path(), "echo oops >&2; exit 3", None)
            .await
            .unwrap();
        assert_eq!(failed, "oops");
    }
}
