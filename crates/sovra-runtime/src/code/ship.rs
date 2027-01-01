//! Runs the steps that take a session's work into the project or to a pull
//! request, and looks after the pull requests Sovra opened. Which steps, in which
//! order and what is said is decided in `sovra_core::code::ship`; this module
//! only does them, one after another, and stops at the first that fails.
//!
//! Nothing here starts by itself. A plan runs because the owner pressed its
//! button ([`CodeCommand::Ship`], [`CodeCommand::MergePullRequest`]); a push uses
//! the computer's own git sign-in and a pull request or merge the connected
//! GitHub account. The only thing repeated without a press is reading the pull
//! requests Sovra opened, while the page that shows them asks for it.
//!
//! [`CodeCommand::Ship`]: sovra_core::code::CodeCommand::Ship
//! [`CodeCommand::MergePullRequest`]: sovra_core::code::CodeCommand::MergePullRequest

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sovra_core::Event;
use sovra_core::code::pull_requests::{self, Attention, Found, PullRequest};
use sovra_core::code::ship::{self, Facts, Online, Place, ShipState, Step, Target};
use sovra_core::code::{CodeEvent, board, projects};
use sovra_core::github::{GitHubConnector, GitHubError, GitHubRequest, MergeMethod, RepoName};

use super::{Actor, Events, GitTask, Report, Sender, agents, changes, git};

type GitHub = Arc<dyn GitHubConnector>;

const NO_HISTORY: &str =
    "This folder does not keep its history with git, so there is nothing to save or push.";
const ARCHIVED: &str = "Resume this session first, then try again.";
const NOT_SOVRAS: &str = "That pull request does not belong to a session here, so Sovra does not merge it. Merge it on its own page.";
const CONNECT_TO_MERGE: &str = "Connect GitHub to merge pull requests";
const CONNECT_TO_WATCH: &str = "Connect GitHub to see how this pull request's checks are going";
const NOT_MERGED: &str = "GitHub did not merge it. Nothing changed. Look at the pull request's own page to see what it still needs.";
const ADDRESS_UNREADABLE: &str =
    "Sovra could not tell which GitHub project this pull request belongs to.";
/// Open pull requests asked for when looking for a branch's own.
const LISTED: u32 = 20;

/// How long the watch sleeps. Tests do not wait half a minute for a second look.
fn gap(ms: i64) -> Duration {
    if cfg!(test) {
        Duration::from_millis(40)
    } else {
        Duration::from_millis(u64::try_from(ms).unwrap_or(0))
    }
}

/// GitHub's refusal in words for the person. Not being signed in reads as the
/// button's own words, so the card can offer Connections.
fn words(error: GitHubError, connect: &str) -> String {
    match error {
        GitHubError::SignInNeeded(_) => connect.to_owned(),
        GitHubError::Failed(message) => message,
    }
}

async fn tell(events: &Events, event: CodeEvent) {
    let _ = events.send(Event::Code(event)).await;
}

async fn tell_step(events: &Events, session_id: &str, step: Step, state: ShipState) {
    let event = CodeEvent::Shipping {
        session_id: session_id.to_owned(),
        step,
        state,
    };
    tell(events, event).await;
}

async fn note(events: &Events, session_id: &str, text: String) {
    let event = CodeEvent::Notice {
        session_id: session_id.to_owned(),
        text,
    };
    tell(events, event).await;
}

/// The repository a pull request's own page belongs to.
fn repo_of(pull: &PullRequest) -> Result<RepoName, String> {
    if !pull.url.starts_with("https://github.com/") {
        return Err(ADDRESS_UNREADABLE.to_owned());
    }
    RepoName::parse(&pull.url).map_err(|_| ADDRESS_UNREADABLE.to_owned())
}

/// How long "no checks" has to stay true of a commit before it is believed.
/// Tests do not wait two minutes.
fn no_checks_wait() -> i64 {
    if cfg!(test) {
        600
    } else {
        pull_requests::NO_CHECKS_WAIT_MS
    }
}

/// Asks GitHub how pull request `number` stands, for the session that opened
/// it. `before` is what Sovra knew of it until now: a commit GitHub has no
/// check for yet is read as "not known" until that has lasted
/// ([`pull_requests::settle`]).
async fn read_pull(
    github: &GitHub,
    repo: &RepoName,
    number: u64,
    session_id: &str,
    connect: &str,
    before: Option<&PullRequest>,
) -> Result<PullRequest, String> {
    let reply = github
        .call(GitHubRequest::ReadPullRequest {
            repo: repo.clone(),
            number,
        })
        .await
        .map_err(|error| words(error, connect))?;
    let mut pull =
        pull_requests::read_pull_request(&reply).map_err(|problem| problem.to_string())?;
    pull.session_id = Some(session_id.to_owned());
    Ok(pull_requests::settle(
        pull,
        before,
        crate::schedules::now(),
        no_checks_wait(),
    ))
}

