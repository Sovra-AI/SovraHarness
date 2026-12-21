//! Runs the `git` CLI for a Code session: status, commit, branch switch and new
//! worktrees. Arguments go straight to `git` (never through a shell), prompts are
//! off, output is bounded and the whole process group ends on timeout or drop.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sovra_core::code::starting_point::{self, NoCopy};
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
                    .read_until(0, &mut record)
                    .await
                    .map_err(|error| error.to_string())?;
                if read == 0 {
                    if !pending.is_empty() {
                        let _ = batches.send(pending).await;
                    }
                    return Ok::<_, String>(());
                }
                if record.last() == Some(&0) {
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
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .envs(env.iter().copied())
        .stdin(std::process::Stdio::null())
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
    // Own copies use `worktree list -z` (Git 2.36) and `merge-tree --write-tree`
    // (2.38). An older Git answers with its usage text, which tells a person nothing.
    let unknown = ["unknown switch", "unknown option", "usage: git merge-tree"];
    if unknown.iter().any(|sign| output.stderr.contains(sign)) {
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

fn not_a_repository(output: &Output) -> bool {
    output.stderr.contains("not a git repository")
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

/// The files in the copy at `folder` that the project it was copied from does not
/// have: what is changed and not saved there, and what its branch holds since it
/// left the project's. Relative to `folder`, at most `max`. `None` when the copy
/// is not a git folder any more.
pub(super) async fn copy_changes(
    folder: &Path,
    project: &Path,
    max: usize,
) -> Result<Option<Vec<String>>, String> {
    let Some(copy) = status(folder).await? else {
        return Ok(None);
    };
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
        .into_iter()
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
    Ok(Some(files))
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
/// is only that.
async fn commit_work(dir: &Path, message: &str) -> Result<(), String> {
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
        return Ok(());
    }
    commit_staged(dir, message).await.map(drop)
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
                tracing::warn!(git = %said, "an agent's own copy could not be made");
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CopyState {
    Ready,
    /// Nothing is saved to copy from. `files` would be saved as the starting point;
    /// `history` is whether the folder already keeps a (still empty) history.
    NeedsStartingPoint {
        files: usize,
        history: bool,
        /// Files that look private and would be left out.
        private: usize,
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
    Ok(CopyState::NeedsStartingPoint {
        files: measured.files,
        history,
        private,
    })
}

/// What [`measure`] found.
struct Measured {
    files: usize,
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
        let (mut files, mut bytes, mut nested) = (0usize, 0u64, false);
        while let Some(batch) = batches.recv().await {
            // A folder with a history of its own is listed as one entry.
            nested |= batch.iter().any(|path| path.ends_with('/'));
            let folder = dir.to_path_buf();
            let (count, size) = tokio::task::spawn_blocking(move || {
                batch.iter().filter(|path| !path.ends_with('/')).fold(
                    (0usize, 0u64),
                    |(count, size), path| {
                        let length = std::fs::symlink_metadata(folder.join(path))
                            .map_or(0, |meta| meta.len());
                        (count + 1, size.saturating_add(length))
                    },
                )
            })
            .await
            .unwrap_or_default();
            files += count;
            bytes = bytes.saturating_add(size);
            if starting_point::within_limits(files, bytes).is_err() {
                // Enough is known: git is told nobody wants the rest.
                batches.close();
                return (files, bytes, nested, true);
            }
        }
        (files, bytes, nested, false)
    };
    let (listed, (files, bytes, nested, over)) = tokio::join!(listing, counting);
    if !over {
        let (success, stderr) = listed?;
        if !success {
            return Err(stderr.chars().take(MAX_ERROR_CHARS).collect());
        }
    }
    Ok(Measured {
        files,
        bytes,
        nested,
    })
}

/// Saves the starting point of `dir` the person agreed to: a history when the
/// folder keeps none, then everything [`measure`] counted as its first saved state.
/// Everything is checked again first, since the folder may have changed since it
/// was asked about. Returns how many files were saved; `None` when the folder had
/// a starting point already.
///
/// A save that fails part way is undone ([`CopyError::NotSaved`]): the folder is
/// left as it was, with no history it did not have before.
pub(super) async fn save_starting_point(
    dir: &Path,
    home: Option<&Path>,
) -> Result<Option<usize>, CopyError> {
    let CopyState::NeedsStartingPoint { files, history, .. } = copy_state(dir, home).await? else {
        return Ok(None);
    };
    let undo = Undo::before(dir, history).await;
    match write_starting_point(dir, history).await {
        Ok(()) => Ok(Some(files)),
        Err(said) => {
            undo.run(dir).await;
            Err(CopyError::NotSaved(said))
        }
    }
}

/// A hooks folder that does not exist: a starting point is not the person's own
/// save, so their checks for those do not run on it.
const NO_HOOKS: &str = "core.hooksPath=.git/sovra-no-hooks";
/// Heads the names Sovra adds to a project's own list of what is never saved.
const PRIVATE_HEADING: &str =
    "# Sovra: files that look private are never saved in this project's history.";

async fn write_starting_point(dir: &Path, history: bool) -> Result<(), String> {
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
    leave_out_private(dir).await?;
    let mut add = vec!["add", "--all", "--", EVERYTHING, COMPILED];
    add.extend(THROWAWAY);
    run(add).await?;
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
    // The person's settings for their own saves (a signing key, checks to run
    // first) must not be able to stop this one.
    let mut commit = vec!["-c", "commit.gpgsign=false", "-c", NO_HOOKS];
    for name in &named {
        commit.extend(["-c", name.as_str()]);
    }
    // An empty folder is a starting point too: a new project begins that way.
    commit.extend([
        "commit",
        "--quiet",
        "--no-verify",
        "--allow-empty",
        "-m",
        starting_point::NOTE,
    ]);
    let committed = git(dir, &commit, SLOW).await?;
    if !committed.success {
        return Err(failure(&committed));
    }
    for (key, value) in unknown {
        // Later saves of an agent's work need a name too.
        let set = git(dir, &["config", "--local", key, value], QUICK).await?;
        if !set.success {
            tracing::warn!(key, "a name for later saves could not be kept");
        }
    }
    Ok(())
}

/// Adds [`starting_point::PRIVATE`] to the project's own list of what is never
/// saved (the one kept beside its history, not a file in the folder), so neither
/// the starting point nor any later save of an agent's work holds them.
async fn leave_out_private(dir: &Path) -> Result<(), String> {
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
    let path = PathBuf::from(asked.stdout.trim());
    let mut list = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    if list.contains(PRIVATE_HEADING) {
        return Ok(());
    }
    if !list.is_empty() && !list.ends_with('\n') {
        list.push('\n');
    }
    list.push_str(PRIVATE_HEADING);
    list.push('\n');
    for pattern in starting_point::PRIVATE {
        list.push_str(pattern);
        list.push('\n');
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
    /// The folder had an empty history: what the person had added themselves is
    /// put back as it was (`None` when they had added nothing).
    RestoreAdded {
        index: PathBuf,
        before: Option<Vec<u8>>,
    },
    /// Nothing can safely be put back.
    Nothing,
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
        match asked {
            Ok(output) if output.success => {
                let index = PathBuf::from(output.stdout.trim());
                match tokio::fs::read(&index).await {
                    Ok(before) => Self::RestoreAdded {
                        index,
                        before: Some(before),
                    },
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        Self::RestoreAdded {
                            index,
                            before: None,
                        }
                    }
                    Err(_) => Self::Nothing,
                }
            }
            Ok(_) | Err(_) => Self::Nothing,
        }
    }

    async fn run(self, dir: &Path) {
        let undone = match self {
            Self::RemoveHistory => tokio::fs::remove_dir_all(dir.join(".git")).await,
            Self::RestoreAdded {
                index,
                before: Some(before),
            } => tokio::fs::write(index, before).await,
            Self::RestoreAdded {
                index,
                before: None,
            } => match tokio::fs::remove_file(index).await {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                Ok(()) | Err(_) => Ok(()),
            },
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
        "{MAX_SAME_NAME} agents were already started with these words. Word the request differently."
    )))
}

/// Commits what is left in the copy at `folder`, then merges its branch into the one
/// checked out in `project`. Returns that branch. Whether the two join cleanly is
/// worked out first, without touching the project, so a conflict leaves it as it was.
pub(super) async fn bring_in(folder: &Path, project: &Path, title: &str) -> Result<String, String> {
    let copy = status(folder)
        .await?
        .ok_or("This copy isn't a git folder any more.")?;
    let branch = copy
        .branch
        .clone()
        .ok_or("This copy has no branch checked out, so there is nothing to bring in.")?;
    let into = status(project)
        .await?
        .ok_or("The project isn't a git folder any more.")?
        .branch
        .ok_or("The project has no branch checked out. Switch to one first.")?;
    if into == branch {
        return Err("The project has this same branch checked out.".to_owned());
    }
    // A merge already open in the project is the person's own. Starting another would
    // fail, and undoing "ours" afterwards would throw away what they had settled.
    if merging(project).await? {
        return Err(
            "The project has a merge that isn't finished. Finish it or cancel it there, then bring this in."
                .to_owned(),
        );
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
        return Err(format!(
            "This copy has files still in conflict: {}. Ask its agent to settle them, then bring it in.",
            files.join(", ")
        ));
    }
    if !copy.files.is_empty() {
        commit_work(folder, title).await?;
    }
    let new = git(
        project,
        &["rev-list", "--count", &format!("HEAD..refs/heads/{branch}")],
        QUICK,
    )
    .await?;
    if !new.success {
        return Err(failure(&new));
    }
    if new.stdout.trim() == "0" {
        return Err(sovra_core::code::board::NOTHING_TO_BRING_IN.to_owned());
    }
    let reference = format!("refs/heads/{branch}");
    let tried = git(
        project,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "HEAD",
            &reference,
        ],
        SLOW,
    )
    .await?;
    if !tried.success {
        return Err(conflict_message(&tried, &into));
    }
    let merged = git(
        project,
        &["merge", "--no-edit", "--no-autostash", &reference],
        SLOW,
    )
    .await?;
    if !merged.success {
        let why = failure(&merged);
        // A hook or a file changed this instant can still stop it half way.
        if merging(project).await? {
            let undone = git(project, &["merge", "--abort"], SLOW).await?;
            if !undone.success {
                return Err(format!(
                    "{why}\nThe merge is unfinished in the project: {}",
                    failure(&undone)
                ));
            }
        }
        return Err(format!("The project was left as it was. {why}"));
    }
    Ok(into)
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
fn conflict_message(tried: &Output, into: &str) -> String {
    let files: Vec<&str> = tried
        .stdout
        .lines()
        .skip(1)
        .take_while(|line| !line.is_empty())
        .take(5)
        .collect();
    if files.is_empty() {
        return failure(tried);
    }
    format!(
        "This work and {into} changed the same lines in {}. Nothing was changed. Ask this agent to merge {into} into its branch and settle it, then bring it in.",
        files.join(", ")
    )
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
pub(super) mod tests;
