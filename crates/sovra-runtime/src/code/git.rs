//! Runs the `git` CLI for a Code session: status, commit, branch switch and new
//! worktrees. Arguments go straight to `git` (never through a shell), prompts are
//! off, output is bounded and the whole process group ends on timeout or drop.

pub(super) mod merge;
mod secrets;

use std::path::{Path, PathBuf};
use std::time::Duration;

use sovra_core::code::bring_in;
use sovra_core::code::git_map::{HISTORY_LIMIT, Repository};
use sovra_core::code::secret_files::leave_out_line;
use sovra_core::code::starting_point::{self, Agreed, NoCopy};
use sovra_core::code::{
    FileChange, FileState, GitStatus, GitWorktree, MAX_REVIEW_FILES, alternative_worktree_folder,
    configured_worktree_folder, parse_name_status, sovra_worktree, valid_branch_name,
    valid_commit_message, valid_review_base,
};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _};

/// Reading status and listing worktrees.
const QUICK: Duration = Duration::from_secs(30);
/// Commits run the project's hooks; checkouts write files.
const SLOW: Duration = Duration::from_secs(120);
/// Enough for [`sovra_core::code::MAX_STATUS_FILES`] long paths.
const MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
/// Error text shown to the developer.
const MAX_ERROR_CHARS: usize = 600;
const OLD_GIT: &str = "The Git on this computer is too old for this. Update Git to version 2.38 or newer, then try again.";
/// How many agents may be started with the same words before a name is refused.
const MAX_SAME_NAME: u32 = 50;
/// Longest single record (one path) taken from a streamed listing.
const MAX_RECORD_BYTES: u64 = 16 * 1024;
/// Said when git printed more than [`MAX_OUTPUT_BYTES`]. Cutting the list short
/// would look like a complete answer, so the call fails and says why.
const TOO_MUCH_OUTPUT: &str =
    "git listed more than Sovra can read at once (this folder has a great many files).";

struct Output {
    stdout: String,
    stderr: String,
    success: bool,
}

/// Runs `git -C dir args…` with extra environment and returns
/// `(success, stdout, stderr)`; the shadow snapshot store uses this.
pub(super) async fn git_env(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    timeout: Duration,
) -> Result<(bool, String, String), String> {
    let output = git_with(dir, env, args, timeout).await?;
    Ok((output.success, output.stdout, output.stderr))
}

/// Runs `git -C dir args…` and collects bounded output.
async fn git(dir: &Path, args: &[&str], timeout: Duration) -> Result<Output, String> {
    git_with(dir, &[], args, timeout).await
}

/// Runs `git -C dir args…` whose output is a NUL-separated list of any length,
/// sending the records to `batches` (up to `batch` at a time) as they arrive
/// instead of holding the list. A folder's first snapshot lists every file in
/// it, which no fixed bound fits. Returns `(success, stderr)`.
pub(super) async fn git_env_records(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    timeout: Duration,
    batch: usize,
    batches: tokio::sync::mpsc::Sender<Vec<String>>,
) -> Result<(bool, String), String> {
    records_ending(dir, env, args, 0, timeout, batch, batches).await
}

/// The whole list `git -C dir args…` writes, one record after each `end`.
async fn git_records(dir: &Path, args: &[&str], end: u8) -> Result<Vec<String>, String> {
    let (send, mut batches) = tokio::sync::mpsc::channel(4);
    let listing = records_ending(dir, &[], args, end, SLOW, 512, send);
    let collecting = async {
        let mut all = Vec::new();
        while let Some(batch) = batches.recv().await {
            all.extend(batch);
        }
        all
    };
    let (listed, all) = tokio::join!(listing, collecting);
    let (success, stderr) = listed?;
    if success {
        Ok(all)
    } else {
        Err(stderr.chars().take(MAX_ERROR_CHARS).collect())
    }
}

async fn records_ending(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    end: u8,
    timeout: Duration,
    batch: usize,
    batches: tokio::sync::mpsc::Sender<Vec<String>>,
) -> Result<(bool, String), String> {
    let mut child = spawn(dir, env, args)?;
    let _group = crate::terminal::GroupGuard::new(child.id());
    let stdout = child.stdout.take().ok_or("Could not read git's output.")?;
    let stderr = child.stderr.take().ok_or("Could not read git's output.")?;
    let run = async {
        let records = async {
            let mut reader = tokio::io::BufReader::new(stdout);
            let mut record = Vec::new();
            let mut pending = Vec::with_capacity(batch);
            loop {
                record.clear();
                let read = (&mut reader)
                    .take(MAX_RECORD_BYTES)
                    .read_until(end, &mut record)
                    .await
                    .map_err(|error| error.to_string())?;
                if read == 0 {
                    if !pending.is_empty() {
                        let _ = batches.send(pending).await;
                    }
                    return Ok::<_, String>(());
                }
                if record.last() == Some(&end) {
                    record.pop();
                } else if u64::try_from(record.len()).unwrap_or(u64::MAX) >= MAX_RECORD_BYTES {
                    return Err("git listed a path too long to read.".to_owned());
                }
                if !record.is_empty() {
                    pending.push(String::from_utf8_lossy(&record).into_owned());
                }
                if pending.len() >= batch {
                    let full = std::mem::replace(&mut pending, Vec::with_capacity(batch));
                    // The reader is gone: nobody wants the rest of the list.
                    if batches.send(full).await.is_err() {
                        return Err("The file list was no longer wanted.".to_owned());
                    }
                }
            }
        };
        let errors = async {
            let mut err = Vec::new();
            let mut stderr = stderr.take(MAX_OUTPUT_BYTES);
            stderr.read_to_end(&mut err).await.map(|_| err)
        };
        let (records, errors) = tokio::join!(records, errors);
        records?;
        let err = errors.map_err(|error| error.to_string())?;
        let status = child.wait().await.map_err(|error| error.to_string())?;
        Ok::<_, String>((status.success(), String::from_utf8_lossy(&err).into_owned()))
    };
    tokio::time::timeout(timeout, run)
        .await
        .map_err(|_| format!("git {} took too long and was stopped.", args[0]))?
}

fn spawn(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> Result<tokio::process::Child, String> {
    spawn_reading(dir, env, args, std::process::Stdio::null())
}

/// Starts git with `stdin` as what it reads.
fn spawn_reading(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    stdin: std::process::Stdio,
) -> Result<tokio::process::Child, String> {
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .envs(env.iter().copied())
        .stdin(stdin)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // Never wait on a credential or editor prompt nobody can answer.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        // Status refreshes must not take the index lock a running command needs.
        .env("GIT_OPTIONAL_LOCKS", "0")
        // Stable English messages for the "not a repository" check.
        .env("LC_ALL", "C")
        .kill_on_drop(true);
    crate::terminal::own_process_group(&mut command);
    command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "Git isn't installed, or isn't on this computer's PATH.".to_owned()
        } else {
            format!("Could not start git: {error}")
        }
    })
}

async fn git_with(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    timeout: Duration,
) -> Result<Output, String> {
    let mut child = spawn(dir, env, args)?;
    // Ends git and anything it started (hooks) if this future is dropped or times out.
    let _group = crate::terminal::GroupGuard::new(child.id());
    let stdout = child.stdout.take().ok_or("Could not read git's output.")?;
    let stderr = child.stderr.take().ok_or("Could not read git's output.")?;
    let run = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut stdout = stdout.take(MAX_OUTPUT_BYTES);
        let mut stderr = stderr.take(MAX_OUTPUT_BYTES);
        let (read_out, read_err) =
            tokio::join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err),);
        read_out.and(read_err).map_err(|error| error.to_string())?;
        // Close the pipes first so git can't block writing past the bound.
        drop(stdout);
        drop(stderr);
        // At the bound git was still writing: it is stopped by the closed pipe,
        // and what was read is not the whole answer.
        if u64::try_from(out.len()).unwrap_or(u64::MAX) >= MAX_OUTPUT_BYTES {
            return Err(TOO_MUCH_OUTPUT.to_owned());
        }
        let status = child.wait().await.map_err(|error| error.to_string())?;
        Ok::<_, String>(Output {
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
            success: status.success(),
        })
    };
    tokio::time::timeout(timeout, run)
        .await
        .map_err(|_| format!("git {} took too long and was stopped.", args[0]))?
}

/// The readable part of a failed git call.
fn failure(output: &Output) -> String {
    if too_old(&output.stderr) {
        return OLD_GIT.to_owned();
    }
    let text = output.stderr.trim();
    let text = if text.is_empty() {
        output.stdout.trim()
    } else {
        text
    };
    let mut message: String = text.chars().take(MAX_ERROR_CHARS).collect();
    if message.is_empty() {
        "git reported an error.".clone_into(&mut message);
    }
    message
}

/// Own copies use `worktree list -z` (Git 2.36) and `merge-tree --write-tree`
/// (2.38). An older Git answers with its usage text, which tells a person nothing.
fn too_old(stderr: &str) -> bool {
    ["unknown switch", "unknown option", "usage: git merge-tree"]
        .iter()
        .any(|sign| stderr.contains(sign))
}

fn not_a_repository(output: &Output) -> bool {
    outside(&output.stderr)
}

fn outside(stderr: &str) -> bool {
    stderr.contains("not a git repository")
}

/// Whether a failed call would fail again for as long as the folder stays as it is:
/// it is in no repository, or this Git does not know the question.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn turned_down(stderr: &str) -> bool {
    outside(stderr) || too_old(stderr)
}

