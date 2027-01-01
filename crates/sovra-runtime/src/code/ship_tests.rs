//! A session's work on its way into the project or a pull request, through the
//! real actor and git. Every repository is made in a temporary folder for the
//! test, the "online copy" is a bare repository beside it, and GitHub is a
//! scripted stand-in: nothing here reaches a network, GitHub or a real project.

use std::sync::{Arc, Mutex};

use serde_json::json;
use sovra_core::code::pull_requests::PullRequest;
use sovra_core::code::ship::{self, ShipState, Step, Target};
use sovra_core::github::{
    DeviceCode, DevicePoll, GitHubAccount, GitHubConnector, GitHubError, GitHubKey, GitHubRequest,
    MergeMethod,
};

use super::*;
use crate::code::git::tests::repository;

/// An address that is only ever read, never contacted: pushes go to the bare
/// repository named as the push address beside it.
const GITHUB_ADDRESS: &str = "https://github.com/sovra-test/not-a-real-repository.git";
const PAGE: &str = "https://github.com/sovra-test/not-a-real-repository/pull/7";

fn run(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git is installed for these tests");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A bare repository standing in for the online copy of `repo`. With `github`
/// the project reads as kept on GitHub while every push still goes to the bare
/// repository.
fn online_copy(repo: &Path, github: bool) -> tempfile::TempDir {
    let online = tempfile::tempdir().unwrap();
    run(
        online.path(),
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    let bare = online.path().to_str().unwrap();
    if github {
        run(repo, &["remote", "add", "origin", GITHUB_ADDRESS]);
        run(repo, &["remote", "set-url", "--push", "origin", bare]);
    } else {
        run(repo, &["remote", "add", "origin", bare]);
    }
    online
}

const REPOSITORY: &str = "sovra-test/not-a-real-repository";

fn commit(letter: char) -> String {
    letter.to_string().repeat(40)
}

#[derive(Debug, Default)]
struct Script {
    signed_out: bool,
    requests: Vec<GitHubRequest>,
    /// Passed, failed, running.
    checks: (u32, u32, u32),
    /// The branch of the pull request that is open, once one is.
    open: Option<String>,
    merged: bool,
    /// The newest commit of pull request 7; `aaaa…` until a test says otherwise.
    head: Option<String>,
    /// Somebody pushes a commit in the moment before the next merge arrives.
    pushed_before_merge: bool,
    /// Pull requests that were open before Sovra asked, as GitHub lists them.
    existing: Vec<serde_json::Value>,
}

impl Script {
    fn head(&self) -> String {
        self.head.clone().unwrap_or_else(|| commit('a'))
    }
}

/// A pull request somebody opened before Sovra looked.
fn listed(number: u64, from_repo: &str, into: &str) -> serde_json::Value {
    json!({
        "number": number,
        "from_branch": "feat/side",
        "from_repo": from_repo,
        "into_branch": into,
        "main_branch": "main",
        "state": "open",
    })
}

/// GitHub as a script: one pull request, number 7.
#[derive(Debug, Default)]
struct FakeGitHub(Mutex<Script>);

impl FakeGitHub {
    fn with_checks(passed: u32, failed: u32, running: u32) -> Arc<Self> {
        let fake = Self::default();
        fake.0.lock().unwrap().checks = (passed, failed, running);
        Arc::new(fake)
    }

    fn set_checks(&self, passed: u32, failed: u32, running: u32) {
        self.0.lock().unwrap().checks = (passed, failed, running);
    }

    fn set_head(&self, letter: char) {
        self.0.lock().unwrap().head = Some(commit(letter));
    }

    fn requests(&self) -> Vec<GitHubRequest> {
        self.0.lock().unwrap().requests.clone()
    }

    fn count(&self, which: fn(&GitHubRequest) -> bool) -> usize {
        self.requests()
            .iter()
            .filter(|request| which(request))
            .count()
    }

    fn merges(&self) -> Vec<GitHubRequest> {
        self.requests()
            .into_iter()
            .filter(|request| matches!(request, GitHubRequest::Merge { .. }))
            .collect()
    }

    fn reads(&self) -> usize {
        self.requests()
            .iter()
            .filter(|request| matches!(request, GitHubRequest::ReadPullRequest { .. }))
            .count()
    }
}

#[async_trait::async_trait]
impl GitHubConnector for FakeGitHub {
    fn device_sign_in(&self) -> bool {
        false
    }
    fn restore(&self) -> Result<Option<GitHubAccount>, GitHubError> {
        Ok(None)
    }
    async fn start_device_sign_in(&self) -> Result<DeviceCode, GitHubError> {
        Err(GitHubError::Failed("not in this test".into()))
    }
    async fn poll_device_sign_in(&self, _: &DeviceCode) -> Result<DevicePoll, GitHubError> {
        Err(GitHubError::Failed("not in this test".into()))
    }
    async fn check_key(&self, _: &GitHubKey) -> Result<GitHubAccount, GitHubError> {
        Err(GitHubError::Failed("not in this test".into()))
    }
    fn save(&self, _: &GitHubAccount) -> Result<(), GitHubError> {
        Ok(())
    }
    fn forget(&self) -> Result<(), GitHubError> {
        Ok(())
    }
    fn access(&self) -> Option<GitHubKey> {
        None
    }
    async fn call(&self, request: GitHubRequest) -> Result<serde_json::Value, GitHubError> {
        let mut script = self.0.lock().unwrap();
        if script.signed_out {
            return Err(GitHubError::SignInNeeded(
                sovra_core::github::SIGN_IN_AGAIN.into(),
            ));
        }
        script.requests.push(request.clone());
        match request {
            GitHubRequest::ListPullRequests { repo, branch, .. } => {
                let mut open: Vec<_> = script
                    .existing
                    .iter()
                    .filter(|pull| pull["from_branch"].as_str() == branch.as_deref())
                    .cloned()
                    .collect();
                let ours = script.existing.iter().any(|pull| pull["number"] == 7);
                open.extend(
                    script
                        .open
                        .iter()
                        .filter(|open| !ours && !script.merged && Some(*open) == branch.as_ref())
                        .map(|open| {
                            json!({
                                "number": 7,
                                "from_branch": open,
                                "from_repo": repo.full(),
                                "into_branch": "main",
                                "main_branch": "main",
                                "state": "open",
                            })
                        }),
                );
                Ok(json!({ "ok": true, "repo": repo.full(), "pull_requests": open }))
            }
            GitHubRequest::CreatePullRequest {
                repo, from_branch, ..
            } => {
                script.open = Some(from_branch.clone());
                Ok(json!({
                    "ok": true,
                    "repo": repo.full(),
                    "number": 7,
                    "from_branch": from_branch,
                    "url": PAGE,
                }))
            }
            GitHubRequest::ReadPullRequest { repo, number } => {
                let (passed, failed, running) = script.checks;
                let failures: Vec<_> = (0..failed)
                    .map(|n| json!({ "name": format!("check {n}"), "result": "failure" }))
                    .collect();
                Ok(json!({
                    "ok": true,
                    "repo": repo.full(),
                    "number": number,
                    "title": "Add the export button",
                    "state": if script.merged { "closed" } else { "open" },
                    "merged": script.merged,
                    "from_branch": script.open.clone().unwrap_or_default(),
                    "head_commit": script.head(),
                    "url": PAGE,
                    "checks": {
                        "known": true,
                        "passed": passed,
                        "still_running": running,
                        "did_not_pass": failures,
                    },
                }))
            }
            GitHubRequest::Merge { number, head, .. } => {
                if std::mem::take(&mut script.pushed_before_merge) {
                    script.head = Some(commit('f'));
                }
                // As GitHub does: a merge that names a commit is refused when
                // the pull request has moved on from it.
                if head.is_some_and(|head| head != script.head()) {
                    return Err(GitHubError::Failed(
                        "Something on GitHub changed at the same moment.".into(),
                    ));
                }
                script.merged = true;
                Ok(json!({ "ok": true, "number": number, "merged": true }))
            }
            other => Err(GitHubError::Failed(format!("not scripted: {other:?}"))),
        }
    }
}

fn client_with_github(root: &Path, github: Option<Arc<FakeGitHub>>) -> crate::Client {
    crate::start_with_services(
        "test",
        AgentConfig::default(),
        crate::RuntimeServices {
            code: Some(CodeConfig {
                directory: root.to_owned(),
                files: Some(Arc::new(crate::code::turn::tests::Memory::default())),
                global_instructions: Vec::new(),
                global_commands: None,
                global_config: None,
                variables: Arc::default(),
                projects: Some(root.join("projects")),
                skill_files: None,
                home: None,
                skill_library: None,
                agent_files: None,
            }),
            github: github.map(|fake| fake as Arc<dyn GitHubConnector>),
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap()
}

/// A session in its own copy of the project `session` works in.
async fn copy_of(client: &crate::Client, session: &CodeSessionSummary) -> CodeSessionSummary {
    send(
        client,
        CodeCommand::NewWorktree {
            session_id: session.id.clone(),
            branch: "feat/side".into(),
        },
    );
    match next_for(client, |event| matches!(event, CodeEvent::Opened(_))).await {
        CodeEvent::Opened(side) => side,
        other => panic!("Expected the copy's session, got {other:?}"),
    }
}

fn ship_it(client: &crate::Client, session: &CodeSessionSummary, target: Target) {
    send(
        client,
        CodeCommand::Ship {
            session_id: session.id.clone(),
            target,
            message: "Add the export button".into(),
        },
    );
}

/// The steps of the session's plan as they are told, up to the end of the plan:
/// a failure, or `last` done.
async fn steps(
    client: &crate::Client,
    session: &CodeSessionSummary,
    last: Step,
) -> Vec<(Step, ShipState)> {
    let mut told = Vec::new();
    loop {
        let id = session.id.clone();
        let event = next_for(client, move |event| {
            matches!(event, CodeEvent::Shipping { session_id, .. } if *session_id == id)
        })
        .await;
        let CodeEvent::Shipping { step, state, .. } = event else {
            panic!("Expected a step, got {event:?}");
        };
        let over =
            matches!(state, ShipState::Failed(_)) || (step == last && state == ShipState::Done);
        told.push((step, state));
        if over {
            return told;
        }
    }
}

fn went_through(steps: &[Step]) -> Vec<(Step, ShipState)> {
    steps
        .iter()
        .flat_map(|step| [(*step, ShipState::Started), (*step, ShipState::Done)])
        .collect()
}

async fn pull_requests(client: &crate::Client) -> (Vec<PullRequest>, Option<String>) {
    match next_for(client, |event| {
        matches!(event, CodeEvent::PullRequests { .. })
    })
    .await
    {
        CodeEvent::PullRequests { list, problem, .. } => (list, problem),
        other => panic!("Expected the pull requests, got {other:?}"),
    }
}

/// A project kept "on GitHub", a session in its own copy with one new file, and
/// the stand-ins for the online copy and for GitHub.
struct Desk {
    client: crate::Client,
    repo: tempfile::TempDir,
    online: tempfile::TempDir,
    project: CodeSessionSummary,
    side: CodeSessionSummary,
    data: tempfile::TempDir,
}

async fn desk(github: Option<Arc<FakeGitHub>>, on_github: bool) -> Desk {
    desk_with(github, on_github, |_| {}).await
}

/// [`desk`], with `prepare` run on the project before Sovra opens it and before
/// the session's copy is made.
async fn desk_with(
    github: Option<Arc<FakeGitHub>>,
    on_github: bool,
    prepare: impl FnOnce(&Path),
) -> Desk {
    let data = tempfile::tempdir().unwrap();
    let repo = repository();
    let online = online_copy(repo.path(), on_github);
    prepare(repo.path());
    let client = client_with_github(&data.path().join("code"), github);
    let project = open(&client, repo.path()).await;
    let side = copy_of(&client, &project).await;
    std::fs::write(
        Path::new(&side.folder).join("export.rs"),
        "pub fn export() {}\n",
    )
    .unwrap();
    Desk {
        client,
        repo,
        online,
        project,
        side,
        data,
    }
}

#[tokio::test]
async fn ship_saves_then_pushes() {
    let desk = desk(None, false).await;
    ship_it(&desk.client, &desk.side, Target::Push);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Push).await,
        went_through(&[Step::Save, Step::Push])
    );
    let copy = Path::new(&desk.side.folder);
    assert_eq!(
        run(copy, &["status", "--porcelain"]),
        "",
        "everything is saved"
    );
    assert_eq!(
        run(copy, &["log", "-1", "--format=%s"]),
        "Add the export button"
    );
    assert_eq!(
        run(desk.online.path(), &["rev-parse", "refs/heads/feat/side"]),
        run(copy, &["rev-parse", "HEAD"]),
        "the session's branch is online"
    );
    assert_eq!(
        run(desk.online.path(), &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/feat/side",
        "and nothing else was pushed: not the project's branch"
    );
    assert_eq!(
        run(desk.repo.path(), &["log", "-1", "--format=%s"]),
        "First",
        "the project folder is untouched"
    );

    // Pressed again with nothing left to do: said so, and nothing runs.
    ship_it(&desk.client, &desk.side, Target::Push);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Push).await,
        [(Step::Push, ShipState::Failed(ship::NOTHING_TO_DO.into()))]
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn a_session_in_the_project_folder_saves_and_pushes_the_project() {
    let data = tempfile::tempdir().unwrap();
    let repo = repository();
    let online = online_copy(repo.path(), false);
    let client = client_with_github(&data.path().join("code"), None);
    let session = open(&client, repo.path()).await;
    std::fs::write(repo.path().join("export.rs"), "pub fn export() {}\n").unwrap();

    ship_it(&client, &session, Target::PushProject);
    assert_eq!(
        steps(&client, &session, Step::PushProject).await,
        went_through(&[Step::Save, Step::PushProject])
    );
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/main"]),
        run(repo.path(), &["rev-parse", "HEAD"])
    );
    // A pull request is not offered from the project folder itself.
    ship_it(&client, &session, Target::PullRequest);
    assert_eq!(
        steps(&client, &session, Step::OpenPullRequest).await,
        [(
            Step::OpenPullRequest,
            ShipState::Failed(ship::NOTHING_TO_DO.into())
        )]
    );
    stop(client).await;
}

#[tokio::test]
async fn ship_stops_at_a_failed_push_and_says_why() {
    let github = FakeGitHub::with_checks(1, 0, 0);
    let data = tempfile::tempdir().unwrap();
    let repo = repository();
    // Nowhere to push to.
    let client = client_with_github(&data.path().join("code"), Some(github.clone()));
    let project = open(&client, repo.path()).await;
    let side = copy_of(&client, &project).await;
    let copy = Path::new(&side.folder);
    std::fs::write(copy.join("export.rs"), "pub fn export() {}\n").unwrap();

    ship_it(&client, &side, Target::PullRequest);
    let told = steps(&client, &side, Step::OpenPullRequest).await;
    assert_eq!(
        told,
        [
            (Step::Save, ShipState::Started),
            (Step::Save, ShipState::Done),
            (Step::Push, ShipState::Started),
            (Step::Push, ShipState::Failed(ship::NO_REMOTE.into())),
        ],
        "the plan ends at the push: no pull request is tried"
    );
    assert_eq!(run(copy, &["status", "--porcelain"]), "", "the save stands");
    assert_eq!(github.requests(), Vec::new(), "GitHub was never asked");
    stop(client).await;
}

#[tokio::test]
async fn ship_to_project_brings_in_after_saving() {
    let desk = desk(None, false).await;
    ship_it(&desk.client, &desk.side, Target::BringIn);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::BringIn).await,
        went_through(&[Step::Save, Step::BringIn])
    );
    assert!(
        desk.repo.path().join("export.rs").is_file(),
        "the work is in the project folder"
    );
    assert_eq!(
        run(desk.online.path(), &["for-each-ref"]),
        "",
        "bringing in pushes nothing"
    );

    // The next press pushes the project, and only the project.
    ship_it(&desk.client, &desk.side, Target::PushProject);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::PushProject).await,
        went_through(&[Step::PushProject])
    );
    assert_eq!(
        run(desk.online.path(), &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/main"
    );
    assert_eq!(
        run(desk.online.path(), &["rev-parse", "refs/heads/main"]),
        run(desk.repo.path(), &["rev-parse", "HEAD"])
    );
    let _ = &desk.project;
    stop(desk.client).await;
}

