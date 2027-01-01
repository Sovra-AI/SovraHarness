//! Pushes one branch to the place it is kept online, with the person's own git
//! sign-in. Only ever run as a step of a plan the owner pressed a button for
//! (`code/ship.rs`); nothing in Sovra pushes by itself. Never forces, never
//! pushes tags or any branch but the one checked out in the folder it is given.

use std::path::Path;
use std::time::Duration;

use sovra_core::code::ship;

use super::{QUICK, failure, git, git_with, status};

/// A push sends every new commit; allow more than a local command gets.
const PUSH_TIME: Duration = Duration::from_secs(180);

/// The addresses a push may use. Git can also run a program named in an address
/// (`ext::`), and a project's settings are files a helper can write, so only
/// these kinds are let through.
const PUSH_ENV: &[(&str, &str)] = &[("GIT_ALLOW_PROTOCOL", "https:ssh:file")];

const SEVERAL_REMOTES: &str = "This project is kept in more than one place online and Sovra can't tell which to push to, so nothing was pushed. Push once with git in a terminal; Sovra uses the same place afterwards.";

/// What was pushed where. All are names: the place's address is never here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::code) struct Pushed {
    pub(in crate::code) remote: String,
    /// The branch, here and online: a push never writes one of another name.
    pub(in crate::code) branch: String,
    /// The branch of another name it followed on `remote` until this push.
    pub(in crate::code) followed: Option<String>,
}

impl Pushed {
    /// "work to origin": for the line added to the conversation. Says so when
    /// the branch followed one of another name, since it no longer does.
    pub(in crate::code) fn words(&self) -> String {
        let Self { remote, branch, .. } = self;
        match &self.followed {
            None => format!("{branch} to {remote}"),
            Some(followed) => format!(
                "{branch} to {remote}, as a branch of its own; it followed {followed} there \
                 before and {followed} was not changed"
            ),
        }
    }
}

/// A name git will take as a remote or a branch and never as an option.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

async fn config(dir: &Path, key: &str) -> Result<Option<String>, String> {
    let read = git(dir, &["config", "--get", key], QUICK).await?;
    let value = read.stdout.trim();
    Ok((read.success && !value.is_empty()).then(|| value.to_owned()))
}

/// The names of the places this project is kept online, as `git remote` lists
/// them.
async fn remotes(dir: &Path) -> Result<Vec<String>, String> {
    let listed = git(dir, &["remote"], QUICK).await?;
    if !listed.success {
        return Err(failure(&listed));
    }
    Ok(listed
        .stdout
        .lines()
        .map(str::trim)
        .filter(|name| plain_name(name))
        .map(str::to_owned)
        .collect())
}

/// The remote `branch` follows, when it is one of the project's own by name.
/// Git also lets `branch.<name>.remote` hold an address, and a project's
/// settings are files a helper can write: an address there is never pushed to
/// and never shown, and `.` (this repository itself) is nowhere online.
async fn followed_remote(dir: &Path, branch: &str, remotes: &[String]) -> Option<String> {
    let followed = config(dir, &format!("branch.{branch}.remote"))
        .await
        .ok()??;
    remotes.contains(&followed).then_some(followed)
}

/// The remote `branch` is pushed to: the one it already follows, else `origin`,
/// else the only one there is. Always one of the names `git remote` lists.
pub(in crate::code) async fn remote_of(dir: &Path, branch: &str) -> Result<String, String> {
    let remotes = remotes(dir).await?;
    if let Some(followed) = followed_remote(dir, branch, &remotes).await {
        return Ok(followed);
    }
    match remotes.as_slice() {
        [] => Err(ship::NO_REMOTE.to_owned()),
        [only] => Ok(only.clone()),
        several if several.iter().any(|name| name == "origin") => Ok("origin".to_owned()),
        _ => Err(SEVERAL_REMOTES.to_owned()),
    }
}

/// The branch of `remote` that `branch` follows, when it follows one there.
/// What it follows anywhere else (this repository itself, another place) says
/// nothing about where a push to `remote` should go.
async fn followed_branch(dir: &Path, branch: &str, remote: &str) -> Option<String> {
    let remotes = [remote.to_owned()];
    followed_remote(dir, branch, &remotes).await?;
    let onto = config(dir, &format!("branch.{branch}.merge"))
        .await
        .ok()??;
    let name = onto.strip_prefix("refs/heads/")?;
    plain_name(name).then(|| name.to_owned())
}

/// The address of `remote`, for telling whether it is on GitHub. It can hold a
/// name and password, so it is never logged, shown or kept. `remote` is a name
/// from [`remote_of`]; an address is not looked up.
pub(in crate::code) async fn remote_address(dir: &Path, remote: &str) -> Option<String> {
    if !plain_name(remote) {
        return None;
    }
    let read = git(dir, &["remote", "get-url", "--", remote], QUICK)
        .await
        .ok()?;
    let address = read.stdout.trim();
    (read.success && !address.is_empty()).then(|| address.to_owned())
}

/// Whether the copy at `folder` holds saved work the project at `project` does
/// not have. The two are one repository, so the project's commit can be counted
/// from in the copy.
pub(in crate::code) async fn ahead_of_project(
    folder: &Path,
    project: &Path,
) -> Result<bool, String> {
    let head = git(
        project,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        QUICK,
    )
    .await?;
    let head = head.stdout.trim();
    if head.is_empty() || !head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        // A project with nothing saved has none of the copy's work.
        return Ok(true);
    }
    let range = format!("{head}..HEAD");
    let counted = git(folder, &["rev-list", "--count", &range], QUICK).await?;
    if !counted.success {
        return Err(failure(&counted));
    }
    Ok(counted.stdout.trim() != "0")
}

/// Pushes the branch checked out in `dir` to the branch of the same name online
/// and makes it follow that one. Never to a branch of another name, whatever
/// the branch follows: a branch made from the project's main one can follow it
/// (`branch.autoSetupMerge`, a start point online, or a helper running
/// `git branch -u`), and pushing to what it follows would write the work
/// straight onto the project's main branch online.
///
/// On failure says why in plain words ([`ship::push_failure`]); git's own words
/// stay out of the message and out of the log, since they can hold the online
/// copy's address.
pub(in crate::code) async fn push(dir: &Path) -> Result<Pushed, String> {
    let checkout = status(dir)
        .await?
        .ok_or("This folder does not keep its history with git, so there is nothing to push.")?;
    let branch = checkout
        .branch
        .filter(|branch| plain_name(branch))
        .ok_or(ship::NO_BRANCH)?;
    let remote = remote_of(dir, &branch).await?;
    let followed = followed_branch(dir, &branch, &remote)
        .await
        .filter(|followed| *followed != branch);
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
    let pushed = git_with(
        dir,
        PUSH_ENV,
        &["push", "--set-upstream", "--", &remote, &refspec],
        PUSH_TIME,
    )
    .await
    .map_err(|error| {
        if error.contains("took too long") {
            ship::PUSH_TOOK_TOO_LONG.to_owned()
        } else {
            error
        }
    })?;
    if !pushed.success {
        let words = ship::push_failure(&pushed.stderr);
        // Only Sovra's own sentence: it names the kind of failure and no address.
        tracing::debug!(reason = %words, "a push did not go through");
        return Err(words);
    }
    Ok(Pushed {
        remote,
        branch,
        followed,
    })
}

#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;