/// The folder's status, or `None` when it isn't inside a git repository.
pub(super) async fn status(dir: &Path) -> Result<Option<GitStatus>, String> {
    let output = git(dir, &["status", "--porcelain=v2", "--branch", "-z"], QUICK).await?;
    if output.success {
        Ok(Some(GitStatus::parse(&output.stdout)))
    } else if not_a_repository(&output) {
        Ok(None)
    } else {
        Err(failure(&output))
    }
}

/// Read the checkout root for display only. The ownership checks used when
/// removing a copy always remain separate. Read the branch and files last so
/// that a concurrent switch is reflected after the metadata lookup.
pub(super) async fn checkout_status(dir: &Path) -> Result<Option<GitStatus>, String> {
    let paths = git(
        dir,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
        ],
        QUICK,
    )
    .await?;
    if not_a_repository(&paths) {
        return Ok(None);
    }
    let mut checkout = status(dir).await?;
    if paths.success
        && let Some(status) = &mut checkout
    {
        status.identify_worktree(&paths.stdout);
    }
    Ok(checkout)
}

/// Read Git's local records. No fetch, checkout, index refresh or file monitor.
/// Never use a worktree path reported by Git to select a new working directory:
/// status runs only in the project itself and folders already opened in Code.
pub(super) async fn overview(
    dir: &Path,
    checkouts: &[String],
) -> Result<Option<Repository>, String> {
    tokio::time::timeout(QUICK, read_overview(dir, checkouts))
        .await
        .map_err(|_| "Checking the worktrees took too long. Try refreshing.".to_owned())?
}

// A partial clone can otherwise start a fetch while walking commits. Disallow
// transports even on Git versions which do not recognize GIT_NO_LAZY_FETCH.
const MAP_ENV: &[(&str, &str)] = &[
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
];

async fn read_overview(dir: &Path, checkouts: &[String]) -> Result<Option<Repository>, String> {
    let root = git_with(dir, MAP_ENV, &["rev-parse", "--show-toplevel"], QUICK).await?;
    if not_a_repository(&root) {
        return Ok(None);
    }
    if !root.success {
        return Err(failure(&root));
    }
    let root = root.stdout.strip_suffix('\n').unwrap_or(&root.stdout);
    let (listed, refs) = tokio::try_join!(
        git_with(
            dir,
            MAP_ENV,
            &["worktree", "list", "--porcelain", "-z"],
            QUICK
        ),
        git_with(
            dir,
            MAP_ENV,
            &[
                "for-each-ref",
                "--count=10001",
                "--format=%(refname:lstrip=2)%00%(objectname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track,nobracket)%00%(subject)",
                "refs/heads/",
            ],
            QUICK
        ),
    )?;
    if !listed.success {
        return Err(failure(&listed));
    }
    if !refs.success {
        return Err(failure(&refs));
    }
    let mut repo = Repository::parse(root, &listed.stdout, &refs.stdout)?;
    let has_commits = repo.rows.first().is_some_and(|row| row.commit.is_some());
    let (log, ()) = tokio::join!(
        recent_history(dir, has_commits.then_some("HEAD"), HISTORY_LIMIT),
        check_worktrees(dir, checkouts, &mut repo)
    );
    if let Some(log) = log {
        repo.set_history(&log);
    }
    Ok(Some(repo))
}

async fn recent_history(dir: &Path, revision: Option<&str>, limit: usize) -> Option<String> {
    let revision = revision?;
    // Keep real parent IDs, including those outside the displayed window.
    // Ignore local display settings, notes, mailmap and signature programs.
    let log = git_with(
        dir,
        MAP_ENV,
        &[
            "log",
            &format!("--max-count={limit}"),
            "--topo-order",
            "--no-patch",
            "--no-show-signature",
            "--no-notes",
            "--no-use-mailmap",
            "--no-color",
            "--no-decorate",
            "-z",
            "--format=%H%x00%P%x00%an%x00%ai%x00%s",
            "--end-of-options",
            revision,
            "--",
        ],
        // Slow or missing history must not prevent using the map.
        Duration::from_secs(5),
    )
    .await
    .ok()?;
    log.success.then_some(log.stdout)
}

async fn check_worktrees(dir: &Path, checkouts: &[String], repo: &mut Repository) {
    use futures::StreamExt as _;

    // One checkout may contain many agents. Query it just once and cap how
    // many separate status calls even a very large project can require.
    let opened: std::collections::HashSet<_> = checkouts.iter().map(Path::new).collect();
    let mut checks = Vec::new();
    for (index, row) in repo.rows.iter_mut().take(repo.worktrees).enumerate() {
        let Some(tree) = &row.worktree else { continue };
        let folder = if index == 0 {
            dir
        } else if let Some(&known) = opened.get(Path::new(&tree.path)) {
            known
        } else {
            continue;
        };
        checks.push(async move {
            let status = git_with(
                folder,
                MAP_ENV,
                &[
                    "-c",
                    "core.fsmonitor=false",
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "--ignore-submodules=none",
                    "--untracked-files=all",
                    "-z",
                ],
                QUICK,
            )
            .await;
            match status {
                Ok(output) if output.success => row.set_status(GitStatus::parse(&output.stdout)),
                _ => row.changes = Some("Couldn’t check local changes".to_owned()),
            }
        });
        if checks.len() == 24 {
            break;
        }
    }
    // A small parallel window keeps independent checkouts responsive without
    // starting dozens of competing index scans. Dropping the request stops all.
    let mut pending = futures::stream::iter(checks).buffer_unordered(3);
    while pending.next().await.is_some() {}
}

/// The files in the copy at `folder` that the project it was copied from does not
/// have: what is changed and not saved there, and what its branch holds since it
/// left the project's. Reuses the checkout status already read for the board.
/// Relative to `folder`, at most `max`.
pub(super) async fn copy_changes(
    folder: &Path,
    project: &Path,
    max: usize,
    copy: &GitStatus,
) -> Result<Vec<String>, String> {
    // Git names files from the top of the copy. A project that is one folder of a
    // larger repository has its agent in that folder of the copy, and the agent's
    // steps name files from there: so does this, leaving out the rest of the copy.
    let place = git(folder, &["rev-parse", "--show-prefix"], QUICK).await?;
    let place = if place.success {
        place.stdout.trim().to_owned()
    } else {
        String::new()
    };
    let mut files: Vec<String> = copy
        .files
        .iter()
        .filter_map(|file| file.path.strip_prefix(place.as_str()).map(str::to_owned))
        .collect();
    // The project's commit is in the copy's store too: they are one repository.
    let head = git(
        project,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        QUICK,
    )
    .await?;
    if head.success && !head.stdout.trim().is_empty() {
        let since = format!("{}...HEAD", head.stdout.trim());
        let saved = git(
            folder,
            &["diff", "--name-only", "--relative", "-z", &since],
            QUICK,
        )
        .await?;
        // A copy of another repository has no such commit: what is unsaved is
        // all that can be told.
        if saved.success {
            files.extend(
                saved
                    .stdout
                    .split('\0')
                    .filter(|path| !path.is_empty())
                    .map(str::to_owned),
            );
        }
    }
    files.sort();
    files.dedup();
    files.truncate(max);
    Ok(files)
}

/// Largest file a review shows line by line.
const MAX_REVIEW_FILE_BYTES: u64 = 1024 * 1024;

/// Every file in `dir` that differs from `base` (the last commit when `None`),
/// new files included, each as the changes the conversation shows. Paths are
/// relative to `dir`. Returns the files and how many more did not fit.
pub(super) async fn review(
    dir: &Path,
    base: Option<&str>,
) -> Result<(Vec<FileChange>, usize), String> {
    let base = match base {
        Some(base) => valid_review_base(base).ok_or("That isn't a branch or commit name.")?,
        None => "HEAD".to_owned(),
    };
    let commit = format!("{base}^{{commit}}");
    let has_base = git(dir, &["rev-parse", "--verify", "--quiet", &commit], QUICK)
        .await?
        .success;
    if !has_base && base != "HEAD" {
        return Err(format!("There is no branch or commit called {base}."));
    }
    let mut entries = Vec::new();
    if has_base {
        let diff = git(
            dir,
            &[
                "diff",
                "--name-status",
                "-z",
                "--no-renames",
                "--relative",
                &base,
                "--",
            ],
            SLOW,
        )
        .await?;
        if !diff.success {
            return Err(failure(&diff));
        }
        entries = parse_name_status(&diff.stdout);
    }
    let mut listing = vec!["ls-files", "--others", "--exclude-standard", "-z"];
    if !has_base {
        // No commit yet: everything tracked is new as well.
        listing.push("--cached");
    }
    let untracked = git(dir, &listing, SLOW).await?;
    if !untracked.success {
        return Err(failure(&untracked));
    }
    entries.extend(
        untracked
            .stdout
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(|path| ('A', path.to_owned())),
    );
    entries.sort_by(|a, b| a.1.cmp(&b.1));
    entries.dedup_by(|a, b| a.1 == b.1);
    let more = entries.len().saturating_sub(MAX_REVIEW_FILES);
    entries.truncate(MAX_REVIEW_FILES);
    let mut files = Vec::with_capacity(entries.len());
    for (status, path) in entries {
        let before = if status == 'A' || !has_base {
            None
        } else {
            let shown = git(dir, &["show", &format!("{base}:./{path}")], QUICK).await?;
            shown.success.then_some(shown.stdout)
        };
        let after = if status == 'D' {
            String::new()
        } else {
            read_text(&dir.join(&path)).await.unwrap_or_default()
        };
        let binary =
            before.as_deref().is_some_and(|text| text.contains('\0')) || after.contains('\0');
        let mut change = if binary {
            FileChange::between(&path, Some(""), "")
        } else {
            FileChange::between(&path, before.as_deref(), &after)
        };
        change.created = status == 'A';
        files.push(change);
    }
    Ok((files, more))
}

