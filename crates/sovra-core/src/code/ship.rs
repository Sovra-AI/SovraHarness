//! The journey of a session's finished work: saved, then either straight into the
//! project and pushed, or pushed on its own branch, proposed as a pull request
//! and merged. This module decides where a session stands ([`stage`]), which
//! steps a button runs ([`plan`]), which buttons are offered ([`actions`]) and
//! what is said when a step fails. It runs nothing: the runtime does each step
//! and reports it as [`super::CodeEvent::Shipping`].
//!
//! Nothing here happens by itself. Every step that sends work away from this
//! computer (a push, a pull request, a merge) is part of a plan the owner asked
//! for with one press, and the plan stops at the first step that fails.

use serde::{Deserialize, Serialize};

use super::board::AgentCard;
use super::changes::SessionChanges;
use super::pull_requests::PullRequest;
use super::{GitStatus, SessionGit};

/// Shown in place of **Open pull request** while no GitHub account is connected.
pub const CONNECT_GITHUB: &str = "Connect GitHub to open pull requests";
/// Said when the project's online home is not on GitHub.
pub const NOT_ON_GITHUB: &str = "This project is not kept on GitHub, so Sovra can't open a pull request for it. Pushing still works.";
/// Said when there is nowhere to push to.
pub const NO_REMOTE: &str = "This project has nowhere online to push to yet, so nothing was pushed. Add one with git in a terminal (a remote), then press Push again.";
/// Said when the folder is not on a branch.
pub const NO_BRANCH: &str = "This folder is not on a line of work (a branch) Sovra can push, so nothing was pushed. Open it in a terminal and choose one first.";
/// Said when a push ran out of time.
pub const PUSH_TOOK_TOO_LONG: &str = "The push took too long and was stopped. Nothing is known to have been pushed. Check your internet connection, then press Push again.";
/// Said when a session is still working.
pub const STILL_WORKING: &str = "Wait for this session to finish, or stop it, then try again.";
/// Said when there is nothing for the pressed button to do.
pub const NOTHING_TO_DO: &str = "There is nothing left to do for that: it is already done.";
/// Said when a step is already running for the session.
pub const ALREADY_RUNNING: &str =
    "Sovra is still doing the last step for this session. Wait for it to finish.";
/// Said when a pull request cannot be merged because Sovra has not read it as
/// ready.
pub const NOT_READY_TO_MERGE: &str = "This pull request is not ready to merge: a check failed, is still running, or has not been read yet. Nothing was merged.";
/// Said after a merge: the project folder is not changed by it.
pub const MERGED_NOTE: &str = "The project folder on this computer is as it was. Update it from Git when you want the merged work here.";

/// Where a session's work stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    /// Files are changed and not saved (committed).
    Unsaved,
    /// Saved in the session's own copy; the project does not have it.
    Saved,
    /// In the project folder, not pushed.
    InProject,
    /// In the project, and the project's branch is pushed.
    ProjectPushed,
    /// The session's own branch is pushed; no pull request is open for it.
    Pushed,
    /// A pull request is open for the session's pushed branch.
    PullRequest(u64),
    /// Its pull request was merged on GitHub.
    Merged,
}

impl Stage {
    /// The end of the card's status line: "… · tests pass · not yet saved".
    pub fn words(&self) -> String {
        match self {
            Self::Unsaved => "not yet saved".to_owned(),
            Self::Saved => "saved, not in the project yet".to_owned(),
            Self::InProject => "in the project, not pushed yet".to_owned(),
            Self::ProjectPushed => "in the project and pushed".to_owned(),
            Self::Pushed => "pushed, no pull request yet".to_owned(),
            Self::PullRequest(number) => format!("pull request #{number} is open"),
            Self::Merged => "merged".to_owned(),
        }
    }
}

/// Which way the work goes once it is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    /// Straight into the project, then the project is pushed.
    Direct,
    /// Its own branch is pushed and proposed as a pull request.
    PullRequest,
}

/// One thing the runtime does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Step {
    Save,
    BringIn,
    /// Pushes the project's own branch.
    PushProject,
    /// Pushes the session's own branch.
    Push,
    OpenPullRequest,
    Merge,
}