/// One press of a button on a session's card, with all it needs to run away from
/// the actor.
struct Plan {
    session_id: String,
    title: String,
    folder: PathBuf,
    /// The project's own folder, for a session in its own copy of it.
    project: Option<PathBuf>,
    target: Target,
    message: String,
    /// What bringing the copy in needs; taken by that step.
    work: Option<agents::CopyWork>,
    /// The pull request Sovra opened for this session, as last read.
    known: Option<PullRequest>,
    github: Option<GitHub>,
    events: Events,
    reports: Sender<Report>,
}

impl Plan {
    fn place(&self) -> Place {
        if self.project.is_some() {
            Place::OwnCopy
        } else {
            Place::Project
        }
    }

    /// Where the work stands, read from git now: what the window last heard may
    /// be older than the press.
    async fn facts(&self) -> Result<Facts, String> {
        let checkout = git::status(&self.folder).await?.ok_or(NO_HISTORY)?;
        let branch_pushed = match self.place() {
            Place::OwnCopy => ship::pushed_as_itself(&checkout),
            Place::Project => ship::pushed(&checkout),
        };
        let (to_bring_in, project_pushed) = match &self.project {
            Some(project) => (
                git::push::ahead_of_project(&self.folder, project).await?,
                git::status(project)
                    .await?
                    .is_some_and(|status| ship::pushed(&status)),
            ),
            None => (false, branch_pushed),
        };
        Ok(Facts {
            place: self.place(),
            unsaved: checkout.dirty(),
            to_bring_in,
            online: Online {
                branch: branch_pushed,
                project: project_pushed,
            },
            pull_request: self
                .known
                .as_ref()
                .filter(|pull| !pull.closed)
                .map(|pull| (pull.number, pull.merged)),
        })
    }

    /// The session's fresh git status, what its copy holds and its counts, as
    /// every git action reports them.
    async fn tell_status(&self) {
        let id = &self.session_id;
        match git::checkout_status(&self.folder).await {
            Ok(status) => {
                if let (Some(project), Some(copy)) = (&self.project, &status)
                    && let Ok(files) =
                        git::copy_changes(&self.folder, project, agents::MAX_COPY_FILES, copy).await
                {
                    let event = CodeEvent::CopyChanges {
                        session_id: id.clone(),
                        files,
                    };
                    tell(&self.events, event).await;
                }
                let event = CodeEvent::Git {
                    session_id: id.clone(),
                    status,
                };
                tell(&self.events, event).await;
            }
            Err(error) => tracing::debug!(%error, "a session's status could not be read"),
        }
        for event in changes::count(id.clone(), &self.folder, self.project.as_deref(), false).await
        {
            tell(&self.events, event).await;
        }
    }

    async fn run(mut self) {
        let named = self.target.step();
        let steps = match self.facts().await {
            Ok(facts) => ship::plan(&facts.stage(), facts.place, self.target),
            Err(why) => {
                tell_step(
                    &self.events,
                    &self.session_id,
                    named,
                    ShipState::Failed(why),
                )
                .await;
                return;
            }
        };
        if steps.is_empty() {
            // What the window showed was out of date: show it how things are.
            // Before the outcome is told, so the next press is not turned away
            // because this one is still reading.
            self.tell_status().await;
            let nothing = ShipState::Failed(ship::NOTHING_TO_DO.to_owned());
            tell_step(&self.events, &self.session_id, named, nothing).await;
            return;
        }
        for step in steps {
            tell_step(&self.events, &self.session_id, step, ShipState::Started).await;
            match self.step(step).await {
                // The line for the conversation first: the step's outcome is
                // the last thing told, so a press that follows it finds the
                // plan over.
                Ok(said) => {
                    if let Some(said) = said {
                        note(&self.events, &self.session_id, said).await;
                    }
                    tell_step(&self.events, &self.session_id, step, ShipState::Done).await;
                }
                Err(why) => {
                    tracing::info!(
                        step = step.id(),
                        "a step of a session's plan did not go through"
                    );
                    note(
                        &self.events,
                        &self.session_id,
                        ship::failed_notice(step, &why),
                    )
                    .await;
                    tell_step(&self.events, &self.session_id, step, ShipState::Failed(why)).await;
                    // Nothing after a failed step runs, and nothing is tried again.
                    return;
                }
            }
        }
    }