/// A file's text for review; `None` when it is too big or unreadable.
async fn read_text(path: &Path) -> Option<String> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    if !meta.is_file() || meta.len() > MAX_REVIEW_FILE_BYTES {
        return None;
    }
    let bytes = tokio::fs::read(path).await.ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The whole repository, wherever in it the command runs.
const EVERYTHING: &str = ":/";
/// Python's compiled files. They differ on every run, so two agents that each ran the
/// same program would always conflict on them.
const COMPILED: &str = ":(top,exclude,glob)**/*.pyc";
/// What tools leave behind and make again: never part of an agent's work when it is new.
/// A project that keeps one of these in git still gets the changes to it.
const THROWAWAY: [&str; 6] = [
    ":(top,exclude,glob)**/__pycache__/**",
    ":(top,exclude,glob)**/.pytest_cache/**",
    ":(top,exclude,glob)**/.mypy_cache/**",
    ":(top,exclude,glob)**/.ruff_cache/**",
    ":(top,exclude,glob)**/node_modules/**",
    ":(top,exclude,glob)**/.DS_Store",
];

/// Commits an agent's work without what its tools left behind. Does nothing when there
/// is only that, and saves nothing when the work adds something that looks like a
/// password or key in a file that is not in `include`: those files are returned.
async fn commit_work(dir: &Path, message: &str, include: &[String]) -> Result<Vec<String>, String> {
    let tracked = ["add", "--update", "--", EVERYTHING, COMPILED];
    let mut new = vec!["add", "--all", "--", EVERYTHING, COMPILED];
    // Files git already follows were staged above, so this leaves out only new ones.
    new.extend(THROWAWAY);
    for args in [&tracked[..], &new] {
        let staged = git(dir, args, SLOW).await?;
        if !staged.success {
            return Err(failure(&staged));
        }
    }
    if git(dir, &["diff", "--cached", "--quiet"], SLOW)
        .await?
        .success
    {
        return Ok(Vec::new());
    }
    let found = secrets::in_change(dir, "HEAD", &write_tree(dir, &[]).await?).await?;
    let found = not_in(found, include);
    if found.is_empty() {
        commit_staged(dir, message).await?;
    }
    Ok(found)
}

fn not_in(mut found: Vec<String>, chosen: &[String]) -> Vec<String> {
    found.retain(|path| !chosen.contains(path));
    found
}

/// What git has taken in, as one fixed state that can be looked at and then saved.
async fn write_tree(dir: &Path, env: &[(&str, &str)]) -> Result<String, String> {
    let tree = git_with(dir, env, &["write-tree"], SLOW).await?;
    if tree.success {
        Ok(tree.stdout.trim().to_owned())
    } else {
        Err(failure(&tree))
    }
}

/// Saves `tree` as the next step after `parent` (none for the first one) of the line
/// of work that is open in `dir`. Only what was looked at is saved: nothing is read
/// from the folder any more, and it fails when something else was saved meanwhile.
///
/// The person's own checks and signing key are for their own saves, so they do not
/// run on this one. `named` is who it is saved as, when git knows nobody.
async fn save_tree(
    dir: &Path,
    tree: &str,
    parent: Option<&str>,
    note: &str,
    named: &[String],
) -> Result<(), String> {
    let mut args = vec!["-c", NO_HOOKS];
    for name in named {
        args.extend(["-c", name.as_str()]);
    }
    args.extend(["commit-tree", "-m", note]);
    args.extend(parent.into_iter().flat_map(|parent| ["-p", parent]));
    args.push(tree);
    let step = git(dir, &args, SLOW).await?;
    if !step.success {
        return Err(failure(&step));
    }
    let moved = git(
        dir,
        &[
            "-c",
            NO_HOOKS,
            "update-ref",
            "-m",
            note,
            "HEAD",
            step.stdout.trim(),
            // Empty: nothing may be saved there yet.
            parent.unwrap_or(""),
        ],
        QUICK,
    )
    .await?;
    if moved.success {
        Ok(())
    } else {
        Err(failure(&moved))
    }
}

/// Whether everything uncommitted in the worktree at `tree` is what tools left behind.
async fn only_throwaway(tree: &Path) -> Result<bool, String> {
    let tracked = ["diff", "--quiet", "HEAD", "--", EVERYTHING, COMPILED];
    if !git(tree, &tracked, SLOW).await?.success {
        return Ok(false);
    }
    let mut new = vec![
        "ls-files",
        "--others",
        "--exclude-standard",
        "--",
        EVERYTHING,
        COMPILED,
    ];
    new.extend(THROWAWAY);
    let new = git(tree, &new, SLOW).await?;
    Ok(new.success && new.stdout.is_empty())
}

/// Stages every change and commits it. Returns the new commit's hash.
pub(super) async fn commit(dir: &Path, message: &str) -> Result<String, String> {
    valid_commit_message(message).ok_or("Write a short commit message first.")?;
    let staged = git(dir, &["add", "--all"], SLOW).await?;
    if !staged.success {
        return Err(failure(&staged));
    }
    commit_staged(dir, message).await
}

async fn commit_staged(dir: &Path, message: &str) -> Result<String, String> {
    let message = valid_commit_message(message).ok_or("Write a short commit message first.")?;
    // A message starting with `-` is safe: it is `-m`'s own argument.
    let committed = git(dir, &["commit", "--quiet", "-m", &message], SLOW).await?;
    if !committed.success {
        return Err(failure(&committed));
    }
    let head = git(dir, &["rev-parse", "HEAD"], QUICK).await?;
    if !head.success {
        return Err(failure(&head));
    }
    Ok(head.stdout.trim().to_owned())
}

/// Checks out `branch`, creating it from HEAD when `create` is set.
pub(super) async fn switch(dir: &Path, branch: &str, create: bool) -> Result<(), String> {
    let branch = valid_branch_name(branch).ok_or("That isn't a valid branch name.")?;
    let args: &[&str] = if create {
        &["switch", "--create", &branch]
    } else {
        &["switch", &branch]
    };
    let output = git(dir, args, SLOW).await?;
    if output.success {
        Ok(())
    } else {
        Err(failure(&output))
    }
}

/// The repository's top folder.
async fn root(dir: &Path) -> Result<PathBuf, String> {
    let output = git(dir, &["rev-parse", "--show-toplevel"], QUICK).await?;
    if output.success {
        Ok(PathBuf::from(output.stdout.trim()))
    } else if not_a_repository(&output) {
        Err("This folder isn't in a git repository.".to_owned())
    } else {
        Err(failure(&output))
    }
}

/// Creates `branch` from HEAD in a new worktree and returns the folder to open: the
/// session's own sub-folder inside the new worktree when it has one.
pub(super) struct CreatedWorktree {
    pub(super) folder: PathBuf,
    pub(super) root: PathBuf,
}

#[cfg(test)]
pub(super) async fn new_worktree(dir: &Path, branch: &str) -> Result<PathBuf, String> {
    new_worktree_at(dir, branch, None, None)
        .await
        .map(|created| created.folder)
}

pub(super) async fn new_worktree_at(
    dir: &Path,
    branch: &str,
    directory: Option<&str>,
    home: Option<&Path>,
) -> Result<CreatedWorktree, String> {
    let branch = valid_branch_name(branch).ok_or("That isn't a valid branch name.")?;
    let root = root(dir).await?;
    // A linked worktree's `--show-toplevel` is itself; nest new ones under the main one.
    let listed = git(dir, &["worktree", "list", "--porcelain", "-z"], QUICK).await?;
    if !listed.success {
        return Err(failure(&listed));
    }
    let worktrees = GitWorktree::parse_list(&listed.stdout);
    if worktrees
        .iter()
        .any(|tree| tree.branch.as_deref() == Some(branch.as_str()))
    {
        return Err(format!(
            "{branch} is already checked out in another worktree."
        ));
    }
    let main = worktrees
        .first()
        .map_or_else(|| root.clone(), |tree| PathBuf::from(&tree.path));
    let mut folder = configured_worktree_folder(&main, &branch, directory, home)?;
    if tokio::fs::try_exists(&folder).await.unwrap_or(true) {
        // `feat/login` and `feat-login` flatten to one folder name. The branch
        // itself is free (checked above), so it gets a second folder of its own.
        let taken = folder;
        folder = alternative_worktree_folder(&taken, &branch);
        if tokio::fs::try_exists(&folder).await.unwrap_or(true) {
            return Err(format!("{} already exists.", taken.display()));
        }
    }
    if directory.is_none() {
        ignore_sovra_folder(&main).await?;
    }
    let target = folder.to_string_lossy().into_owned();
    let output = git(
        dir,
        &["worktree", "add", "-b", &branch, "--", &target],
        SLOW,
    )
    .await?;
    if !output.success {
        return Err(failure(&output));
    }
    let folder = tokio::fs::canonicalize(folder).await.map_err(|error| {
        format!("The worktree was created but its path could not be resolved: {error}")
    })?;
    // git prints resolved paths (`/private/var` on macOS), so resolve before comparing.
    let resolved = tokio::fs::canonicalize(dir)
        .await
        .unwrap_or_else(|_| dir.to_path_buf());
    let inner = resolved.strip_prefix(&root).unwrap_or(Path::new(""));
    let session_folder = folder.join(inner);
    Ok(CreatedWorktree {
        folder: if tokio::fs::try_exists(&session_folder)
            .await
            .unwrap_or(false)
        {
            session_folder
        } else {
            folder.clone()
        },
        root: folder,
    })
}