impl Step {
    pub const ALL: [Self; 6] = [
        Self::Save,
        Self::BringIn,
        Self::PushProject,
        Self::Push,
        Self::OpenPullRequest,
        Self::Merge,
    ];

    /// The words on its place in the path and on its button.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Save => "Save changes",
            Self::BringIn => "Bring into project",
            Self::PushProject | Self::Push => "Push",
            Self::OpenPullRequest => "Open pull request",
            Self::Merge => "Merge pull request",
        }
    }

    /// A stable word for control ids (`code-cockpit-ship-step-{id}`).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::BringIn => "bring-in",
            Self::PushProject => "push-project",
            Self::Push => "push",
            Self::OpenPullRequest => "open-pr",
            Self::Merge => "merge",
        }
    }

    /// Said while it runs.
    pub const fn doing(self) -> &'static str {
        match self {
            Self::Save => "Saving changes…",
            Self::BringIn => "Bringing the work into the project…",
            Self::PushProject => "Pushing the project…",
            Self::Push => "Pushing this session's work…",
            Self::OpenPullRequest => "Opening a pull request…",
            Self::Merge => "Merging the pull request…",
        }
    }

    /// Whether it sends work away from this computer or changes it on GitHub:
    /// the steps that need the owner's own press every time.
    pub const fn leaves_this_computer(self) -> bool {
        match self {
            Self::Save | Self::BringIn => false,
            Self::PushProject | Self::Push | Self::OpenPullRequest | Self::Merge => true,
        }
    }
}

/// What a button asks for: the plan runs every step up to and including it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Save,
    BringIn,
    /// The work in the project, and the project pushed.
    PushProject,
    /// The session's own branch pushed, with no pull request.
    Push,
    /// The session's own branch pushed and a pull request open for it.
    PullRequest,
}

impl Target {
    /// The step the button is named after: the last of its plan.
    pub const fn step(self) -> Step {
        match self {
            Self::Save => Step::Save,
            Self::BringIn => Step::BringIn,
            Self::PushProject => Step::PushProject,
            Self::Push => Step::Push,
            Self::PullRequest => Step::OpenPullRequest,
        }
    }

    pub const fn label(self) -> &'static str {
        self.step().label()
    }
}

/// Where the session works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    /// In its own copy of the project: its work has to be brought in or proposed.
    OwnCopy,
    /// In the project folder itself: what it saves is in the project already.
    Project,
}

/// How one step went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShipState {
    Started,
    Done,
    /// Why not, in words for the person. The plan stopped here.
    Failed(String),
}

/// What is known about a session's folder, as plain facts: what [`stage`] reads.
/// The window builds it from what it has folded ([`Facts::read`]); the runtime
/// builds it from git just before it runs a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub place: Place,
    /// Files are changed and not saved.
    pub unsaved: bool,
    /// The session's own copy holds saved work the project does not have.
    pub to_bring_in: bool,
    pub online: Online,
    /// The session's pull request, if it is open or merged: its number, and
    /// whether it is merged.
    pub pull_request: Option<(u64, bool)>,
}

/// What is online already.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Online {
    /// The session's branch has an online copy and nothing waits to be pushed.
    pub branch: bool,
    /// The same for the project's branch.
    pub project: bool,
}

/// Whether a branch has an online copy with everything saved here.
pub fn pushed(status: &GitStatus) -> bool {
    status.upstream.is_some() && status.ahead == 0
}

/// Whether a session's own branch is online under its own name with everything
/// saved here. A branch made from another one can follow that one (`main`, or
/// `origin/main`): being level with it says nothing about this branch having
/// been pushed, and a pull request needs the branch itself online.
pub fn pushed_as_itself(status: &GitStatus) -> bool {
    let follows_itself = match (&status.branch, &status.upstream) {
        (Some(branch), Some(upstream)) => upstream
            .split_once('/')
            .is_some_and(|(remote, onto)| !remote.is_empty() && onto == branch),
        (None, _) | (_, None) => false,
    };
    follows_itself && status.ahead == 0
}