    /// Does one step. Returns the line for the conversation, when the step does
    /// not already add one.
    async fn step(&mut self, step: Step) -> Result<Option<String>, String> {
        match step {
            Step::Save => {
                let commit = git::commit(&self.folder, &self.message).await?;
                let event = CodeEvent::Committed {
                    session_id: self.session_id.clone(),
                    commit,
                };
                tell(&self.events, event).await;
                self.tell_status().await;
                Ok(Some(ship::done_notice(step, "")))
            }
            Step::BringIn => {
                let work = self.work.take().ok_or(ship::NOTHING_TO_DO)?;
                let event = CodeEvent::CopyWorkStarted {
                    session_id: self.session_id.clone(),
                };
                tell(&self.events, event).await;
                // The state says "the changes are in the project now" itself.
                agents::bring_in_work(&self.events, work)
                    .await
                    .map(|_| None)
            }
            Step::PushProject => {
                let pushed = if let Some(project) = &self.project {
                    let pushed = git::push::push(project).await?;
                    agents::tell_project_status(&self.events, project).await;
                    pushed
                } else {
                    let pushed = git::push::push(&self.folder).await?;
                    self.tell_status().await;
                    pushed
                };
                Ok(Some(ship::done_notice(step, &pushed.words())))
            }
            Step::Push => {
                let pushed = git::push::push(&self.folder).await?;
                self.tell_status().await;
                Ok(Some(ship::done_notice(step, &pushed.words())))
            }
            Step::OpenPullRequest => {
                let (pull, found) = self.open_pull_request().await?;
                let said = match found {
                    Some(found) => ship::found_notice(found.number, &found.into, &pull.url),
                    None => ship::done_notice(step, &pull.url),
                };
                let report = Report::PullRequests {
                    project: self.project_name(),
                    read: vec![pull],
                    problem: None,
                    rewatch: true,
                };
                let _ = self.reports.send(report).await;
                Ok(Some(said))
            }
            // Merging belongs to the pull request, not to a session's button.
            Step::Merge => Err(ship::NOTHING_TO_DO.to_owned()),
        }
    }

    fn project_name(&self) -> String {
        self.project
            .as_ref()
            .unwrap_or(&self.folder)
            .to_string_lossy()
            .into_owned()
    }

    /// Opens a pull request for the session's pushed branch, or takes up the one
    /// already open that proposes the same thing (this repository's branch,
    /// into the branch Sovra would name). The second value is that one, when it
    /// is new to this session, so the owner is told it was found, not opened.
    async fn open_pull_request(&self) -> Result<(PullRequest, Option<Found>), String> {
        let connect = ship::CONNECT_GITHUB;
        let github = self.github.clone().ok_or(connect)?;
        let checkout = git::status(&self.folder).await?.ok_or(NO_HISTORY)?;
        let branch = checkout.branch.ok_or(ship::NO_BRANCH)?;
        let remote = git::push::remote_of(&self.folder, &branch).await?;
        let repo = git::push::remote_address(&self.folder, &remote)
            .await
            .as_deref()
            .and_then(pull_requests::repo_from_remote)
            .ok_or(ship::NOT_ON_GITHUB)?;
        let listed = github
            .call(GitHubRequest::ListPullRequests {
                repo: repo.clone(),
                branch: Some(branch.clone()),
                limit: LISTED,
            })
            .await
            .map_err(|error| words(error, connect))?;
        let into = self.target_branch(&branch).await;
        let already = pull_requests::open_for_branch(&listed, &repo, &branch, into.as_deref())
            .map_err(|problem| problem.to_string())?;
        let known = self.known.as_ref().filter(|known| known.open());
        let (number, url, found) = if let Some(found) = already {
            let news = known.is_none_or(|known| known.number != found.number);
            (found.number, None, news.then_some(found))
        } else {
            let created = github
                .call(GitHubRequest::CreatePullRequest {
                    repo: repo.clone(),
                    title: self.title.clone(),
                    body: "Opened from Sovra.".to_owned(),
                    from_branch: branch.clone(),
                    into_branch: into,
                    draft: false,
                })
                .await
                .map_err(|error| words(error, connect))?;
            let (number, url) = pull_requests::created_pull_request(&created)
                .map_err(|problem| problem.to_string())?;
            (number, Some(url), None)
        };
        let before = known.filter(|known| known.number == number);
        let read = read_pull(&github, &repo, number, &self.session_id, connect, before).await;
        let pull = match read {
            Ok(pull) => pull,
            // It is open all the same: keep what is known, and the watch reads
            // the rest.
            Err(error) => {
                tracing::debug!(%error, "a new pull request could not be read back");
                PullRequest {
                    number,
                    title: pull_requests::plain_title(&self.title),
                    branch,
                    session_id: Some(self.session_id.clone()),
                    checks: None,
                    merged: false,
                    closed: false,
                    url: url.unwrap_or_else(|| {
                        format!("https://github.com/{}/pull/{number}", repo.full())
                    }),
                    head: None,
                    unchecked_since: None,
                }
            }
        };
        Ok((pull, found))
    }

