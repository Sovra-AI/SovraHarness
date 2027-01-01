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

/// What was pushed where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::code) struct Pushed {
    pub(in crate::code) remote: String,
    pub(in crate::code) branch: String,
}

impl Pushed {
    /// "work to origin": for the line added to the conversation.
    pub(in crate::code) fn words(&self) -> String {
        format!("{} to {}", self.branch, self.remote)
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

/// The remote `branch` is pushed to: the one it already follows, else `origin`,
/// else the only one there is.
pub(in crate::code) async fn remote_of(dir: &Path, branch: &str) -> Result<String, String> {
    if let Some(remote) = config(dir, &format!("branch.{branch}.remote")).await?
        && remote != "."
        && plain_name(&remote)
    {
        return Ok(remote);
    }
    let listed = git(dir, &["remote"], QUICK).await?;
    if !listed.success {
        return Err(failure(&listed));
    }
    let remotes: Vec<&str> = listed
        .stdout
        .lines()
        .map(str::trim)
        .filter(|name| plain_name(name))
        .collect();
    match remotes.as_slice() {
        [] => Err(ship::NO_REMOTE.to_owned()),
        [only] => Ok((*only).to_owned()),
        several if several.contains(&"origin") => Ok("origin".to_owned()),
        _ => Err(SEVERAL_REMOTES.to_owned()),
    }
}

/// The address of `remote`, for telling whether it is on GitHub. It can hold a
/// name and password, so it is never logged, shown or kept.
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

/// Pushes the branch checked out in `dir` and makes it follow its online copy.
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
    // A branch that already follows one of another name keeps going there.
    let onto = config(dir, &format!("branch.{branch}.merge"))
        .await?
        .filter(|onto| onto.starts_with("refs/heads/") && plain_name(onto))
        .unwrap_or_else(|| format!("refs/heads/{branch}"));
    let refspec = format!("refs/heads/{branch}:{onto}");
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
    Ok(Pushed { remote, branch })
}

#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;