impl Facts {
    /// Reads the facts from what the window knows. `None` until git has been read
    /// for the session's folder, and for a folder git does not keep: not having
    /// looked is not the same as having nothing to do.
    pub fn read(
        card: &AgentCard,
        changes: Option<&SessionChanges>,
        git: Option<&SessionGit>,
        project: Option<&SessionGit>,
        pull_request: Option<&PullRequest>,
    ) -> Option<Self> {
        let status = git.filter(|git| git.checked)?.status.as_ref()?;
        let place = if card.own_copy {
            Place::OwnCopy
        } else {
            Place::Project
        };
        let branch_pushed = match place {
            Place::OwnCopy => pushed_as_itself(status),
            Place::Project => pushed(status),
        };
        Some(Self {
            place,
            unsaved: status.dirty() || changes.is_some_and(|changes| changes.unsaved > 0),
            to_bring_in: card.own_copy && card.to_bring_in,
            online: Online {
                branch: branch_pushed,
                project: match place {
                    Place::Project => branch_pushed,
                    Place::OwnCopy => project
                        .and_then(|git| git.status.as_ref())
                        .is_some_and(pushed),
                },
            },
            pull_request: pull_request
                .filter(|pull| !pull.closed)
                .map(|pull| (pull.number, pull.merged)),
        })
    }

    /// Where the work stands.
    pub fn stage(&self) -> Stage {
        if self.unsaved {
            return Stage::Unsaved;
        }
        match self.place {
            Place::Project => {
                if self.online.branch {
                    Stage::ProjectPushed
                } else {
                    Stage::InProject
                }
            }
            Place::OwnCopy => {
                match self.pull_request {
                    // Work saved after the pull request was read is not part of
                    // it until it is pushed: the session is back at "saved".
                    Some((_, true)) if self.online.branch => return Stage::Merged,
                    Some((number, false)) if self.online.branch && self.to_bring_in => {
                        return Stage::PullRequest(number);
                    }
                    Some(_) | None => {}
                }
                if !self.to_bring_in {
                    if self.online.project {
                        Stage::ProjectPushed
                    } else {
                        Stage::InProject
                    }
                } else if self.online.branch {
                    Stage::Pushed
                } else {
                    Stage::Saved
                }
            }
        }
    }
}

/// Where a session's work stands, from what the window has folded. `project` is
/// the git state of the project folder for a session in its own copy. `None`
/// until Sovra has looked ([`Facts::read`]).
pub fn stage(
    card: &AgentCard,
    changes: Option<&SessionChanges>,
    git: Option<&SessionGit>,
    project: Option<&SessionGit>,
    pull_request: Option<&PullRequest>,
) -> Option<Stage> {
    Facts::read(card, changes, git, project, pull_request).map(|facts| facts.stage())
}

/// The route a stage is on, once the work has left "saved".
pub const fn route(stage: &Stage) -> Option<Route> {
    match stage {
        Stage::Unsaved | Stage::Saved => None,
        Stage::InProject | Stage::ProjectPushed => Some(Route::Direct),
        Stage::Pushed | Stage::PullRequest(_) | Stage::Merged => Some(Route::PullRequest),
    }
}

/// The steps that take the work from `stage` to `target`, in order, leaving out
/// the ones already done. Empty when the target is reached or cannot be reached
/// from here (work that went into the project is not proposed as a pull request
/// afterwards, and a session in the project folder has nothing to bring in).
pub fn plan(stage: &Stage, place: Place, target: Target) -> Vec<Step> {
    use Step::{BringIn, OpenPullRequest, Push, PushProject, Save};
    let steps: &[Step] = match (place, target, stage) {
        (_, Target::Save, Stage::Unsaved) => &[Save],
        (Place::Project, Target::PushProject, Stage::Unsaved) => &[Save, PushProject],
        (_, Target::PushProject, Stage::InProject) => &[PushProject],
        (Place::OwnCopy, Target::BringIn, Stage::Unsaved) => &[Save, BringIn],
        (Place::OwnCopy, Target::BringIn, Stage::Saved | Stage::Pushed) => &[BringIn],
        (Place::OwnCopy, Target::PushProject, Stage::Unsaved) => &[Save, BringIn, PushProject],
        (Place::OwnCopy, Target::PushProject, Stage::Saved | Stage::Pushed) => {
            &[BringIn, PushProject]
        }
        (Place::OwnCopy, Target::Push, Stage::Unsaved) => &[Save, Push],
        (Place::OwnCopy, Target::Push, Stage::Saved) => &[Push],
        (Place::OwnCopy, Target::PullRequest, Stage::Unsaved) => &[Save, Push, OpenPullRequest],
        (Place::OwnCopy, Target::PullRequest, Stage::Saved) => &[Push, OpenPullRequest],
        (Place::OwnCopy, Target::PullRequest, Stage::Pushed) => &[OpenPullRequest],
        (
            _,
            Target::Save
            | Target::BringIn
            | Target::PushProject
            | Target::Push
            | Target::PullRequest,
            Stage::Unsaved
            | Stage::Saved
            | Stage::InProject
            | Stage::ProjectPushed
            | Stage::Pushed
            | Stage::PullRequest(_)
            | Stage::Merged,
        ) => &[],
    };
    steps.to_vec()
}