    /// The branch the pull request proposes to merge into: the one the project
    /// folder is on, when that is kept online. `None` leaves it to GitHub (the
    /// repository's main branch).
    async fn target_branch(&self, from: &str) -> Option<String> {
        let project = self.project.as_ref()?;
        let upstream = git::status(project).await.ok()??.upstream?;
        let (_, onto) = upstream.split_once('/')?;
        (onto != from).then(|| onto.to_owned())
    }
}

/// Looks at the open pull requests of one project until none is open, telling
/// the actor after every look. Ends at once without a GitHub connection.
async fn watch(
    project: String,
    mut known: Vec<PullRequest>,
    github: Option<GitHub>,
    reports: Sender<Report>,
) {
    loop {
        let mut read = Vec::new();
        let mut problem = None;
        for pull in known.iter_mut().filter(|pull| pull.open()) {
            let Some(github) = &github else {
                problem = Some(CONNECT_TO_WATCH.to_owned());
                break;
            };
            let session_id = pull.session_id.clone().unwrap_or_default();
            let fresh = match repo_of(pull) {
                Ok(repo) => {
                    read_pull(
                        github,
                        &repo,
                        pull.number,
                        &session_id,
                        CONNECT_TO_WATCH,
                        Some(&*pull),
                    )
                    .await
                }
                Err(why) => Err(why),
            };
            match fresh {
                Ok(fresh) => {
                    *pull = fresh.clone();
                    read.push(fresh);
                }
                Err(why) => problem = Some(why),
            }
        }
        let report = Report::PullRequests {
            project: project.clone(),
            read,
            problem,
            rewatch: false,
        };
        if reports.send(report).await.is_err() || github.is_none() {
            return;
        }
        let Some(wait) = pull_requests::next_look_ms(&known) else {
            return;
        };
        tokio::time::sleep(gap(wait)).await;
    }
}

/// Why a merge did not happen, with what was read of the pull request just
/// before, if anything.
struct Refused {
    why: String,
    seen: Option<Box<PullRequest>>,
}

impl Refused {
    fn unread(why: String) -> Self {
        Self { why, seen: None }
    }

    fn after(why: String, seen: &PullRequest) -> Self {
        Self {
            why,
            seen: Some(Box::new(seen.clone())),
        }
    }
}

/// Everything a merge needs away from the actor.
struct Merge {
    project: String,
    session_id: String,
    pull: PullRequest,
    github: GitHub,
    events: Events,
    reports: Sender<Report>,
}

impl Merge {
    async fn run(self) {
        tell_step(
            &self.events,
            &self.session_id,
            Step::Merge,
            ShipState::Started,
        )
        .await;
        let (state, said, read) = match self.merge().await {
            Ok(after) => (
                ShipState::Done,
                format!(
                    "{} {}",
                    ship::done_notice(Step::Merge, &after.url),
                    ship::MERGED_NOTE
                ),
                Some(after),
            ),
            Err(Refused { why, seen }) => (
                ShipState::Failed(why.clone()),
                ship::failed_notice(Step::Merge, &why),
                seen.map(|seen| *seen),
            ),
        };
        note(&self.events, &self.session_id, said).await;
        tell_step(&self.events, &self.session_id, Step::Merge, state).await;
        let report = Report::PullRequests {
            project: self.project,
            read: read.into_iter().collect(),
            problem: None,
            rewatch: true,
        };
        let _ = self.reports.send(report).await;
    }