#[tokio::test]
async fn open_pull_request_without_github_says_connect() {
    // No GitHub connection at all: the push still works.
    let desk = desk(None, true).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    let told = steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    assert_eq!(told[..4], went_through(&[Step::Save, Step::Push])[..]);
    assert_eq!(
        told[4..],
        [
            (Step::OpenPullRequest, ShipState::Started),
            (
                Step::OpenPullRequest,
                ShipState::Failed(ship::CONNECT_GITHUB.into())
            ),
        ]
    );
    assert_eq!(
        run(desk.online.path(), &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/feat/side"
    );
    stop(desk.client).await;

    // A connection nobody is signed in to says the same.
    let github = Arc::new(FakeGitHub::default());
    github.0.lock().unwrap().signed_out = true;
    let desk = self::desk(Some(github.clone()), true).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    let told = steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    assert_eq!(
        told.last(),
        Some(&(
            Step::OpenPullRequest,
            ShipState::Failed(ship::CONNECT_GITHUB.into())
        ))
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn a_project_kept_somewhere_else_is_pushed_but_gets_no_pull_request() {
    let github = FakeGitHub::with_checks(1, 0, 0);
    let desk = desk(Some(github.clone()), false).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    let told = steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    assert_eq!(
        told.last(),
        Some(&(
            Step::OpenPullRequest,
            ShipState::Failed(ship::NOT_ON_GITHUB.into())
        ))
    );
    assert_eq!(
        github.requests(),
        Vec::new(),
        "GitHub is not asked about it"
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn a_pull_request_is_opened_once_and_kept_for_the_session() {
    let github = FakeGitHub::with_checks(2, 0, 1);
    let desk = desk(Some(github.clone()), true).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::OpenPullRequest).await,
        went_through(&[Step::Save, Step::Push, Step::OpenPullRequest])
    );
    let (list, problem) = pull_requests(&desk.client).await;
    assert_eq!(problem, None);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].number, 7);
    assert_eq!(list[0].session_id.as_deref(), Some(desk.side.id.as_str()));
    assert_eq!(list[0].branch, "feat/side");
    assert_eq!(list[0].url, PAGE);
    assert_eq!(list[0].checks_line(), "2 passed, 1 running");
    let created: Vec<_> = github
        .requests()
        .into_iter()
        .filter(|request| matches!(request, GitHubRequest::CreatePullRequest { .. }))
        .collect();
    assert!(
        matches!(
            created.as_slice(),
            [GitHubRequest::CreatePullRequest { from_branch, draft: false, body, .. }]
                if from_branch == "feat/side" && body == "Opened from Sovra."
        ),
        "{created:?}"
    );

    // Pressed again: the pull request is there, so nothing is opened twice.
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::OpenPullRequest).await,
        [(
            Step::OpenPullRequest,
            ShipState::Failed(ship::NOTHING_TO_DO.into())
        )]
    );
    // More work saved and proposed: pushed to the same pull request.
    std::fs::write(Path::new(&desk.side.folder).join("more.rs"), "// more\n").unwrap();
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::OpenPullRequest).await,
        went_through(&[Step::Save, Step::Push, Step::OpenPullRequest])
    );
    let creates = github
        .requests()
        .iter()
        .filter(|request| matches!(request, GitHubRequest::CreatePullRequest { .. }))
        .count();
    assert_eq!(creates, 1, "the open one was found, not a second opened");
    stop(desk.client).await;

    // Sovra still knows it after a restart, before GitHub is asked anything.
    let again = client_with_github(&desk.data.path().join("code"), None);
    send(&again, CodeCommand::Load);
    let (list, _) = pull_requests(&again).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].number, 7);
    assert_eq!(list[0].session_id.as_deref(), Some(desk.side.id.as_str()));
    stop(again).await;
}

