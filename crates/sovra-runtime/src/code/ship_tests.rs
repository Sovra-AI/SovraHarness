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

#[derive(Debug, Default)]
struct Script {
    signed_out: bool,
    requests: Vec<GitHubRequest>,
    /// Passed, failed, running.
    checks: (u32, u32, u32),
    /// The branch of the pull request that is open, once one is.
    open: Option<String>,
    merged: bool,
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

    fn requests(&self) -> Vec<GitHubRequest> {
        self.0.lock().unwrap().requests.clone()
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
                let open: Vec<_> = script
                    .open
                    .iter()
                    .filter(|open| !script.merged && Some(*open) == branch.as_ref())
                    .map(|open| json!({ "number": 7, "from_branch": open, "state": "open" }))
                    .collect();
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
                    "url": PAGE,
                    "checks": {
                        "known": true,
                        "passed": passed,
                        "still_running": running,
                        "did_not_pass": failures,
                    },
                }))
            }
            GitHubRequest::Merge { number, .. } => {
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
    let data = tempfile::tempdir().unwrap();
    let repo = repository();
    let online = online_copy(repo.path(), on_github);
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
                ..
            }]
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

    // One Sovra did not open is not merged by it.
    merge(8);
    assert!(matches!(
        next_for(&desk.client, |event| matches!(event, CodeEvent::Error(_))).await,
        CodeEvent::Error(message) if message.contains("did not open")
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