/// Why an agent has no copy of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CopyError {
    /// A rule says no; it has its own words.
    No(NoCopy),
    /// Sovra's own plain sentence about what to do.
    Said(String),
    /// git failed. Its words are for the log: a person is told what to do instead.
    Tool(String),
    /// Saving a starting point failed part way and was undone. git's words, for
    /// the log.
    NotSaved(String),
}

impl CopyError {
    /// What the person is told. git's own words are logged, never shown.
    pub(super) fn words(&self) -> String {
        match self {
            Self::No(rule) => rule.words(),
            Self::Said(words) => words.clone(),
            Self::Tool(said) => {
                tracing::warn!(git = %said, "a session's own copy could not be made");
                starting_point::COPY_FAILED.to_owned()
            }
            Self::NotSaved(said) => {
                tracing::warn!(git = %said, "a starting point could not be saved; it was undone");
                starting_point::SAVE_FAILED.to_owned()
            }
        }
    }
}

/// Whether an agent can be given its own copy of `dir` as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CopyState {
    Ready,
    /// Nothing is saved to copy from. `files` would be saved as the starting point;
    /// `history` is whether the folder already keeps a (still empty) history.
    NeedsStartingPoint {
        files: usize,
        history: bool,
        /// Files that look private and would be left out.
        private: usize,
        /// Files that hold something that looks like a password or key: left out too,
        /// unless the person chooses one. Not counted in `files`.
        secret: Vec<String>,
    },
}

/// Looks at `dir` (a resolved path) without changing anything in it. A folder that
/// is part of another project is copied with that project when it has something
/// saved, and refused when it has not: a starting point made here would save all of
/// that project, which nobody asked for.
pub(super) async fn copy_state(dir: &Path, home: Option<&Path>) -> Result<CopyState, CopyError> {
    let top = git(dir, &["rev-parse", "--show-toplevel"], QUICK)
        .await
        .map_err(CopyError::Tool)?;
    let history = if top.success {
        let saved = git(dir, &["rev-parse", "--verify", "--quiet", "HEAD"], QUICK)
            .await
            .map_err(CopyError::Tool)?
            .success;
        if saved {
            return Ok(CopyState::Ready);
        }
        let root = PathBuf::from(top.stdout.trim());
        let root = tokio::fs::canonicalize(&root).await.unwrap_or(root);
        if root != dir {
            let project = root
                .file_name()
                .map_or_else(|| root.to_string_lossy(), |name| name.to_string_lossy())
                .into_owned();
            return Err(CopyError::No(NoCopy::InsideAnotherProject { project }));
        }
        true
    } else if not_a_repository(&top) {
        false
    } else {
        return Err(CopyError::Tool(failure(&top)));
    };
    let home = match home {
        Some(home) => tokio::fs::canonicalize(home).await.ok(),
        None => None,
    };
    if starting_point::not_a_project(dir, home.as_deref()) {
        return Err(CopyError::No(NoCopy::NotAProject));
    }
    let measured = measure(dir, history).await.map_err(CopyError::Tool)?;
    starting_point::within_limits(measured.files, measured.bytes).map_err(CopyError::No)?;
    if measured.nested {
        // Checked before anything is written: git would save such a folder as a
        // bare link, and every agent's copy would hold an empty folder there.
        return Err(CopyError::No(NoCopy::HoldsOtherProjects));
    }
    let private = count_private(dir, history).await.map_err(CopyError::Tool)?;
    // Last, since it reads the files: a folder that is refused is not read at all.
    let secret = secrets::on_disk(dir, measured.paths)
        .await
        .map_err(CopyError::Tool)?;
    Ok(CopyState::NeedsStartingPoint {
        files: measured.files.saturating_sub(secret.len()),
        history,
        private,
        secret,
    })
}

/// What [`measure`] found.
struct Measured {
    files: usize,
    /// Those files, from the top of the folder.
    paths: Vec<String>,
    bytes: u64,
    /// A folder in it keeps a history of its own.
    nested: bool,
}

/// An empty history kept elsewhere, through which a folder that has none is
/// listed: nothing is written into the folder before the person has said yes.
async fn scratch_store() -> Result<tempfile::TempDir, String> {
    let scratch = tokio::task::spawn_blocking(tempfile::tempdir)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("Could not make a temporary folder: {error}"))?;
    let made = git(scratch.path(), &["init", "--quiet"], QUICK).await?;
    if !made.success {
        return Err(failure(&made));
    }
    Ok(scratch)
}

/// `--exclude=` arguments that leave out what looks private.
fn private_excludes() -> Vec<String> {
    starting_point::PRIVATE
        .iter()
        .map(|pattern| format!("--exclude={pattern}"))
        .collect()
}

/// The most private files counted for the question; more reads as this many.
const MAX_PRIVATE_COUNTED: usize = 10_000;

/// How many files a starting point of `dir` would leave out because they look
/// private ([`starting_point::PRIVATE`]).
async fn count_private(dir: &Path, history: bool) -> Result<usize, String> {
    let scratch = if history {
        None
    } else {
        Some(scratch_store().await?)
    };
    let store = scratch
        .as_ref()
        .map(|scratch| scratch.path().join(".git").to_string_lossy().into_owned());
    let tree = dir.to_string_lossy().into_owned();
    let env: Vec<(&str, &str)> = match &store {
        Some(store) => vec![("GIT_DIR", store), ("GIT_WORK_TREE", &tree)],
        None => Vec::new(),
    };
    let excludes = private_excludes();
    // Only what these names leave out, among files nobody has added yet.
    let mut args = vec!["ls-files", "--others", "--ignored", "-z"];
    args.extend(excludes.iter().map(String::as_str));
    args.extend(["--", EVERYTHING, COMPILED]);
    args.extend(THROWAWAY);
    let (send, mut batches) = tokio::sync::mpsc::channel::<Vec<String>>(4);
    let listing = git_env_records(dir, &env, &args, SLOW, 512, send);
    let counting = async {
        let mut count = 0usize;
        while let Some(batch) = batches.recv().await {
            count += batch.len();
            if count >= MAX_PRIVATE_COUNTED {
                batches.close();
                return (MAX_PRIVATE_COUNTED, true);
            }
        }
        (count, false)
    };
    let (listed, (count, over)) = tokio::join!(listing, counting);
    if !over {
        let (success, stderr) = listed?;
        if !success {
            return Err(stderr.chars().take(MAX_ERROR_CHARS).collect());
        }
    }
    Ok(count)
}

/// What a starting point of `dir` would hold: how many files and how many bytes.
/// It leaves out what the project's own ignore files leave out and what tools make
/// again ([`THROWAWAY`]). Counting stops once a limit is passed, so a huge folder
/// costs no more than one at the limit.
async fn measure(dir: &Path, history: bool) -> Result<Measured, String> {
    let scratch = if history {
        None
    } else {
        Some(scratch_store().await?)
    };
    let store = scratch
        .as_ref()
        .map(|scratch| scratch.path().join(".git").to_string_lossy().into_owned());
    let tree = dir.to_string_lossy().into_owned();
    let env: Vec<(&str, &str)> = match &store {
        Some(store) => vec![("GIT_DIR", store), ("GIT_WORK_TREE", &tree)],
        None => Vec::new(),
    };
    let excludes = private_excludes();
    let mut args = vec!["ls-files", "--others", "--exclude-standard", "-z"];
    // What looks private is left out of the count as it is left out of the save.
    args.extend(excludes.iter().map(String::as_str));
    if history {
        // Files the person already added themselves are part of it too.
        args.push("--cached");
    }
    args.extend(["--", EVERYTHING, COMPILED]);
    args.extend(THROWAWAY);
    let (send, mut batches) = tokio::sync::mpsc::channel::<Vec<String>>(4);
    let listing = git_env_records(dir, &env, &args, SLOW, 512, send);
    let counting = async {
        let (mut paths, mut bytes, mut nested) = (Vec::new(), 0u64, false);
        while let Some(mut batch) = batches.recv().await {
            // A folder with a history of its own is listed as one entry.
            let listed = batch.len();
            batch.retain(|path| !path.ends_with('/'));
            nested |= batch.len() < listed;
            let folder = dir.to_path_buf();
            let (batch, size) = tokio::task::spawn_blocking(move || {
                let size = batch.iter().fold(0u64, |size, path| {
                    let length =
                        std::fs::symlink_metadata(folder.join(path)).map_or(0, |meta| meta.len());
                    size.saturating_add(length)
                });
                (batch, size)
            })
            .await
            .map_err(|error| error.to_string())?;
            paths.extend(batch);
            bytes = bytes.saturating_add(size);
            if starting_point::within_limits(paths.len(), bytes).is_err() {
                // Enough is known: git is told nobody wants the rest.
                batches.close();
                return Ok::<_, String>((paths, bytes, nested, true));
            }
        }
        Ok((paths, bytes, nested, false))
    };
    let (listed, counted) = tokio::join!(listing, counting);
    let (paths, bytes, nested, over) = counted?;
    if !over {
        let (success, stderr) = listed?;
        if !success {
            return Err(stderr.chars().take(MAX_ERROR_CHARS).collect());
        }
    }
    Ok(Measured {
        files: paths.len(),
        paths,
        bytes,
        nested,
    })
}

