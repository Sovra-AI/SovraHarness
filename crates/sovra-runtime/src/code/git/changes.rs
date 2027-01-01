//! Counts what a session changed without reading the lines: `git diff --numstat`
//! and the list of new files. Reads only; nothing is staged, saved or fetched.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use sovra_core::code::changes::{
    Against, MAX_CHANGE_FILES, SessionChanges, count_lines, listing, parse_numstat,
};
use sovra_core::code::parse_name_status;

use super::{
    MAX_ERROR_CHARS, Output, QUICK, SLOW, failure, git, git_env_records, not_a_repository,
    read_text,
};

/// The options every comparison here shares. No renames, so a moved file is one
/// taken out and one added, as the review shows it; no outside diff program or
/// text converter, which a project's settings could otherwise name.
const COMPARE: [&str; 6] = [
    "diff",
    "-z",
    "--no-renames",
    "--no-ext-diff",
    "--no-textconv",
    "--relative",
];

/// What the session in `folder` changed. With `project` (the session works in its
/// own copy of it) the count is against the commit where the copy left the
/// project's branch, so work the copy saved is counted with what it has not;
/// otherwise against the folder's last save. Paths are relative to `folder`.
pub(in crate::code) async fn changes(
    folder: &Path,
    project: Option<&Path>,
) -> Result<SessionChanges, String> {
    let head = git(folder, &["rev-parse", "--verify", "--quiet", "HEAD"], QUICK).await?;
    if not_a_repository(&head) {
        return Ok(SessionChanges {
            against: Against::NoHistory,
            files: Vec::new(),
            more: 0,
            unsaved: 0,
        });
    }
    let has_head = head.success && !head.stdout.trim().is_empty();
    let fork = match project {
        Some(project) if has_head => fork_point(folder, project).await?,
        _ => None,
    };
    let (base, against) = match fork {
        Some((commit, branch)) => (Some(commit), Against::Project { branch }),
        None => (has_head.then(|| "HEAD".to_owned()), Against::LastSave),
    };

    let (counted, statuses) = match &base {
        Some(base) => (
            parse_numstat(&compare(folder, "--numstat", base).await?.stdout),
            parse_name_status(&compare(folder, "--name-status", base).await?.stdout),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let new = {
        let counted: HashSet<&str> = counted.iter().map(|file| file.path.as_str()).collect();
        // Nothing saved yet: what git follows is new as well.
        new_files(folder, base.is_none(), &counted).await?
    };
    // Against the copy's own last save everything listed is unsaved; against the
    // project, only what also differs from that save.
    let unsaved = match (&against, &base) {
        (Against::Project { .. }, Some(_)) => Some(
            compare(folder, "--name-only", "HEAD")
                .await?
                .stdout
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect::<BTreeSet<String>>(),
        ),
        _ => None,
    };

    let mut listed = listing(counted, &statuses, &new.named, new.more, unsaved.as_ref());
    // Only the new files that are listed are read, so a folder full of new files
    // costs no more than the limit. One git counted as taken out and that is there
    // again is read too: git counted none of its lines.
    let named: HashSet<&str> = new.named.iter().map(String::as_str).collect();
    for file in &mut listed.files {
        if named.contains(file.path.as_str()) {
            file.added = new_lines(&folder.join(&file.path)).await;
        }
    }
    Ok(SessionChanges {
        against,
        files: listed.files,
        more: listed.more,
        unsaved: listed.unsaved,
    })
}

/// The new files of a folder, which can be any number: a folder of downloaded
/// packages that nothing tells git to leave out holds tens of thousands.
struct NewFiles {
    /// The first [`MAX_CHANGE_FILES`] by path, and every one that is in `counted`.
    named: Vec<String>,
    /// How many more there are.
    more: usize,
}

/// Lists the files git does not follow yet (with `followed`, those it follows as
/// well), reading the list as it arrives and keeping only what an answer can
/// show. Holding the whole list would fail for a folder with a great many new
/// files, and the session would then have no count at all.
async fn new_files(
    folder: &Path,
    followed: bool,
    counted: &HashSet<&str>,
) -> Result<NewFiles, String> {
    let mut args = vec!["ls-files", "--others", "--exclude-standard", "-z"];
    if followed {
        args.push("--cached");
    }
    let (send, mut batches) = tokio::sync::mpsc::channel::<Vec<String>>(4);
    let listing = git_env_records(folder, &[], &args, SLOW, 512, send);
    let keeping = async {
        let mut first: BTreeSet<String> = BTreeSet::new();
        let mut again = Vec::new();
        let mut more = 0usize;
        while let Some(batch) = batches.recv().await {
            for path in batch {
                if counted.contains(path.as_str()) {
                    again.push(path);
                } else if first.len() < MAX_CHANGE_FILES {
                    first.insert(path);
                } else if first.last().is_some_and(|last| path < *last) {
                    if first.insert(path) {
                        first.pop_last();
                        more += 1;
                    }
                } else if first.last() != Some(&path) {
                    more += 1;
                }
            }
        }
        again.extend(first);
        NewFiles { named: again, more }
    };
    let (listed, new) = tokio::join!(listing, keeping);
    let (success, stderr) = listed?;
    if !success {
        return Err(stderr.trim().chars().take(MAX_ERROR_CHARS).collect());
    }
    Ok(new)
}

/// The lines of a new file; none for one too big to read, not text, or a link
/// (which may point outside the folder and is one line to git anyway).
async fn new_lines(path: &Path) -> usize {
    let is_file = tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|meta| meta.is_file());
    if !is_file {
        return 0;
    }
    match read_text(path).await {
        Some(text) if !text.contains('\0') => count_lines(&text),
        _ => 0,
    }
}

async fn compare(folder: &Path, what: &str, base: &str) -> Result<Output, String> {
    let mut args = COMPARE.to_vec();
    args.extend([what, base, "--"]);
    let output = git(folder, &args, SLOW).await?;
    if output.success {
        Ok(output)
    } else {
        Err(failure(&output))
    }
}

/// The commit where the copy at `folder` left its project, and the name of the
/// project's branch. `None` when that cannot be told (nothing saved in the
/// project, or the copy is of another repository): the count is then against the
/// copy's own last save.
///
/// The merge base is asked for by the commit the project's branch points at and
/// not by the branch's name, which a copy that is a separate clone would resolve
/// to its own branch of that name.
async fn fork_point(folder: &Path, project: &Path) -> Result<Option<(String, String)>, String> {
    let tip = git(
        project,
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        QUICK,
    )
    .await?;
    let tip = tip.stdout.trim().to_owned();
    if tip.is_empty() {
        return Ok(None);
    }
    let merged = git(folder, &["merge-base", "HEAD", &tip], QUICK).await?;
    let base = merged.stdout.trim().to_owned();
    if !merged.success || base.is_empty() {
        return Ok(None);
    }
    let branch = git(
        project,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        QUICK,
    )
    .await?;
    let branch = branch.stdout.trim();
    let branch = if branch.is_empty() {
        // No branch is checked out there: name the commit, shortly.
        tip.chars().take(7).collect()
    } else {
        branch.to_owned()
    };
    Ok(Some((base, branch)))
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