#[tokio::test]
async fn merge_uses_the_merge_method() {
    let github = FakeGitHub::with_checks(3, 1, 0);
    let desk = desk(Some(github.clone()), true).await;
    let project = desk.repo.path().canonicalize().unwrap();
    let project = project.to_str().unwrap().to_owned();
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    let (list, _) = pull_requests(&desk.client).await;
    assert_eq!(list[0].checks_line(), "3 passed, 1 failed");

    let merge = |number: u64| {
        send(
            &desk.client,
            CodeCommand::MergePullRequest {
                project: project.clone(),
                number,
            },
        );
    };
    let merges = || {
        github
            .requests()
            .into_iter()
            .filter(|request| matches!(request, GitHubRequest::Merge { .. }))
            .collect::<Vec<_>>()
    };

    // A failing check: refused before GitHub is asked to change anything.
    merge(7);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Merge).await,
        [(
            Step::Merge,
            ShipState::Failed(ship::NOT_READY_TO_MERGE.into())
        )]
    );
    assert_eq!(merges(), Vec::new());

    let watch = |on: bool| {
        send(
            &desk.client,
            CodeCommand::WatchPullRequests {
                project: project.clone(),
                on,
            },
        );
    };
    // The checks pass and the watch reads it: now it is ready.
    github.set_checks(4, 0, 0);
    watch(true);
    loop {
        let (list, _) = pull_requests(&desk.client).await;
        if list[0].checks_line() == "4 passed" {
            break;
        }
    }
    watch(false);
    tokio::time::sleep(Duration::from_millis(200)).await;

    // But one fails again before the press lands: it is read once more first,
    // and what GitHub says now decides, not what the window last showed.
    github.set_checks(3, 1, 0);
    merge(7);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Merge).await,
        [
            (Step::Merge, ShipState::Started),
            (
                Step::Merge,
                ShipState::Failed(ship::NOT_READY_TO_MERGE.into())
            ),
        ]
    );
    assert_eq!(merges(), Vec::new());

    // Ready for good.
    github.set_checks(4, 0, 0);
    watch(true);
    loop {
        let (list, _) = pull_requests(&desk.client).await;
        if list[0].checks_line() == "4 passed" {
            break;
        }
    }
    watch(false);
    tokio::time::sleep(Duration::from_millis(200)).await;
    merge(7);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Merge).await,
        went_through(&[Step::Merge])
    );
    assert!(
        matches!(
            merges().as_slice(),
            [GitHubRequest::Merge {
                number: 7,
                method: MergeMethod::Merge,
                head: Some(head),
                ..
            }] if *head == commit('a')
        ),
        "{:?}",
        merges()
    );
    loop {
        let (list, _) = pull_requests(&desk.client).await;
        if list[0].merged {
            break;
        }
    }
    assert_eq!(
        run(desk.repo.path(), &["log", "-1", "--format=%s"]),
        "First",
        "merging on GitHub changes nothing in the project folder"
    );

    // One that belongs to no session here is not merged by Sovra.
    merge(8);
    assert!(matches!(
        next_for(&desk.client, |event| matches!(event, CodeEvent::Error(_))).await,
        CodeEvent::Error(message) if message.contains("does not belong to a session")
    ));
    assert_eq!(merges().len(), 1);
    stop(desk.client).await;
}

