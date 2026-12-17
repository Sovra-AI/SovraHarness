//! `cargo xtask pr`: push a finished branch and open its pull request.
//!
//! The pull request stays open. All tests run locally through the harness
//! built-in MCP server (`sovra --development-mcp`). GitHub is not a fallback
//! test path. This command does not merge the pull request.

use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, bail, ensure};

const BASE: &str = "main";
const SKIP_CHANGELOG: &str = "skip-changelog";
const USAGE: &str = "usage: cargo xtask pr [--draft] [--skip-changelog] [--no-auto-merge]";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Options {
    draft: bool,
    skip_changelog: bool,
}

impl Options {
    fn parse(args: &[String]) -> anyhow::Result<Self> {
        let mut options = Self::default();
        for arg in args {
            match arg.as_str() {
                "--draft" => options.draft = true,
                "--skip-changelog" => options.skip_changelog = true,
                // Older instructions passed this. The command never merges.
                "--no-auto-merge" => {}
                _ => bail!("{USAGE}"),
            }
        }
        Ok(options)
    }
}

/// A pull request needs a changelog entry, so a missing one is refused here.
fn records_a_change(changed: &str) -> bool {
    changed.lines().any(|path| {
        path == "CHANGELOG.md"
            || path.strip_prefix("changelog.d/").is_some_and(|name| {
                // Exactly `.md`, as `check-release` expects.
                !name.contains('/')
                    && name != "README.md"
                    && Path::new(name).extension().is_some_and(|ext| ext == "md")
            })
    })
}

/// The pull request's title is the first commit's subject (gitmoji and scope,
/// as the squash commit on `main` will read); the body lists every commit.
fn body(subjects: &str) -> String {
    let commits: Vec<String> = subjects
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| format!("- {line}"))
        .collect();
    format!(
        "## What\n\n{}\n\n## Validation\n\nBefore merging: `cargo xtask ci` passes, and \
         every case was tested in the build you made. List each case and its result here.\n\nAll tests run locally through the harness built-in \
         MCP server (Development mode, `sovra --development-mcp`). GitHub is not a fallback \
         test path. Opened with `cargo xtask pr` and left open.\n\n## Version\n\n\
         - MAJOR (2): Incompatible or breaking changes.\n\
         - MINOR (4): New, backward-compatible features.\n\
         - PATCH (1): Backward-compatible bug fixes.\n\n\
         Every new merge should at least be a patch.\n",
        commits.join("\n")
    )
}

pub(crate) fn run(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let options = Options::parse(args)?;
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    ensure!(
        !matches!(branch.as_str(), "HEAD" | "main" | "master"),
        "make a topic branch first (`git switch -c fix/<topic>`); a pull request never comes \
         from `{branch}`"
    );
    ensure!(
        git(root, &["status", "--porcelain"])?.is_empty(),
        "commit or set aside the uncommitted changes first; only commits go into the pull request"
    );
    git(root, &["fetch", "--quiet", "origin", BASE])?;
    let range = format!("origin/{BASE}..HEAD");
    let subjects = git(root, &["log", "--reverse", "--format=%s", &range])?;
    let title = subjects
        .lines()
        .next()
        .context("this branch has no commits that are not already on main")?
        .to_string();
    let changed = git(
        root,
        &[
            "diff",
            "--name-only",
            "--diff-filter=AM",
            &format!("origin/{BASE}...HEAD"),
        ],
    )?;
    ensure!(
        options.skip_changelog || records_a_change(&changed),
        "add a changelog entry first: a new `changelog.d/<topic>.md` holding \
         `- **What changed.** Why it matters.` (it never conflicts). For a docs-only or \
         docs-only change, pass --skip-changelog."
    );

    git(root, &["push", "--set-upstream", "origin", "HEAD"])?;
    let existing = Command::new("gh")
        .args(["pr", "view", "--json", "url", "--jq", ".url"])
        .current_dir(root)
        .output()
        .context("run gh (install the GitHub CLI and `gh auth login`)")?;
    let url = if existing.status.success() {
        let url = String::from_utf8_lossy(&existing.stdout).trim().to_string();
        println!("Pushed to the open pull request {url}");
        url
    } else {
        let body = body(&subjects);
        let mut create = vec![
            "pr", "create", "--base", BASE, "--title", &title, "--body", &body,
        ];
        if options.draft {
            create.push("--draft");
        }
        if options.skip_changelog {
            create.extend(["--label", SKIP_CHANGELOG]);
        }
        let url = gh(root, &create)?;
        println!("Opened {url}");
        url
    };
    println!(
        "Left {url} open. All tests run locally through the harness built-in MCP server \
         (`sovra --development-mcp`). GitHub is not a fallback test path."
    );
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    output(root, "git", args)
}

fn gh(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    output(root, "gh", args)
}

fn output(root: &Path, program: &str, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("run {program}"))?;
    ensure!(
        output.status.success(),
        "`{program} {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn options_leave_the_pull_request_open_and_refuse_unknown_flags() {
        assert_eq!(
            Options::parse(&[]).unwrap(),
            Options {
                draft: false,
                skip_changelog: false
            }
        );
        let all = Options::parse(&args(&["--draft", "--skip-changelog", "--no-auto-merge"]));
        assert_eq!(
            all.unwrap(),
            Options {
                draft: true,
                skip_changelog: true
            }
        );
        assert!(Options::parse(&args(&["--merge-now"])).is_err());
    }

    #[test]
    fn an_entry_file_or_the_changelog_records_a_change() {
        assert!(records_a_change("src/a.rs\nCHANGELOG.md\n"));
        assert!(records_a_change("changelog.d/phone-wakes.md"));
        assert!(!records_a_change("changelog.d/README.md"));
        assert!(!records_a_change(
            "changelog.d/notes.txt\ncrates/x/CHANGELOG.md"
        ));
        assert!(!records_a_change(""));
    }

    #[test]
    fn the_body_lists_every_commit() {
        let text = body("✨ feat(ui): one\n🐛 fix: two\n");
        assert!(
            text.contains("- ✨ feat(ui): one\n- 🐛 fix: two\n"),
            "{text}"
        );
        assert!(text.contains("All tests run locally through the harness built-in MCP server"));
        assert!(text.contains("sovra --development-mcp"));
        assert!(text.contains("GitHub is not a fallback test path"));
        assert!(text.contains("MAJOR (2): Incompatible or breaking changes."));
        assert!(text.contains("Every new merge should at least be a patch."));
        assert!(text.contains("left open"));
    }
}