/// What [`save_starting_point`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StartSaved {
    /// So many files are saved now.
    Now(usize),
    /// The folder had a starting point already.
    Before,
    /// Nothing was saved: the folder holds something that looks like a password or
    /// key in a file the person was not asked about. What to ask now.
    AskAgain {
        files: usize,
        private: usize,
        secret: Vec<String>,
    },
}

/// Saves the starting point of `dir` the person `agreed` to: a history when the
/// folder keeps none, then everything [`measure`] counted as its first saved state.
/// Everything is checked again first, since the folder may have changed since it
/// was asked about, and what git took in is looked at once more before it is saved.
///
/// A save that fails part way is undone ([`CopyError::NotSaved`]): the folder is
/// left as it was, with no history it did not have before.
pub(super) async fn save_starting_point(
    dir: &Path,
    home: Option<&Path>,
    agreed: &Agreed,
) -> Result<StartSaved, CopyError> {
    let CopyState::NeedsStartingPoint {
        files,
        history,
        private,
        mut secret,
    } = copy_state(dir, home).await?
    else {
        return Ok(StartSaved::Before);
    };
    if !agreed.covers(&secret) {
        return Ok(StartSaved::AskAgain {
            files,
            private,
            secret,
        });
    }
    let undo = Undo::before(dir, history).await;
    match write_starting_point(dir, history, agreed).await {
        Ok(Written::Saved(files)) => Ok(StartSaved::Now(files)),
        Ok(Written::Secret(found)) => {
            undo.run(dir).await;
            let shown = files + secret.len();
            secret.extend(found);
            secret.sort();
            secret.dedup();
            Ok(StartSaved::AskAgain {
                files: shown.saturating_sub(secret.len()),
                private,
                secret,
            })
        }
        Err(said) => {
            undo.run(dir).await;
            Err(CopyError::NotSaved(said))
        }
    }
}

/// What [`write_starting_point`] came to.
enum Written {
    Saved(usize),
    /// Not saved, because of what is in these files. The caller puts the folder back.
    Secret(Vec<String>),
}

/// A hooks folder that does not exist: a starting point is not the person's own
/// save, so their checks for those do not run on it.
const NO_HOOKS: &str = "core.hooksPath=.git/sovra-no-hooks";
/// Heads the names Sovra adds to a project's own list of what is never saved.
const PRIVATE_HEADING: &str =
    "# Sovra: files that look private are never saved in this project's history.";
/// Heads the files Sovra adds to that list for what is in them.
const SECRET_HEADING: &str = "# Sovra: these files held something that looked like a password or key. Remove a line to have its file saved.";

async fn write_starting_point(
    dir: &Path,
    history: bool,
    agreed: &Agreed,
) -> Result<Written, String> {
    let run = |args: Vec<&'static str>| async move {
        let output = git(dir, &args, SLOW).await?;
        if output.success {
            Ok(())
        } else {
            Err(failure(&output))
        }
    };
    if !history {
        run(vec!["init", "--quiet"]).await?;
    }
    leave_out_private(dir, &agreed.left_out).await?;
    let mut add = vec!["add", "--all", "--", EVERYTHING, COMPILED];
    add.extend(THROWAWAY);
    run(add).await?;
    // The person may have added one of them before, or their own list may keep it in.
    take_out(dir, &agreed.left_out).await?;
    let tree = write_tree(dir, &[]).await?;
    let found = agreed.not_included(secrets::in_state(dir, &tree).await?);
    if !found.is_empty() {
        return Ok(Written::Secret(found));
    }
    let files = git_records(
        dir,
        &["ls-tree", "-r", "-z", "--name-only", "--full-tree", &tree],
        0,
    )
    .await?
    .len();
    // Someone who never used git has told it no name, and it saves nothing without
    // one. Sovra's own is used for this save, and kept for this project only once
    // the save has worked.
    let mut unknown = Vec::new();
    for (key, value) in [
        ("user.name", starting_point::SAVED_BY.0),
        ("user.email", starting_point::SAVED_BY.1),
    ] {
        let known = git(dir, &["config", key], QUICK).await?;
        if !known.success || known.stdout.trim().is_empty() {
            unknown.push((key, value));
        }
    }
    let named: Vec<String> = unknown
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    // An empty folder is a starting point too: a new project begins that way.
    save_tree(dir, &tree, None, starting_point::NOTE, &named).await?;
    for (key, value) in unknown {
        // Later saves of an agent's work need a name too.
        let set = git(dir, &["config", "--local", key, value], QUICK).await?;
        if !set.success {
            tracing::warn!(key, "a name for later saves could not be kept");
        }
    }
    Ok(Written::Saved(files))
}

/// Takes `files` out of what git has taken in, leaving the files themselves alone.
async fn take_out(dir: &Path, files: &[String]) -> Result<(), String> {
    for files in files.chunks(MAX_NAMED_FILES) {
        let paths: Vec<String> = files.iter().map(|path| top_literal(path)).collect();
        let mut args = vec![
            "rm",
            "--cached",
            "--quiet",
            "--force",
            "--ignore-unmatch",
            "--",
        ];
        args.extend(paths.iter().map(String::as_str));
        let taken = git(dir, &args, SLOW).await?;
        if !taken.success {
            return Err(failure(&taken));
        }
    }
    Ok(())
}

/// Where the project keeps its own list of what is never saved: beside its history,
/// not in the folder.
async fn left_out_list(dir: &Path) -> Result<PathBuf, String> {
    let asked = git(
        dir,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
        QUICK,
    )
    .await?;
    if !asked.success {
        return Err(failure(&asked));
    }
    Ok(PathBuf::from(asked.stdout.trim()))
}

/// Adds [`starting_point::PRIVATE`] and the files in `secret` to the project's own
/// list of what is never saved, so neither the starting point nor any later save of
/// an agent's work holds them.
async fn leave_out_private(dir: &Path, secret: &[String]) -> Result<(), String> {
    let path = left_out_list(dir).await?;
    let mut list = match tokio::fs::read_to_string(&path).await {
        Ok(list) => list,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        // The person's own list is never replaced by one that could not be read.
        Err(error) => return Err(error.to_string()),
    };
    let named = if list.contains(PRIVATE_HEADING) {
        Vec::new()
    } else {
        starting_point::PRIVATE
            .iter()
            .copied()
            .map(str::to_owned)
            .collect()
    };
    let known: std::collections::HashSet<&str> = list.lines().collect();
    let secret: Vec<String> = secret
        .iter()
        .map(|path| leave_out_line(path))
        .filter(|line| !known.contains(line.as_str()))
        .collect();
    for (heading, lines) in [(PRIVATE_HEADING, named), (SECRET_HEADING, secret)] {
        if lines.is_empty() {
            continue;
        }
        if !list.is_empty() && !list.ends_with('\n') {
            list.push('\n');
        }
        for line in std::iter::once(heading).chain(lines.iter().map(String::as_str)) {
            list.push_str(line);
            list.push('\n');
        }
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| error.to_string())?;
    }
    tokio::fs::write(&path, list)
        .await
        .map_err(|error| error.to_string())
}

/// How to put a folder back when saving its starting point fails part way.
enum Undo {
    /// The folder had no history: the one just made is removed again. Only when
    /// there was no `.git` in it at all before, so nothing of the person's goes.
    RemoveHistory,
    /// The folder had an empty history: what the person had added themselves, and
    /// their list of what is never saved, are put back as they were.
    Restore(Vec<Kept>),
    /// Nothing can safely be put back.
    Nothing,
}

/// A file of the project's history as it was; `None` when there was none.
struct Kept {
    path: PathBuf,
    before: Option<Vec<u8>>,
}

impl Kept {
    async fn of(path: PathBuf) -> Result<Self, std::io::Error> {
        let before = match tokio::fs::read(&path).await {
            Ok(before) => Some(before),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self { path, before })
    }

    async fn put_back(self) -> Result<(), std::io::Error> {
        match self.before {
            Some(before) => tokio::fs::write(self.path, before).await,
            None => match tokio::fs::remove_file(self.path).await {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                Ok(()) | Err(_) => Ok(()),
            },
        }
    }
}

impl Undo {
    async fn before(dir: &Path, history: bool) -> Self {
        if !history {
            return match tokio::fs::symlink_metadata(dir.join(".git")).await {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::RemoveHistory,
                Ok(_) | Err(_) => Self::Nothing,
            };
        }
        let asked = git(
            dir,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            QUICK,
        )
        .await;
        let index = match asked {
            Ok(output) if output.success => PathBuf::from(output.stdout.trim()),
            Ok(_) | Err(_) => return Self::Nothing,
        };
        let Ok(list) = left_out_list(dir).await else {
            return Self::Nothing;
        };
        match (Kept::of(index).await, Kept::of(list).await) {
            (Ok(index), Ok(list)) => Self::Restore(vec![index, list]),
            (Ok(index), Err(_)) => Self::Restore(vec![index]),
            (Err(_), _) => Self::Nothing,
        }
    }