/// Every step of a route in the order the path shows them.
pub fn path(place: Place, route: Route) -> Vec<Step> {
    match (place, route) {
        (Place::Project, Route::Direct) => vec![Step::Save, Step::PushProject],
        (Place::OwnCopy, Route::Direct) => vec![Step::Save, Step::BringIn, Step::PushProject],
        (Place::OwnCopy, Route::PullRequest) => {
            vec![Step::Save, Step::Push, Step::OpenPullRequest, Step::Merge]
        }
        // A session in the project folder has no branch of its own to propose.
        (Place::Project, Route::PullRequest) => Vec::new(),
    }
}

/// Whether `step` is behind the work at `stage`.
pub fn done(step: Step, stage: &Stage) -> bool {
    match step {
        Step::Save => *stage != Stage::Unsaved,
        Step::BringIn => matches!(stage, Stage::InProject | Stage::ProjectPushed),
        Step::PushProject => *stage == Stage::ProjectPushed,
        Step::Push => matches!(stage, Stage::Pushed | Stage::PullRequest(_) | Stage::Merged),
        Step::OpenPullRequest => matches!(stage, Stage::PullRequest(_) | Stage::Merged),
        Step::Merge => *stage == Stage::Merged,
    }
}

/// How the steps of a session's last plan went, folded from
/// [`super::CodeEvent::Shipping`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub running: Option<Step>,
    /// The step the plan stopped at, and why.
    pub failed: Option<(Step, String)>,
}

impl Progress {
    pub fn apply(&mut self, step: Step, state: &ShipState) {
        match state {
            ShipState::Started => {
                self.running = Some(step);
                self.failed = None;
            }
            ShipState::Done => {
                self.running = None;
                self.failed = None;
            }
            ShipState::Failed(why) => {
                self.running = None;
                self.failed = Some((step, why.clone()));
            }
        }
    }

    /// Nothing runs and nothing failed: no reason to keep it.
    pub fn idle(&self) -> bool {
        self.running.is_none() && self.failed.is_none()
    }
}

/// Everything the card's path and buttons are drawn from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ship {
    pub stage: Stage,
    pub place: Place,
    pub route: Option<Route>,
    pub running: Option<Step>,
    pub failed: Option<(Step, String)>,
    /// The message **Save changes** proposes.
    pub message: String,
}

impl Ship {
    pub fn new(stage: Stage, place: Place, progress: Option<&Progress>, message: String) -> Self {
        Self {
            route: route(&stage),
            stage,
            place,
            running: progress.and_then(|progress| progress.running),
            failed: progress.and_then(|progress| progress.failed.clone()),
            message,
        }
    }
}

/// The buttons offered, each with whether it is the primary one: exactly one is,
/// and it is the next step. None while a step runs. After a failure the same
/// button is offered again: the stage did not move, and nothing is retried
/// without a press.
pub fn actions(ship: &Ship) -> Vec<(Target, bool)> {
    if ship.running.is_some() {
        return Vec::new();
    }
    match (ship.place, &ship.stage) {
        (_, Stage::Unsaved) => vec![(Target::Save, true)],
        (Place::OwnCopy, Stage::Saved) => vec![
            (Target::BringIn, true),
            (Target::Push, false),
            (Target::PullRequest, false),
        ],
        (Place::OwnCopy, Stage::Pushed) => {
            vec![(Target::PullRequest, true), (Target::BringIn, false)]
        }
        (_, Stage::InProject) => vec![(Target::PushProject, true)],
        // A session in the project folder is never at "saved" or "pushed"; the
        // rest have nothing left that a session's button does (merging belongs to
        // the pull request, when its checks have passed).
        (Place::Project, Stage::Saved | Stage::Pushed)
        | (_, Stage::ProjectPushed | Stage::PullRequest(_) | Stage::Merged) => Vec::new(),
    }
}