#[tokio::test]
async fn watching_stops_when_asked() {
    // A check that never finishes keeps the watch looking.
    let github = FakeGitHub::with_checks(1, 0, 1);
    let desk = desk(Some(github.clone()), true).await;
    let project = desk.repo.path().canonicalize().unwrap();
    let project = project.to_str().unwrap().to_owned();
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    pull_requests(&desk.client).await;
    let before = github.reads();

    let watch = |on: bool| {
        send(
            &desk.client,
            CodeCommand::WatchPullRequests {
                project: project.clone(),
                on,
            },
        );
    };
    watch(true);
    tokio::time::timeout(Duration::from_secs(10), async {
        while github.reads() < before + 3 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the watch looks again and again while a check runs");

    watch(false);
    // Let a look already under way finish, then nothing more is asked.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stopped = github.reads();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(github.reads(), stopped, "no look after the page was left");
    assert!(
        !github
            .requests()
            .iter()
            .any(|request| request.changes_things()
                && !matches!(request, GitHubRequest::CreatePullRequest { .. })),
        "watching only ever reads"
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn a_session_that_is_not_there_or_a_project_nobody_opened_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let client = client_with_github(&data.path().join("code"), None);
    send(
        &client,
        CodeCommand::Ship {
            session_id: "nobody".into(),
            target: Target::Push,
            message: "x".into(),
        },
    );
    assert!(matches!(
        next_for(&client, |_| false).await,
        CodeEvent::Error(_)
    ));
    send(
        &client,
        CodeCommand::WatchPullRequests {
            project: "/not/a/project".into(),
            on: true,
        },
    );
    assert!(matches!(
        next_for(&client, |_| false).await,
        CodeEvent::Error(_)
    ));
    stop(client).await;
}

#[tokio::test]
async fn each_step_adds_a_line_to_the_conversation_before_its_outcome() {
    let data = tempfile::tempdir().unwrap();
    let repo = repository();
    let client = client_with_github(&data.path().join("code"), None);
    let project = open(&client, repo.path()).await;
    let side = copy_of(&client, &project).await;
    std::fs::write(Path::new(&side.folder).join("export.rs"), "// new\n").unwrap();
    ship_it(&client, &side, Target::Push);
    let mut said = Vec::new();
    loop {
        let id = side.id.clone();
        let event = next_for(&client, move |event| {
            matches!(event,
                CodeEvent::Notice { session_id, .. } | CodeEvent::Shipping { session_id, .. }
                    if *session_id == id)
        })
        .await;
        match event {
            CodeEvent::Notice { text, .. } => said.push(text),
            CodeEvent::Shipping {
                state: ShipState::Failed(why),
                ..
            } => {
                assert_eq!(why, ship::NO_REMOTE);
                break;
            }
            CodeEvent::Shipping { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        said,
        [
            "Changes saved.".to_owned(),
            format!("Push did not go through. {}", ship::NO_REMOTE),
        ]
    );
    stop(client).await;
}

/// The steps of a plan as [`steps`] gives them, and every line the plan added
/// to the session's conversation.
async fn told(
    client: &crate::Client,
    session: &CodeSessionSummary,
    last: Step,
) -> (Vec<(Step, ShipState)>, Vec<String>) {
    let mut went = Vec::new();
    let mut said = Vec::new();
    loop {
        let id = session.id.clone();
        let event = next_for(client, move |event| {
            matches!(event,
                CodeEvent::Notice { session_id, .. } | CodeEvent::Shipping { session_id, .. }
                    if *session_id == id)
        })
        .await;
        match event {
            CodeEvent::Notice { text, .. } => said.push(text),
            CodeEvent::Shipping { step, state, .. } => {
                let over = matches!(state, ShipState::Failed(_))
                    || (step == last && state == ShipState::Done);
                went.push((step, state));
                if over {
                    return (went, said);
                }
            }
            other => panic!("{other:?}"),
        }
    }
}

/// Puts the project's own branch online, as its owner would have long ago.
fn put_main_online(repo: &Path) {
    run(
        repo,
        &["push", "--quiet", "--set-upstream", "origin", "main"],
    );
}

fn project_of(desk: &Desk) -> String {
    let project = desk.repo.path().canonicalize().unwrap();
    project.to_str().unwrap().to_owned()
}

fn merge(desk: &Desk, number: u64) {
    send(
        &desk.client,
        CodeCommand::MergePullRequest {
            project: project_of(desk),
            number,
        },
    );
}

fn watch(desk: &Desk, on: bool) {
    send(
        &desk.client,
        CodeCommand::WatchPullRequests {
            project: project_of(desk),
            on,
        },
    );
}

/// Watches until the session's pull request reads as `line`, then stops.
async fn watched_until(desk: &Desk, line: &str) -> PullRequest {
    watch(desk, true);
    let read = loop {
        let (list, _) = pull_requests(&desk.client).await;
        if list[0].checks_line() == line {
            break list[0].clone();
        }
    };
    watch(desk, false);
    tokio::time::sleep(Duration::from_millis(200)).await;
    read
}

#[tokio::test]
async fn a_copy_that_follows_the_projects_branch_never_pushes_onto_main() {
    // Git makes every new branch follow the one it was made from, so the copy
    // Sovra makes follows the project's main branch.
    let desk = desk_with(None, false, |repo| {
        put_main_online(repo);
        run(repo, &["config", "branch.autoSetupMerge", "always"]);
    })
    .await;
    let copy = Path::new(&desk.side.folder);
    assert_eq!(
        run(copy, &["config", "--get", "branch.feat/side.merge"]),
        "refs/heads/main"
    );
    let main = run(desk.online.path(), &["rev-parse", "refs/heads/main"]);

    ship_it(&desk.client, &desk.side, Target::Push);
    let (went, said) = told(&desk.client, &desk.side, Step::Push).await;
    assert_eq!(went, went_through(&[Step::Save, Step::Push]));
    assert_eq!(
        said,
        [
            "Changes saved.",
            "This session's work was pushed (feat/side to origin)."
        ],
        "the owner is told where it went"
    );
    assert_eq!(
        run(desk.online.path(), &["rev-parse", "refs/heads/main"]),
        main,
        "the project's main branch online does not have the session's work"
    );
    assert_eq!(
        run(desk.online.path(), &["rev-parse", "refs/heads/feat/side"]),
        run(copy, &["rev-parse", "HEAD"])
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn a_copy_whose_branch_follows_main_online_is_pushed_as_itself_and_says_so() {
    let desk = desk_with(None, false, put_main_online).await;
    let copy = Path::new(&desk.side.folder);
    // What a helper can run, and what git does for a branch made from
    // `origin/main`.
    run(copy, &["branch", "--quiet", "-u", "origin/main"]);
    let main = run(desk.online.path(), &["rev-parse", "refs/heads/main"]);

    ship_it(&desk.client, &desk.side, Target::Push);
    let (went, said) = told(&desk.client, &desk.side, Step::Push).await;
    assert_eq!(went, went_through(&[Step::Save, Step::Push]));
    assert_eq!(
        said.last().map(String::as_str),
        Some(
            "This session's work was pushed (feat/side to origin, as a branch of its own; it \
             followed main there before and main was not changed)."
        )
    );
    assert_eq!(
        run(desk.online.path(), &["rev-parse", "refs/heads/main"]),
        main,
        "main online is untouched"
    );
    assert_eq!(
        run(desk.online.path(), &["rev-parse", "refs/heads/feat/side"]),
        run(copy, &["rev-parse", "HEAD"])
    );

    // It is online under its own name now, so nothing is left to push.
    ship_it(&desk.client, &desk.side, Target::Push);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Push).await,
        [(Step::Push, ShipState::Failed(ship::NOTHING_TO_DO.into()))]
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn a_saved_copy_level_with_main_online_still_has_to_be_pushed_before_a_pull_request() {
    let github = FakeGitHub::with_checks(1, 0, 0);
    let desk = desk_with(Some(github.clone()), true, put_main_online).await;
    let copy = Path::new(&desk.side.folder);
    run(copy, &["add", "export.rs"]);
    run(copy, &["commit", "--quiet", "-m", "Add the export button"]);
    // Following main online and level with what was pushed there: the branch
    // itself is still nowhere online.
    run(copy, &["branch", "--quiet", "-u", "origin/main"]);
    run(copy, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    assert_eq!(run(copy, &["rev-list", "--count", "@{u}..HEAD"]), "0");

    ship_it(&desk.client, &desk.side, Target::PullRequest);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::OpenPullRequest).await,
        went_through(&[Step::Push, Step::OpenPullRequest]),
        "the push is not skipped"
    );
    assert_eq!(
        run(desk.online.path(), &["rev-parse", "refs/heads/feat/side"]),
        run(copy, &["rev-parse", "HEAD"])
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn ship_stops_when_the_online_copy_has_work_this_computer_lacks() {
    let data = tempfile::tempdir().unwrap();
    let repo = repository();
    let online = online_copy(repo.path(), false);
    put_main_online(repo.path());
    // Someone else pushes from another copy.
    let other = tempfile::tempdir().unwrap();
    let bare = online.path().to_str().unwrap();
    run(other.path(), &["clone", "--quiet", bare, "."]);
    run(other.path(), &["config", "user.name", "Someone Else"]);
    run(
        other.path(),
        &["config", "user.email", "else@sovra.invalid"],
    );
    run(other.path(), &["config", "commit.gpgsign", "false"]);
    std::fs::write(other.path().join("theirs.txt"), "theirs\n").unwrap();
    run(other.path(), &["add", "theirs.txt"]);
    run(other.path(), &["commit", "--quiet", "-m", "Theirs"]);
    run(other.path(), &["push", "--quiet", "origin", "main"]);
    let theirs = run(online.path(), &["rev-parse", "refs/heads/main"]);

    let client = client_with_github(&data.path().join("code"), None);
    let session = open(&client, repo.path()).await;
    std::fs::write(repo.path().join("export.rs"), "pub fn export() {}\n").unwrap();
    ship_it(&client, &session, Target::PushProject);
    let (went, said) = told(&client, &session, Step::PushProject).await;
    assert_eq!(
        went[..3],
        went_through(&[Step::Save, Step::PushProject])[..3]
    );
    let (Step::PushProject, ShipState::Failed(why)) = &went[3] else {
        panic!("{went:?}");
    };
    assert!(why.starts_with("Nothing was pushed."), "{why}");
    assert!(why.contains("does not have yet"), "{why}");
    assert!(!why.contains(bare), "no address is shown: {why}");
    assert_eq!(
        said.last(),
        Some(&format!("Push did not go through. {why}")),
        "and the conversation says the same"
    );
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/main"]),
        theirs,
        "their work is still there: nothing was forced"
    );
    assert_eq!(
        run(repo.path(), &["log", "-1", "--format=%s"]),
        "Add the export button",
        "the save stands"
    );
    stop(client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn ship_stops_when_the_online_copy_turns_the_push_away() {
    use std::os::unix::fs::PermissionsExt;

    let github = FakeGitHub::with_checks(1, 0, 0);
    let desk = desk(Some(github.clone()), true).await;
    // An online copy that takes no pushes, as a protected branch does.
    let hook = desk.online.path().join("hooks").join("pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    ship_it(&desk.client, &desk.side, Target::PullRequest);
    let went = steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    assert_eq!(went[..3], went_through(&[Step::Save, Step::Push])[..3]);
    let (Step::Push, ShipState::Failed(why)) = &went[3] else {
        panic!("{went:?}");
    };
    assert!(
        why.contains("does not take changes pushed straight to this branch"),
        "{why}"
    );
    assert_eq!(went.len(), 4, "no pull request is tried after it");
    assert_eq!(run(desk.online.path(), &["for-each-ref"]), "");
    assert_eq!(github.requests(), Vec::new(), "GitHub was never asked");
    stop(desk.client).await;
}

#[tokio::test]
async fn a_copy_off_any_branch_is_saved_but_not_pushed() {
    let desk = desk(None, false).await;
    let copy = Path::new(&desk.side.folder);
    run(copy, &["checkout", "--quiet", "--detach"]);
    ship_it(&desk.client, &desk.side, Target::Push);
    let went = steps(&desk.client, &desk.side, Step::Push).await;
    assert_eq!(
        went.last(),
        Some(&(Step::Push, ShipState::Failed(ship::NO_BRANCH.into())))
    );
    assert_eq!(
        run(desk.online.path(), &["for-each-ref"]),
        "",
        "nothing was pushed"
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn an_archived_session_is_refused_before_anything_runs() {
    let desk = desk(None, false).await;
    send(
        &desk.client,
        CodeCommand::Archive {
            session_id: desk.side.id.clone(),
        },
    );
    next_for(&desk.client, |event| {
        matches!(event, CodeEvent::Archived { .. })
    })
    .await;
    ship_it(&desk.client, &desk.side, Target::Push);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Push).await,
        [(
            Step::Push,
            ShipState::Failed("Resume this session first, then try again.".into())
        )]
    );
    assert_eq!(run(desk.online.path(), &["for-each-ref"]), "");
    assert_eq!(
        run(Path::new(&desk.side.folder), &["log", "-1", "--format=%s"]),
        "First",
        "nothing was saved either"
    );
    stop(desk.client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_second_session_waits_while_one_of_the_project_is_mid_plan() {
    use std::os::unix::fs::PermissionsExt;

    // The project's own check before a push takes a while, so the first plan
    // is still running when the second is pressed.
    let hooks = tempfile::tempdir().unwrap();
    let hook = hooks.path().join("pre-push");
    std::fs::write(&hook, "#!/bin/sh\nsleep 4\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let desk = desk_with(None, false, |repo| {
        run(
            repo,
            &["config", "core.hooksPath", hooks.path().to_str().unwrap()],
        );
    })
    .await;
    send(
        &desk.client,
        CodeCommand::NewWorktree {
            session_id: desk.project.id.clone(),
            branch: "feat/other".into(),
        },
    );
    let CodeEvent::Opened(other) =
        next_for(&desk.client, |event| matches!(event, CodeEvent::Opened(_))).await
    else {
        panic!("Expected the second copy's session");
    };
    std::fs::write(Path::new(&other.folder).join("other.rs"), "// other\n").unwrap();

    ship_it(&desk.client, &desk.side, Target::Push);
    ship_it(&desk.client, &other, Target::BringIn);
    assert_eq!(
        steps(&desk.client, &other, Step::BringIn).await,
        [(
            Step::BringIn,
            ShipState::Failed(crate::code::agents::PROJECT_BUSY.into())
        )]
    );
    assert!(
        !desk.repo.path().join("other.rs").exists(),
        "nothing of the second session reached the project"
    );
    // Only saving is let through meanwhile: it touches nothing but its own copy.
    ship_it(&desk.client, &other, Target::Save);
    assert_eq!(
        steps(&desk.client, &other, Step::Save).await,
        went_through(&[Step::Save])
    );
    // The first plan is not disturbed.
    let first = steps(&desk.client, &desk.side, Step::Push).await;
    assert_eq!(first.last(), Some(&(Step::Push, ShipState::Done)));
    assert_eq!(
        run(desk.online.path(), &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/feat/side"
    );
    stop(desk.client).await;
}

#[tokio::test]
async fn a_new_pull_request_with_no_checks_yet_is_not_ready_and_not_merged() {
    // Just pushed: GitHub has started no check yet.
    let github = FakeGitHub::with_checks(0, 0, 0);
    let desk = desk(Some(github.clone()), true).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    let (list, _) = pull_requests(&desk.client).await;
    assert_eq!(list[0].checks_line(), "Checks not known yet");
    assert_eq!(list[0].attention(), None, "not counted as ready to merge");

    merge(&desk, 7);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Merge).await,
        [(
            Step::Merge,
            ShipState::Failed(ship::NOT_READY_TO_MERGE.into())
        )]
    );
    assert_eq!(github.merges(), Vec::new());

    // The checks start a moment later: the next look sees them.
    github.set_checks(0, 0, 2);
    assert_eq!(
        watched_until(&desk, "2 running").await.attention(),
        None,
        "still not ready"
    );

    // A project that runs no checks at all: still none after the wait, on the
    // same commit, and only then is it ready.
    github.set_checks(0, 0, 0);
    let settled = watched_until(&desk, "No checks").await;
    assert_eq!(
        settled.attention(),
        Some(sovra_core::code::pull_requests::Attention::Ready)
    );

    // More work is pushed: the new commit has no check yet, so the press that
    // follows is refused after reading it again, and nothing is merged.
    github.set_head('b');
    merge(&desk, 7);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Merge).await,
        [
            (Step::Merge, ShipState::Started),
            (
                Step::Merge,
                ShipState::Failed(ship::NOT_READY_TO_MERGE.into())
            ),
        ]
    );
    assert_eq!(github.merges(), Vec::new());
    stop(desk.client).await;
}

#[tokio::test]
async fn a_commit_pushed_while_merging_is_not_merged_unchecked() {
    let github = FakeGitHub::with_checks(4, 0, 0);
    let desk = desk(Some(github.clone()), true).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    steps(&desk.client, &desk.side, Step::OpenPullRequest).await;
    let (list, _) = pull_requests(&desk.client).await;
    assert_eq!(list[0].head, Some(commit('a')));

    // A commit lands between Sovra's last read and the merge reaching GitHub.
    github.0.lock().unwrap().pushed_before_merge = true;
    merge(&desk, 7);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Merge).await,
        [
            (Step::Merge, ShipState::Started),
            (
                Step::Merge,
                ShipState::Failed("Something on GitHub changed at the same moment.".into())
            ),
        ]
    );
    assert!(
        matches!(
            github.merges().as_slice(),
            [GitHubRequest::Merge { head: Some(head), .. }] if *head == commit('a')
        ),
        "the merge named the commit whose checks were read: {:?}",
        github.merges()
    );
    assert!(!github.0.lock().unwrap().merged, "nothing was merged");

    // Pressed again: the new commit is read, with its checks, and merged.
    loop {
        let (list, _) = pull_requests(&desk.client).await;
        if list[0].open() {
            break;
        }
    }
    merge(&desk, 7);
    assert_eq!(
        steps(&desk.client, &desk.side, Step::Merge).await,
        went_through(&[Step::Merge])
    );
    assert!(matches!(
        github.merges().last(),
        Some(GitHubRequest::Merge { head: Some(head), .. }) if *head == commit('f')
    ));
    stop(desk.client).await;
}

#[tokio::test]
async fn a_pull_request_already_open_for_the_same_thing_is_taken_up_and_said_so() {
    let github = FakeGitHub::with_checks(2, 0, 0);
    {
        let mut script = github.0.lock().unwrap();
        script.existing = vec![listed(7, REPOSITORY, "main")];
        script.open = Some("feat/side".into());
    }
    let desk = desk(Some(github.clone()), true).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    let (went, said) = told(&desk.client, &desk.side, Step::OpenPullRequest).await;
    assert_eq!(
        went,
        went_through(&[Step::Save, Step::Push, Step::OpenPullRequest])
    );
    assert_eq!(
        said.last(),
        Some(&ship::found_notice(7, "main", PAGE)),
        "the owner is told it was found, and where it goes"
    );
    assert_eq!(
        github.count(|request| matches!(request, GitHubRequest::CreatePullRequest { .. })),
        0,
        "a second one is not opened"
    );
    let (list, _) = pull_requests(&desk.client).await;
    assert_eq!(list[0].number, 7);
    assert_eq!(list[0].session_id.as_deref(), Some(desk.side.id.as_str()));
    stop(desk.client).await;
}

#[tokio::test]
async fn a_pull_request_somebody_opened_for_something_else_is_left_alone() {
    let github = FakeGitHub::with_checks(2, 0, 0);
    // From the same branch name: one into a release branch, and one from
    // somebody's own copy of the repository.
    github.0.lock().unwrap().existing = vec![
        listed(9, REPOSITORY, "release/1.0"),
        listed(11, "mallory/not-a-real-repository", "main"),
    ];
    let desk = desk(Some(github.clone()), true).await;
    ship_it(&desk.client, &desk.side, Target::PullRequest);
    let (went, said) = told(&desk.client, &desk.side, Step::OpenPullRequest).await;
    assert_eq!(
        went,
        went_through(&[Step::Save, Step::Push, Step::OpenPullRequest])
    );
    assert_eq!(
        said.last(),
        Some(&format!("Pull request opened: {PAGE}")),
        "Sovra opened its own"
    );
    assert_eq!(
        github.count(|request| matches!(request, GitHubRequest::CreatePullRequest { .. })),
        1
    );
    let (list, _) = pull_requests(&desk.client).await;
    assert_eq!(
        list.iter().map(|pull| pull.number).collect::<Vec<_>>(),
        [7],
        "only its own is kept for the session"
    );
    assert_eq!(
        github.count(|request| matches!(
            request,
            GitHubRequest::ReadPullRequest { number: 9 | 11, .. }
        )),
        0,
        "the others are not even read"
    );

    // Neither is merged from here, ready or not.
    for theirs in [9, 11] {
        merge(&desk, theirs);
        assert!(matches!(
            next_for(&desk.client, |event| matches!(event, CodeEvent::Error(_))).await,
            CodeEvent::Error(message) if message.contains("does not belong to a session")
        ));
    }
    assert_eq!(github.merges(), Vec::new());
    stop(desk.client).await;
}