    async fn run(self, dir: &Path) {
        let undone = match self {
            Self::RemoveHistory => tokio::fs::remove_dir_all(dir.join(".git")).await,
            Self::Restore(files) => {
                let mut undone = Ok(());
                for file in files {
                    undone = undone.and(file.put_back().await);
                }
                undone
            }
            Self::Nothing => Ok(()),
        };
        if let Err(error) = undone {
            tracing::warn!(%error, "a starting point that failed could not be undone");
        }
    }
}

/// A new worktree for an agent, on `branch` or, when that name is taken, the first
/// free `branch-2`, `branch-3`….
pub(super) async fn new_agent_copy(
    dir: &Path,
    branch: &str,
    directory: Option<&str>,
    home: Option<&Path>,
) -> Result<CreatedWorktree, CopyError> {
    root(dir).await.map_err(CopyError::Tool)?;
    let head = git(dir, &["rev-parse", "--verify", "--quiet", "HEAD"], QUICK)
        .await
        .map_err(CopyError::Tool)?;
    if !head.success {
        return Err(CopyError::No(NoCopy::NothingSaved));
    }
    for number in 1..=MAX_SAME_NAME {
        let name = if number == 1 {
            branch.to_owned()
        } else {
            format!("{branch}-{number}")
        };
        let taken = git(
            dir,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{name}"),
            ],
            QUICK,
        )
        .await
        .map_err(CopyError::Tool)?;
        if !taken.success {
            return new_worktree_at(dir, &name, directory, home)
                .await
                .map_err(|said| {
                    if said == OLD_GIT {
                        CopyError::Said(said)
                    } else {
                        CopyError::Tool(said)
                    }
                });
        }
    }
    Err(CopyError::Said(format!(
        "{MAX_SAME_NAME} sessions were already started with these words. Word the request differently."
    )))
}

/// Why [`bring_in`] did not bring a copy's work in. The project was left as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NotBroughtIn {
    /// The project changed the same lines of these files (from the top of the
    /// project's repository) since the copy was made. `branches` are those of the
    /// work in the project that did so, for naming its agents.
    Clash {
        files: Vec<String>,
        branches: Vec<String>,
    },
    /// The project folder has unsaved changes in these files, which this work
    /// changes too (from the top of the project's repository). `secret` are those
    /// whose changes add something that looks like a password or key.
    Unsaved {
        files: Vec<String>,
        secret: Vec<String>,
    },
    /// The work adds something that looks like a password or key in these files, and
    /// the person has not chosen to bring them in all the same.
    Secret { files: Vec<String> },
    /// Anything else, in words for the person.
    Said(String),
}

impl From<String> for NotBroughtIn {
    fn from(said: String) -> Self {
        Self::Said(said)
    }
}

/// Files named in a [`NotBroughtIn`]; the card names a few and counts the rest.
const MAX_NAMED_FILES: usize = 200;
/// Commits looked through to find whose work a clash is with.
const MAX_CLASH_COMMITS: &str = "20";

/// Commits what is left in the copy at `folder`, then merges its branch into the one
/// checked out in `project`. Returns that branch. Whether the two join cleanly, and
/// whether files in the project are in the way, is worked out first without touching
/// the project, so a clash leaves it as it was. A merge that stops part way all the
/// same, now or in an earlier try that Sovra was closed during, is undone.
///
/// Everything the work would put into the project's history is looked at first. A file
/// that adds something that looks like a password or key stops it, unless the person
/// was asked and it is in `include`.
pub(super) async fn bring_in(
    folder: &Path,
    project: &Path,
    title: &str,
    include: &[String],
) -> Result<String, NotBroughtIn> {
    let copy = status(folder)
        .await
        .map_err(unread)?
        .ok_or("This session's own copy is not there any more.".to_owned())?;
    let branch = copy.branch.clone().ok_or(
        "This session's own copy is not on its own line of work any more, so there is nothing to bring in."
            .to_owned(),
    )?;
    let project_status = status(project)
        .await
        .map_err(unread)?
        .ok_or("The project folder can't be read as a project any more.".to_owned())?;
    let into = project_status.branch.clone().ok_or(
        "The project folder is not on a line of work Sovra can add to. Open it in a terminal and choose one first."
            .to_owned(),
    )?;
    if into == branch {
        return Err(NotBroughtIn::Said(
            "The project folder shows this session's own work already.".to_owned(),
        ));
    }
    let reference = format!("refs/heads/{branch}");
    let note = try_note(project).await.map_err(unread)?;
    // A merge already open in the project is the person's own, unless it is this very
    // work from an earlier try Sovra was closed during. Starting another would fail,
    // and undoing "ours" afterwards would throw away what they had settled.
    if merging(project).await.map_err(unread)? {
        return Err(undo_earlier_try(project, &note, &reference, &project_status).await);
    }
    // Committing would mark these settled and carry the conflict marks into the project.
    if copy.conflicted() {
        let files: Vec<&str> = copy
            .files
            .iter()
            .filter(|file| file.staged == FileState::Conflicted)
            .map(|file| file.path.as_str())
            .take(5)
            .collect();
        return Err(NotBroughtIn::Said(format!(
            "This session's copy still has files it was part way through fitting together: {}. Ask it to finish that, then bring its work in.",
            files.join(", ")
        )));
    }
    if !copy.files.is_empty() {
        let mut files = commit_work(folder, title, include).await.map_err(unread)?;
        if !files.is_empty() {
            // What it saved before is looked at too, so that one answer is enough.
            let saved = secrets::in_work(project, &reference)
                .await
                .map_err(unread)?;
            files.extend(not_in(saved, include));
            files.sort();
            files.dedup();
            return Err(NotBroughtIn::Secret { files });
        }
    }
    // From here on this exact step is meant, whatever is saved in the copy meanwhile.
    let tip = git(
        project,
        &["rev-parse", "--verify", "--quiet", &reference],
        QUICK,
    )
    .await
    .map_err(unread)?;
    if !tip.success {
        return Err(unread(failure(&tip)));
    }
    let tip = tip.stdout.trim().to_owned();
    let new = git(
        project,
        &["rev-list", "--count", &format!("HEAD..{tip}")],
        QUICK,
    )
    .await
    .map_err(unread)?;
    if !new.success {
        return Err(unread(failure(&new)));
    }
    if new.stdout.trim() == "0" {
        return Err(sovra_core::code::board::NOTHING_TO_BRING_IN
            .to_owned()
            .into());
    }
    let found = secrets::in_work(project, &tip).await.map_err(unread)?;
    let files = not_in(found, include);
    if !files.is_empty() {
        return Err(NotBroughtIn::Secret { files });
    }
    let tried = git(
        project,
        &["merge-tree", "--write-tree", "--name-only", "HEAD", &tip],
        SLOW,
    )
    .await
    .map_err(unread)?;
    if !tried.success {
        let files = clashing_files(&tried);
        if files.is_empty() {
            return Err(unread(failure(&tried)));
        }
        let branches = clash_branches(project, &reference, &files, &[&into, &branch]).await;
        return Err(NotBroughtIn::Clash { files, branches });
    }
    let tree = tried.stdout.lines().next().unwrap_or("").trim().to_owned();
    if tree.is_empty() {
        return Err(unread(failure(&tried)));
    }
    let fast_forward = git(
        project,
        &["merge-base", "--is-ancestor", "HEAD", &tip],
        QUICK,
    )
    .await
    .map_err(unread)?;
    if !fast_forward.success && !fast_forward.stderr.trim().is_empty() {
        return Err(unread(failure(&fast_forward)));
    }
    let way = in_the_way(project, &tree, fast_forward.success)
        .await
        .map_err(unread)?;
    if !way.private.is_empty() {
        return Err(NotBroughtIn::Said(bring_in::private_in_the_way(
            title,
            &way.private,
        )));
    }
    if !way.unsaved.is_empty() {
        let top = root(project).await.map_err(unread)?;
        let secret = secrets::unsaved(&top, &way.unsaved).await.map_err(unread)?;
        return Err(NotBroughtIn::Unsaved {
            files: way.unsaved,
            secret,
        });
    }
    // Only a merge Sovra itself began is ever undone by a later try (see
    // `undo_earlier_try`), so it is noted first.
    tokio::fs::write(&note, format!("{tip}\n{tree}\n"))
        .await
        .map_err(|error| unread(error.to_string()))?;
    let note_in_history = merge_note(&branch, &into);
    let merged = git(
        project,
        &[
            "merge",
            "--no-edit",
            "--no-autostash",
            "-m",
            &note_in_history,
            &tip,
        ],
        SLOW,
    )
    .await;
    let merged = match merged {
        Ok(merged) => merged,
        Err(said) => {
            // Stopped (too slow) or never started: undo whatever it began.
            tracing::warn!(git = %said, "bringing a session's work in did not finish");
            return Err(undo_part_way(project, &note).await);
        }
    };
    if !merged.success {
        // A hook or a file changed this instant can still stop it half way.
        tracing::warn!(git = %failure(&merged), "bringing a session's work in stopped part way");
        return Err(undo_part_way(project, &note).await);
    }
    let _ = tokio::fs::remove_file(&note).await;
    Ok(into)
}