/// The line a finished step adds to the session's conversation. `detail` is the
/// branch, the pull request's number or its address, as the step has it.
pub fn done_notice(step: Step, detail: &str) -> String {
    match step {
        Step::Save => "Changes saved.".to_owned(),
        Step::BringIn => format!("This work is in the project now, on {detail}."),
        Step::PushProject => format!("The project was pushed ({detail})."),
        Step::Push => format!("This session's work was pushed ({detail})."),
        Step::OpenPullRequest => format!("Pull request opened: {detail}"),
        Step::Merge => format!("Pull request merged: {detail}"),
    }
}

/// The line added when a pull request was already open for the session's branch
/// and Sovra took it up in place of opening one. `into` is the branch it
/// proposes to merge into: GitHub's text, so it is shown as one plain word.
pub fn found_notice(number: u64, into: &str, address: &str) -> String {
    let into: String = into
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .take(120)
        .collect();
    format!(
        "A pull request was already open for this branch, so Sovra did not open another: \
         #{number}, into {into}. Sovra follows that one from here: {address}"
    )
}

/// The line a failed step adds to the session's conversation.
pub fn failed_notice(step: Step, why: &str) -> String {
    format!("{} did not go through. {why}", step.label())
}

/// Why a push failed, in plain words, from what git wrote. Git's own text is
/// never shown: it can hold the address of the online copy, and an address can
/// hold a password.
pub fn push_failure(git_said: &str) -> String {
    let said = git_said.to_lowercase();
    let has = |signs: &[&str]| signs.iter().any(|sign| said.contains(sign));
    let why = if has(&["pre-push"]) {
        "A check this project runs before every push stopped it. Run the project's checks, fix what they report, then press Push again."
    } else if has(&[
        "non-fast-forward",
        "fetch first",
        "tip of your current branch is behind",
    ]) {
        "The online copy has work this computer does not have yet. Update from it first (Git, then Update), then press Push again."
    } else if has(&["protected branch", "gh006", "pre-receive hook declined"]) {
        "The online copy does not take changes pushed straight to this branch. Open a pull request instead."
    } else if has(&[
        "could not read username",
        "could not read password",
        "authentication failed",
        "terminal prompts disabled",
        "permission denied (publickey",
        "invalid username or password",
        "invalid credentials",
        "host key verification failed",
    ]) {
        "The online copy did not accept this computer's sign-in. Sign in with git in a terminal (push once from there), then press Push again."
    } else if has(&[
        "permission to",
        "the requested url returned error: 403",
        "write access to repository not granted",
        "you are not allowed to push",
    ]) {
        "This account may not change the online copy of this project. Ask its owner for access, then press Push again."
    } else if has(&[
        "repository not found",
        "does not appear to be a git repository",
        "no such remote",
        "does not exist",
    ]) {
        "Sovra could not find the online copy of this project. Check the address it is kept at with git in a terminal."
    } else if has(&[
        "could not resolve host",
        "network is unreachable",
        "connection timed out",
        "connection refused",
        "failed to connect",
        "unable to access",
        "could not read from remote repository",
        "operation timed out",
    ]) {
        "Sovra could not reach the online copy. Check your internet connection, then press Push again."
    } else if has(&["transport", "protocol"]) && has(&["not allowed", "not supported"]) {
        "The online copy's address is of a kind Sovra does not push to (only https, ssh and folders on this computer)."
    } else {
        "Try again. If it keeps failing, push once with git in a terminal to see why."
    };
    format!("Nothing was pushed. {why}")
}

#[cfg(test)]
#[path = "ship_tests.rs"]
mod tests;