    /// Merges, and says how the pull request stands afterwards.
    async fn merge(&self) -> Result<PullRequest, Refused> {
        let connect = CONNECT_TO_MERGE;
        let number = self.pull.number;
        let repo = repo_of(&self.pull).map_err(Refused::unread)?;
        // What the window showed may be minutes old: read it again first, and
        // merge only what is ready now.
        let before = Some(&self.pull);
        let fresh = read_pull(
            &self.github,
            &repo,
            number,
            &self.session_id,
            connect,
            before,
        )
        .await
        .map_err(Refused::unread)?;
        if fresh.attention() != Some(Attention::Ready) {
            return Err(Refused::after(ship::NOT_READY_TO_MERGE.to_owned(), &fresh));
        }
        // The checks just read belong to this commit. GitHub is asked to merge
        // this commit and no other, so work pushed in the moment between the
        // read and the merge is refused there instead of merged unchecked.
        let Some(head) = fresh.head.clone() else {
            return Err(Refused::after(ship::NOT_READY_TO_MERGE.to_owned(), &fresh));
        };
        let reply = self
            .github
            .call(GitHubRequest::Merge {
                repo: repo.clone(),
                number,
                method: MergeMethod::Merge,
                head: Some(head),
            })
            .await
            .map_err(|error| Refused::after(words(error, connect), &fresh))?;
        if !pull_requests::merged(&reply) {
            return Err(Refused::after(NOT_MERGED.to_owned(), &fresh));
        }
        Ok(
            match read_pull(
                &self.github,
                &repo,
                number,
                &self.session_id,
                connect,
                Some(&fresh),
            )
            .await
            {
                Ok(after) if after.merged => after,
                // GitHub said it merged; a read that lags or fails does not undo that.
                Ok(_) | Err(_) => PullRequest {
                    merged: true,
                    ..fresh
                },
            },
        )
    }
}