/// What git itself would note for bringing `branch` into `into`. The exact step is
/// named to git, not the branch, so it cannot tell.
fn merge_note(branch: &str, into: &str) -> String {
    if matches!(into, "main" | "master") {
        format!("Merge branch '{branch}'")
    } else {
        format!("Merge branch '{branch}' into {into}")
    }
}

/// Git's own words for why the project or the copy could not be read go to the log;
/// the card gets a plain sentence. A Git too old for this is said as such.
fn unread(said: String) -> NotBroughtIn {
    if said == OLD_GIT {
        return NotBroughtIn::Said(said);
    }
    tracing::warn!(git = %said, "a session's work could not be brought in");
    NotBroughtIn::Said(bring_in::NOT_READ.to_owned())
}

/// Undoes a merge Sovra began just now that did not finish. When none was begun
/// (git refused before starting), nothing was changed and that is what is said.
async fn undo_part_way(project: &Path, note: &Path) -> NotBroughtIn {
    let outcome = match merging(project).await {
        Ok(false) => NotBroughtIn::Said(bring_in::NOT_STARTED.to_owned()),
        Ok(true) => match git(project, &["merge", "--abort"], SLOW).await {
            Ok(undone) if undone.success => NotBroughtIn::Said(bring_in::UNDONE.to_owned()),
            Ok(undone) => {
                tracing::warn!(git = %failure(&undone), "a half-done bring-in could not be undone");
                return NotBroughtIn::Said(bring_in::NOT_UNDONE.to_owned());
            }
            Err(said) => {
                tracing::warn!(git = %said, "a half-done bring-in could not be undone");
                return NotBroughtIn::Said(bring_in::NOT_UNDONE.to_owned());
            }
        },
        Err(said) => {
            tracing::warn!(git = %said, "whether a bring-in began could not be read");
            return NotBroughtIn::Said(bring_in::NOT_UNDONE.to_owned());
        }
    };
    // Kept while a half-done merge is still open, so the next try can undo it.
    let _ = tokio::fs::remove_file(note).await;
    outcome
}

/// Where Sovra notes the merge it is about to begin in `project`: the tip it brings in
/// and the joined result, one per line. In the project's own git folder (one per
/// worktree), so it is never part of the project's files.
async fn try_note(project: &Path) -> Result<PathBuf, String> {
    let dir = git(project, &["rev-parse", "--absolute-git-dir"], QUICK).await?;
    if !dir.success {
        return Err(failure(&dir));
    }
    Ok(PathBuf::from(dir.stdout.trim()).join("sovra-bring-in"))
}

/// Notes a merge as Sovra's own, as [`bring_in`] does before it begins one.
#[cfg(test)]
pub(super) async fn note_try(project: &Path, tip: &str, tree: &str) {
    let note = try_note(project).await.expect("a repository");
    tokio::fs::write(note, format!("{tip}\n{tree}\n"))
        .await
        .expect("written");
}

/// The project has a merge open. It is undone only when it is Sovra's own earlier try
/// at this very work (noted at `note` before it began), still exactly as Sovra left it:
/// nothing unsettled, and the staged result the clean join Sovra worked out. Anything
/// else is the person's and stays, with whatever they staged.
async fn undo_earlier_try(
    project: &Path,
    note: &Path,
    reference: &str,
    now: &GitStatus,
) -> NotBroughtIn {
    const THEIRS: &str = "Other work is part way into the project folder and isn't finished. Finish or cancel that there first, then bring this in.";
    if now.conflicted() {
        return NotBroughtIn::Said(THEIRS.to_owned());
    }
    let Ok(noted) = tokio::fs::read_to_string(note).await else {
        return NotBroughtIn::Said(THEIRS.to_owned());
    };
    let mut lines = noted.lines().map(str::trim);
    let (Some(noted_tip), Some(noted_tree)) = (lines.next(), lines.next()) else {
        return NotBroughtIn::Said(THEIRS.to_owned());
    };
    let ours = async {
        let open = git(
            project,
            &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"],
            QUICK,
        )
        .await?;
        let tip = git(
            project,
            &["rev-parse", "--verify", "--quiet", reference],
            QUICK,
        )
        .await?;
        // Writes the staged result as a tree, to compare; it changes no file.
        let staged = git(project, &["write-tree"], QUICK).await?;
        Ok::<_, String>(
            open.success
                && tip.success
                && staged.success
                && open.stdout.trim() == noted_tip
                && tip.stdout.trim() == noted_tip
                && staged.stdout.trim() == noted_tree,
        )
    };
    match ours.await {
        Ok(true) => {}
        Ok(false) => return NotBroughtIn::Said(THEIRS.to_owned()),
        Err(said) => return unread(said),
    }
    match git(project, &["merge", "--abort"], SLOW).await {
        Ok(undone) if undone.success => {
            let _ = tokio::fs::remove_file(note).await;
            NotBroughtIn::Said(bring_in::EARLIER_UNDONE.to_owned())
        }
        Ok(undone) => {
            tracing::warn!(git = %failure(&undone), "an earlier bring-in could not be undone");
            NotBroughtIn::Said(bring_in::NOT_UNDONE.to_owned())
        }
        Err(said) => {
            tracing::warn!(git = %said, "an earlier bring-in could not be undone");
            NotBroughtIn::Said(bring_in::NOT_UNDONE.to_owned())
        }
    }
}

/// Whether a merge is open in `dir`: begun and neither finished nor cancelled.
async fn merging(dir: &Path) -> Result<bool, String> {
    Ok(git(
        dir,
        &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"],
        QUICK,
    )
    .await?
    .success)
}

/// `merge-tree` prints the tree, then the files that conflict, then a blank line.
fn clashing_files(tried: &Output) -> Vec<String> {
    let mut files: Vec<String> = tried
        .stdout
        .lines()
        .skip(1)
        .take_while(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    files.dedup();
    files.truncate(MAX_NAMED_FILES);
    files
}

/// `:(top,literal)path`: a path from the top of the repository, taken as written.
fn top_literal(path: &str) -> String {
    format!(":(top,literal){path}")
}

/// The other branches on which the project's own changes to `files` since `reference`
/// left it were made: whose work, already in the project, the clash is with. A
/// branch that only took that work in (an agent that updated its copy from the
/// project) holds it too, but not on its own line, and is not named. Best effort: an
/// empty list only means nobody is named.
async fn clash_branches(
    project: &Path,
    reference: &str,
    files: &[String],
    leave_out: &[&str],
) -> Vec<String> {
    let Ok(base) = git(project, &["merge-base", "HEAD", reference], QUICK).await else {
        return Vec::new();
    };
    if !base.success {
        return Vec::new();
    }
    let base = base.stdout.trim().to_owned();
    let range = format!("{base}..HEAD");
    let paths: Vec<String> = files.iter().map(|path| top_literal(path)).collect();
    let mut args = vec![
        "log",
        "--format=%H",
        "--no-merges",
        "-n",
        MAX_CLASH_COMMITS,
        &range,
        "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    let Ok(log) = git(project, &args, QUICK).await else {
        return Vec::new();
    };
    let not_base = format!("^{base}");
    // Each branch's own line since `base`: the commits made on it, not merged into it.
    let mut own_lines: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut branches: Vec<String> = Vec::new();
    for commit in log.stdout.lines().filter(|line| !line.is_empty()) {
        let Ok(holding) = git(
            project,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "--contains",
                commit,
                "refs/heads/",
            ],
            QUICK,
        )
        .await
        else {
            continue;
        };
        for name in holding.stdout.lines().map(str::trim) {
            if name.is_empty()
                || leave_out.contains(&name)
                || branches.iter().any(|known| known == name)
            {
                continue;
            }
            if !own_lines.contains_key(name) {
                let full = format!("refs/heads/{name}");
                let line = match git(
                    project,
                    &["rev-list", "--first-parent", &full, &not_base],
                    QUICK,
                )
                .await
                {
                    Ok(line) if line.success => line
                        .stdout
                        .lines()
                        .map(str::trim)
                        .map(str::to_owned)
                        .collect(),
                    _ => Vec::new(),
                };
                own_lines.insert(name.to_owned(), line);
            }
            if own_lines
                .get(name)
                .is_some_and(|line| line.iter().any(|own| own == commit))
            {
                branches.push(name.to_owned());
            }
        }
    }
    branches
}