impl Actor {
    /// Runs the plan for one press on a session's card. A refusal is told as the
    /// failure of the step the button is named after, so the card shows it.
    pub(super) async fn ship(
        &mut self,
        session_id: String,
        target: Target,
        message: String,
    ) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let project = board::project_of(&session);
        let own_copy = project != session.folder;
        let refusal = if session.archived {
            Some(ARCHIVED)
        } else if self.busy(&session_id) {
            Some(ship::STILL_WORKING)
        } else if self.git_busy(&session_id) {
            Some(ship::ALREADY_RUNNING)
        } else if target != Target::Save && self.project_git_busy(&session_id, &project) {
            Some(agents::PROJECT_BUSY)
        } else {
            None
        };
        if let Some(why) = refusal {
            self.emit(CodeEvent::Shipping {
                session_id,
                step: target.step(),
                state: ShipState::Failed(why.to_owned()),
            })
            .await;
            return Ok(());
        }
        let plan = Plan {
            session_id: session_id.clone(),
            title: session.title.clone(),
            folder: PathBuf::from(&session.folder),
            project: own_copy.then(|| PathBuf::from(&project)),
            target,
            message,
            work: own_copy.then(|| self.copy_work(&session, &project)),
            known: self.book.pull_requests.get(&session_id).cloned(),
            github: self.services.github.clone(),
            events: self.events.clone(),
            reports: self.reports.clone(),
        };
        let task = self.spawner.spawn(plan.run());
        self.git.insert(
            session_id,
            GitTask {
                task,
                refresh: false,
                removing: false,
            },
        );
        Ok(())
    }

    /// The pull requests Sovra opened for the sessions of `project`, as last
    /// read, each with its session.
    fn pull_requests_of(&self, project: &str) -> Vec<PullRequest> {
        self.book
            .sessions
            .iter()
            .filter(|session| !session.archived)
            .filter(|session| projects::same(&board::project_of(session), project))
            .filter_map(|session| {
                self.book
                    .pull_requests
                    .get(&session.id)
                    .map(|pull| PullRequest {
                        session_id: Some(session.id.clone()),
                        ..pull.clone()
                    })
            })
            .collect()
    }

    /// Says what is known of every project's pull requests, as kept from the
    /// last run: the window knows them before anything is asked of GitHub.
    pub(super) async fn tell_pull_requests(&self) {
        let mut projects: Vec<String> = self
            .book
            .sessions
            .iter()
            .filter(|session| self.book.pull_requests.contains_key(&session.id))
            .map(board::project_of)
            .collect();
        projects.sort();
        projects.dedup();
        for project in projects {
            let list = self.pull_requests_of(&project);
            if !list.is_empty() {
                self.emit(CodeEvent::PullRequests {
                    project,
                    list,
                    problem: None,
                })
                .await;
            }
        }
    }

    /// Starts or stops looking at a project's pull requests. Starting again
    /// replaces the watch under way, so a pull request opened since is included.
    pub(super) fn watch_pull_requests(&mut self, project: &str, on: bool) -> Result<(), String> {
        let watched: Vec<String> = self
            .watches
            .keys()
            .filter(|watched| projects::same(watched, project))
            .cloned()
            .collect();
        for watch in watched.iter().filter_map(|key| self.watches.remove(key)) {
            watch.abort();
        }
        if !on {
            return Ok(());
        }
        let project = self
            .known_project(project)
            .ok_or("Open this project in Code first.")?;
        let task = self.spawner.spawn(watch(
            project.clone(),
            self.pull_requests_of(&project),
            self.services.github.clone(),
            self.reports.clone(),
        ));
        if let Some(earlier) = self.watches.insert(project, task) {
            earlier.abort();
        }
        Ok(())
    }

    pub(super) fn stop_watches(&mut self) {
        for (_, watch) in self.watches.drain() {
            watch.abort();
        }
    }

    /// Keeps what was just read of a project's pull requests and tells the
    /// window. `rewatch` is set by a step that opened or merged one: a watch
    /// under way starts over so it follows the change.
    pub(super) async fn pull_requests_read(
        &mut self,
        project: String,
        read: Vec<PullRequest>,
        problem: Option<String>,
        rewatch: bool,
    ) {
        let mut next = self.book.clone();
        let mut changed = false;
        for pull in read {
            let Some(session_id) = pull.session_id.clone() else {
                continue;
            };
            if !next.sessions.iter().any(|session| session.id == session_id) {
                continue;
            }
            let kept = PullRequest {
                session_id: None,
                ..pull
            };
            if next.pull_requests.get(&session_id) != Some(&kept) {
                next.pull_requests.insert(session_id, kept);
                changed = true;
            }
        }
        if changed && let Err(error) = self.save(next.clone()).await {
            // Still told and still watched; only a restart would forget it.
            tracing::warn!(%error, "a session's pull request could not be saved");
            self.book.pull_requests = next.pull_requests;
        }
        let list = self.pull_requests_of(&project);
        self.emit(CodeEvent::PullRequests {
            project: project.clone(),
            list,
            problem,
        })
        .await;
        let watched = self
            .watches
            .keys()
            .any(|watched| projects::same(watched, &project));
        if rewatch
            && watched
            && let Err(error) = self.watch_pull_requests(&project, true)
        {
            tracing::debug!(%error, "a project's pull requests are no longer watched");
        }
    }

    /// Merges a session's pull request, on the owner's press. Refused unless it
    /// was last read as ready and the session is not at work, and read once more
    /// before anything is changed.
    pub(super) async fn merge_pull_request(
        &mut self,
        project: &str,
        number: u64,
    ) -> Result<(), String> {
        let pull = self
            .pull_requests_of(project)
            .into_iter()
            .find(|pull| pull.number == number)
            .ok_or(NOT_SOVRAS)?;
        let session_id = pull.session_id.clone().ok_or(NOT_SOVRAS)?;
        let refusal = if pull.attention() != Some(Attention::Ready) {
            Some(ship::NOT_READY_TO_MERGE)
        } else if self.busy(&session_id) {
            // A helper at work can save and push more at any moment.
            Some(ship::STILL_WORKING)
        } else if self.git_busy(&session_id) {
            Some(ship::ALREADY_RUNNING)
        } else if self.services.github.is_none() {
            Some(CONNECT_TO_MERGE)
        } else {
            None
        };
        let github = match (refusal, self.services.github.clone()) {
            (None, Some(github)) => github,
            (refusal, _) => {
                self.emit(CodeEvent::Shipping {
                    session_id,
                    step: Step::Merge,
                    state: ShipState::Failed(refusal.unwrap_or(CONNECT_TO_MERGE).to_owned()),
                })
                .await;
                return Ok(());
            }
        };
        let merge = Merge {
            project: self
                .known_project(project)
                .unwrap_or_else(|| project.to_owned()),
            session_id: session_id.clone(),
            pull,
            github,
            events: self.events.clone(),
            reports: self.reports.clone(),
        };
        let task = self.spawner.spawn(merge.run());
        self.git.insert(
            session_id,
            GitTask {
                task,
                refresh: false,
                removing: false,
            },
        );
        Ok(())
    }
}