/// The project folder's unsaved files, each named from the top of its repository,
/// with every new file named on its own.
pub(super) async fn unsaved_files(project: &Path) -> Result<Vec<String>, String> {
    let output = git(
        project,
        &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
        QUICK,
    )
    .await?;
    if !output.success {
        return Err(failure(&output));
    }
    let mut files: Vec<String> = GitStatus::parse(&output.stdout)
        .files
        .into_iter()
        .flat_map(|file| std::iter::once(file.path).chain(file.original))
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

/// What in the project folder stops the work whose joined result is `tree` going in.
#[derive(Debug, Default)]
struct InTheWay {
    /// Unsaved files git would refuse to overwrite, or (when the work does not simply
    /// follow on from the project) anything staged, which stops git joining at all.
    /// **Save these changes** can save them.
    unsaved: Vec<String>,
    /// Files the project leaves out of its history (kept only on this computer) where
    /// the work adds files of the same names: git would replace them without asking.
    private: Vec<String>,
}

/// Finds what is [`InTheWay`] of bringing in the work whose joined result is `tree`.
/// `fast_forward` is whether the work simply follows on from the project.
async fn in_the_way(project: &Path, tree: &str, fast_forward: bool) -> Result<InTheWay, String> {
    let unsaved = unsaved_files(project).await?;
    let changed = git(
        project,
        &["diff", "--name-status", "--no-renames", "-z", "HEAD", tree],
        SLOW,
    )
    .await?;
    if !changed.success {
        return Err(failure(&changed));
    }
    let top = root(project).await?;
    let mut way = InTheWay::default();
    let mut fields = changed.stdout.split('\0');
    while let (Some(state), Some(path)) = (fields.next(), fields.next()) {
        if path.is_empty() {
            continue;
        }
        if unsaved.iter().any(|unsaved| unsaved == path) {
            way.unsaved.push(path.to_owned());
        } else if state == "A" && tokio::fs::symlink_metadata(top.join(path)).await.is_ok() {
            // New to the project's history yet already in its folder, and not listed
            // as unsaved: a file the project is set to leave out.
            way.private.push(path.to_owned());
        }
    }
    if !fast_forward {
        let staged = git(
            project,
            &[
                "diff",
                "--cached",
                "--name-only",
                "--no-renames",
                "-z",
                "HEAD",
            ],
            SLOW,
        )
        .await?;
        if !staged.success {
            return Err(failure(&staged));
        }
        for path in staged.stdout.split('\0').filter(|path| !path.is_empty()) {
            if !way.unsaved.iter().any(|known| known == path) {
                way.unsaved.push(path.to_owned());
            }
        }
        way.unsaved.sort();
    }
    way.unsaved.truncate(MAX_NAMED_FILES);
    way.private.truncate(MAX_NAMED_FILES);
    Ok(way)
}

/// What an agent in a copy should merge to have what the project folder holds now:
/// the branch it has checked out, or the commit itself when none is.
pub(super) async fn project_base(project: &Path) -> Result<String, String> {
    let branch = git(
        project,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        QUICK,
    )
    .await?;
    if branch.success && !branch.stdout.trim().is_empty() {
        return Ok(branch.stdout.trim().to_owned());
    }
    let head = git(
        project,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        QUICK,
    )
    .await?;
    if head.success && !head.stdout.trim().is_empty() {
        Ok(head.stdout.trim().to_owned())
    } else {
        Err(
            "The project has nothing saved yet, so there is nothing to bring into this copy."
                .to_owned(),
        )
    }
}

/// Whether the copy at `folder` was made before saved work its project at `project`
/// has now. `None` when that cannot be told (nothing saved in the project, or the
/// copy is not of it).
pub(super) async fn copy_behind(folder: &Path, project: &Path) -> Result<Option<bool>, String> {
    let head = git(
        project,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        QUICK,
    )
    .await?;
    if !head.success || head.stdout.trim().is_empty() {
        return Ok(None);
    }
    let check = git(
        folder,
        &["merge-base", "--is-ancestor", head.stdout.trim(), "HEAD"],
        QUICK,
    )
    .await?;
    Ok(if check.success {
        Some(false)
    } else if check.stderr.trim().is_empty() {
        // Answered "no" without an error: the project has what the copy has not.
        Some(true)
    } else {
        None
    })
}

/// Saves exactly `files` (from the top of the project's repository, each checked to
/// be unsaved by the caller) as one step of the project's own history, as
/// **Save these changes** promised. Whatever else is unsaved or already staged there
/// stays as it was. Returns how many files were saved.
///
/// `None`, with nothing saved: one of them adds something that looks like a password
/// or key and is not in `secret`, the files the person was told about. What is looked
/// at is what is saved, so a file that changes meanwhile does not slip through.
pub(super) async fn save_project_changes(
    project: &Path,
    files: &[String],
    secret: &[String],
) -> Result<Option<usize>, String> {
    let top = root(project).await?;
    for part_way in ["MERGE_HEAD", "CHERRY_PICK_HEAD"] {
        let open = git(&top, &["rev-parse", "--verify", "--quiet", part_way], QUICK).await?;
        if open.success {
            return Err(format!(
                "the project is part way through a change ({part_way})"
            ));
        }
    }
    let head = git(&top, &["rev-parse", "--verify", "--quiet", "HEAD"], QUICK).await?;
    if !head.success {
        return Err(failure(&head));
    }
    let head = head.stdout.trim().to_owned();
    // Put together in a list of its own, so that what the person has added themselves
    // stays as it is, also when nothing is saved in the end.
    let scratch = tokio::task::spawn_blocking(tempfile::tempdir)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("Could not make a temporary folder: {error}"))?;
    let list = scratch.path().join("index").to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", list.as_str())];
    let mut take = vec!["update-index", "--add", "--remove", "--replace", "--"];
    take.extend(files.iter().map(|path| path.trim_end_matches('/')));
    for args in [&["read-tree", head.as_str()][..], &take] {
        let done = git_with(&top, &env, args, SLOW).await?;
        if !done.success {
            return Err(failure(&done));
        }
    }
    let tree = write_tree(&top, &env).await?;
    let saved = git(&top, &["rev-parse", &format!("{head}^{{tree}}")], QUICK).await?;
    if saved.success && saved.stdout.trim() == tree {
        return Err("none of these files is different from what is saved".to_owned());
    }
    let found = secrets::in_change(&top, &head, &tree).await?;
    if !not_in(found, secret).is_empty() {
        return Ok(None);
    }
    let named = unknown_names(&top).await?;
    save_tree(&top, &tree, Some(&head), bring_in::SAVE_NOTE, &named).await?;
    // The project's own list follows for these files. They are saved whatever comes of it.
    let paths: Vec<String> = files.iter().map(|path| top_literal(path)).collect();
    let mut follow = vec!["reset", "--quiet", "HEAD", "--"];
    follow.extend(paths.iter().map(String::as_str));
    match git(&top, &follow, SLOW).await {
        Ok(followed) if followed.success => {}
        Ok(followed) => {
            tracing::warn!(git = %failure(&followed), "the saved files still show as changed");
        }
        Err(said) => tracing::warn!(git = %said, "the saved files still show as changed"),
    }
    Ok(Some(files.len()))
}

/// `user.name=…` and `user.email=…` for whichever of the two this repository
/// has no value for: git saves nothing without them.
async fn unknown_names(dir: &Path) -> Result<Vec<String>, String> {
    let mut unknown = Vec::new();
    for (key, value) in [
        ("user.name", starting_point::SAVED_BY.0),
        ("user.email", starting_point::SAVED_BY.1),
    ] {
        let known = git(dir, &["config", key], QUICK).await?;
        if !known.success || known.stdout.trim().is_empty() {
            unknown.push(format!("{key}={value}"));
        }
    }
    Ok(unknown)
}

/// Removes the Sovra-made worktree holding `folder`. Never forced: git refuses while
/// it has uncommitted or untracked files, so no work is lost. The branch stays.
#[cfg(test)]
pub(super) async fn remove_worktree(folder: &Path) -> Result<(), String> {
    remove_owned_worktree(folder, None).await
}

pub(super) async fn remove_owned_worktree(
    folder: &Path,
    owned_root: Option<&str>,
) -> Result<(), String> {
    let tree = match owned_root {
        Some(root) if sovra_core::code::valid_worktree_root(&folder.to_string_lossy(), root) => {
            PathBuf::from(root)
        }
        Some(_) => return Err("The saved worktree ownership is invalid.".into()),
        None => {
            sovra_worktree(folder)
                .ok_or("This session isn't in a worktree Sovra created.")?
                .1
        }
    };
    let tree = tokio::fs::canonicalize(tree)
        .await
        .map_err(|_| "The worktree folder is unavailable.")?;
    let listed = git(folder, &["worktree", "list", "--porcelain", "-z"], QUICK).await?;
    if !listed.success {
        return Err(failure(&listed));
    }
    let worktrees = GitWorktree::parse_list(&listed.stdout);
    let main = worktrees
        .first()
        .map(|item| PathBuf::from(&item.path))
        .ok_or("The main repository is unavailable.")?;
    if tree == main
        || !worktrees
            .iter()
            .skip(1)
            .any(|item| Path::new(&item.path) == tree)
    {
        return Err(
            "The saved folder is not a registered linked worktree of this repository.".into(),
        );
    }
    let target = tree.to_string_lossy().into_owned();
    // Run from the main repository: a worktree cannot remove itself.
    // Git refuses when anything is uncommitted; what tools left behind is no reason to.
    let mut args = vec!["worktree", "remove"];
    if only_throwaway(&tree).await? {
        args.push("--force");
    }
    args.extend(["--", &target]);
    let output = git(&main, &args, SLOW).await?;
    if output.success {
        Ok(())
    } else {
        Err(failure(&output))
    }
}

/// Keeps `.sovra/` out of the project's status without editing the user's
/// `.gitignore`: an ignore file inside the folder that ignores everything.
async fn ignore_sovra_folder(main: &Path) -> Result<(), String> {
    let sovra = main.join(".sovra");
    tokio::fs::create_dir_all(&sovra)
        .await
        .map_err(|error| format!("Could not create {}: {error}", sovra.display()))?;
    let ignore = sovra.join(".gitignore");
    if tokio::fs::try_exists(&ignore).await.unwrap_or(false) {
        return Ok(());
    }
    tokio::fs::write(&ignore, "# Sovra's own files.\n*\n")
        .await
        .map_err(|error| format!("Could not write {}: {error}", ignore.display()))
}

#[cfg(test)]
mod secrets_tests;
#[cfg(test)]
pub(super) mod tests;
