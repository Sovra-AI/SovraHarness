//! The GitHub connection through the real runtime, with a scripted connector.

#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design"
)]

use std::sync::Arc;
use std::sync::Mutex;

use sovra_core::github::{
    DeviceCode, DevicePoll, GitHubAccount, GitHubCommand, GitHubConnector, GitHubError,
    GitHubEvent, GitHubKey, GitHubRequest, GitHubState,
};
use sovra_core::{AgentConfig, Command, Event};
use sovra_runtime::{Client, RuntimeServices};

#[derive(Debug, Default)]
struct Script {
    saved: Option<GitHubAccount>,
    polls: usize,
    /// Checks that answer "still waiting" before the person presses Authorize.
    waits: usize,
    requests: Vec<GitHubRequest>,
    matching_issue: bool,
}

#[derive(Debug, Default)]
struct FakeGitHub(Mutex<Script>);

fn octocat() -> GitHubAccount {
    GitHubAccount {
        login: "octocat".into(),
        name: "Mona".into(),
    }
}

#[async_trait::async_trait]
impl GitHubConnector for FakeGitHub {
    fn device_sign_in(&self) -> bool {
        true
    }
    fn access(&self) -> Option<GitHubKey> {
        None
    }
    fn restore(&self) -> Result<Option<GitHubAccount>, GitHubError> {
        Ok(self.0.lock().unwrap().saved.clone())
    }
    async fn start_device_sign_in(&self) -> Result<DeviceCode, GitHubError> {
        Ok(DeviceCode {
            device_code: "device".into(),
            user_code: "WDJB-MJHT".into(),
            verification_uri: "https://github.com/login/device".into(),
            interval_secs: 0,
            expires_in_secs: 900,
        })
    }
    async fn poll_device_sign_in(&self, _: &DeviceCode) -> Result<DevicePoll, GitHubError> {
        let mut script = self.0.lock().unwrap();
        script.polls += 1;
        if script.polls <= script.waits {
            Ok(DevicePoll::Waiting)
        } else {
            Ok(DevicePoll::Done(octocat()))
        }
    }
    async fn check_key(&self, key: &GitHubKey) -> Result<GitHubAccount, GitHubError> {
        if key.as_str() == "ghp_good" {
            Ok(octocat())
        } else {
            Err(GitHubError::Failed("GitHub didn't accept that key.".into()))
        }
    }
    fn save(&self, account: &GitHubAccount) -> Result<(), GitHubError> {
        self.0.lock().unwrap().saved = Some(account.clone());
        Ok(())
    }
    fn forget(&self) -> Result<(), GitHubError> {
        self.0.lock().unwrap().saved = None;
        Ok(())
    }
    async fn call(&self, request: GitHubRequest) -> Result<serde_json::Value, GitHubError> {
        let mut script = self.0.lock().unwrap();
        let answer = match &request {
            GitHubRequest::Search { query, .. } if script.matching_issue => {
                let signature = query.split_whitespace().last().unwrap();
                serde_json::json!({
                    "incomplete": false, "total": 1,
                    "results": [{
                        "title": format!("Sovra internal error [{signature}]"),
                        "repo": "Sovra-AI/SovraHarness",
                        "number": 43,
                        "pull_request": false
                    }]
                })
            }
            GitHubRequest::Search { .. } => serde_json::json!({
                "incomplete": false, "total": 0, "results": []
            }),
            GitHubRequest::CreateIssue { .. } => serde_json::json!({"number": 42}),
            _ => serde_json::Value::Null,
        };
        script.requests.push(request);
        Ok(answer)
    }
}

fn start(github: Arc<FakeGitHub>) -> Client {
    sovra_runtime::start_with_services(
        "test",
        AgentConfig::default(),
        RuntimeServices {
            github: Some(github),
            ..RuntimeServices::default()
        },
    )
    .unwrap()
}

/// The next GitHub event, skipping other events.
fn next(client: &Client) -> GitHubEvent {
    loop {
        if let Event::GitHub(event) = client.events().recv_blocking().unwrap() {
            return event;
        }
    }
}

/// The next GitHub state change, skipping other events.
fn next_state(client: &Client) -> GitHubState {
    loop {
        if let GitHubEvent::Changed {
            state,
            device_sign_in,
        } = next(client)
        {
            assert!(device_sign_in);
            return state;
        }
    }
}

fn send(client: &Client, command: GitHubCommand) {
    client.send(Command::GitHub(command)).unwrap();
}

#[test]
fn connect_on_githubs_page_then_disconnect() {
    let github = Arc::new(FakeGitHub::default());
    let client = start(github.clone());
    assert_eq!(
        next_state(&client),
        GitHubState::NotConnected,
        "loads on start"
    );

    send(&client, GitHubCommand::Connect);
    assert_eq!(
        next_state(&client),
        GitHubState::Connecting {
            code: "WDJB-MJHT".into(),
            url: "https://github.com/login/device".into(),
        }
    );
    assert_eq!(
        next(&client),
        GitHubEvent::OpenSignIn {
            url: "https://github.com/login/device".into(),
            code: "WDJB-MJHT".into(),
        },
        "the browser opens with the code to type"
    );
    assert_eq!(next_state(&client), GitHubState::Connected(octocat()));
    assert_eq!(
        github.0.lock().unwrap().saved,
        Some(octocat()),
        "kept for next time"
    );

    send(&client, GitHubCommand::Disconnect);
    assert_eq!(next_state(&client), GitHubState::NotConnected);
    assert_eq!(github.0.lock().unwrap().saved, None, "forgotten");
}

#[test]
fn cancel_stops_waiting_and_nothing_connects_later() {
    let github = Arc::new(FakeGitHub::default());
    github.0.lock().unwrap().waits = usize::MAX;
    let client = start(github.clone());
    assert_eq!(next_state(&client), GitHubState::NotConnected);

    send(&client, GitHubCommand::Connect);
    assert!(matches!(
        next_state(&client),
        GitHubState::Connecting { .. }
    ));
    send(&client, GitHubCommand::Cancel);
    assert_eq!(next_state(&client), GitHubState::NotConnected);
    assert_eq!(github.0.lock().unwrap().saved, None);
}

#[test]
fn a_pasted_key_is_checked_and_a_bad_one_says_why() {
    let github = Arc::new(FakeGitHub::default());
    let client = start(github.clone());
    assert_eq!(next_state(&client), GitHubState::NotConnected);

    send(
        &client,
        GitHubCommand::UseKey(GitHubKey::new("nope").unwrap()),
    );
    assert_eq!(next_state(&client), GitHubState::CheckingKey);
    assert_eq!(next_state(&client), GitHubState::NotConnected);
    assert_eq!(
        next(&client),
        GitHubEvent::Notice("GitHub didn't accept that key.".into())
    );

    send(
        &client,
        GitHubCommand::UseKey(GitHubKey::new(" ghp_good ").unwrap()),
    );
    assert_eq!(next_state(&client), GitHubState::CheckingKey);
    assert_eq!(next_state(&client), GitHubState::Connected(octocat()));
    assert_eq!(github.0.lock().unwrap().saved, Some(octocat()));
}

#[test]
fn a_saved_account_is_connected_on_start() {
    let github = Arc::new(FakeGitHub::default());
    github.0.lock().unwrap().saved = Some(octocat());
    let client = start(github);
    assert_eq!(next_state(&client), GitHubState::Connected(octocat()));
}

#[test]
fn automatic_reports_require_consent_and_reuse_matching_issues() {
    // Exercise the real panic hook in a child process to isolate it from parallel tests.
    for matching_issue in [false, true] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "github::bug_report_child",
                "--ignored",
                "--nocapture",
            ])
            .env(
                "SOVRA_TEST_MATCHING_CRASH_ISSUE",
                if matching_issue { "yes" } else { "no" },
            )
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed;"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[tokio::test]
#[ignore = "run in an isolated process because it installs the desktop panic hook"]
async fn bug_report_child() {
    async fn wait_for_event(client: &Client, mut predicate: impl FnMut(GitHubEvent) -> bool) {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Event::GitHub(event) = client.events().recv().await.unwrap()
                    && predicate(event)
                {
                    break;
                }
            }
        })
        .await
        .expect("timed out waiting for crash reporting");
    }
    let Some(matching_issue) = std::env::var_os("SOVRA_TEST_MATCHING_CRASH_ISSUE") else {
        return;
    };
    let matching_issue = matching_issue == "yes";
    let directory = tempfile::tempdir().unwrap();
    let storage =
        sovra_runtime::BugReportStorage::install(directory.path().to_owned(), "0.32.0").unwrap();
    let _ = std::panic::catch_unwind(|| panic!("private contents in panic payload"));

    let github = Arc::new(FakeGitHub(Mutex::new(Script {
        saved: Some(octocat()),
        matching_issue,
        ..Script::default()
    })));
    let client = sovra_runtime::start_with_services(
        "test",
        AgentConfig::default(),
        RuntimeServices {
            github: Some(github.clone()),
            bug_reports: Some(storage),
            ..RuntimeServices::default()
        },
    )
    .unwrap();
    let mut connected = false;
    let mut pending = false;
    wait_for_event(&client, |event| {
        connected |= matches!(&event, GitHubEvent::Changed { state: GitHubState::Connected(account), .. }
            if account == &octocat());
        pending |= matches!(&event, GitHubEvent::BugReports(state)
            if !state.automatic && state.pending.is_some());
        connected && pending
    }).await;
    // The first load emits pending state. Confirm the persisted payload excludes
    // panic text, then seed the production source path for the network test.
    let path = directory.path().join("pending.json");
    let recorded = std::fs::read_to_string(&path).unwrap();
    assert!(!recorded.contains("private contents"));
    let report = sovra_core::bug_reports::CrashReport::new(
        "0.32.0",
        "linux",
        "x86_64",
        "crates/sovra-ui/src/shell.rs",
        12,
    );
    std::fs::write(path, serde_json::to_vec(&report).unwrap()).unwrap();
    assert_eq!(github.0.lock().unwrap().requests, []);
    if matching_issue {
        send(&client, GitHubCommand::PostBugReport(report.clone()));
    } else {
        send(&client, GitHubCommand::SetAutomaticBugReports(true));
    }
    wait_for_event(&client, |event| {
        matches!(event, GitHubEvent::BugReports(state) if state.automatic != matching_issue
            && state.issue == Some(if matching_issue { 43 } else { 42 })
            && state.pending.is_none())
    })
    .await;
    if !matching_issue {
        send(&client, GitHubCommand::SetAutomaticBugReports(false));
        wait_for_event(
            &client,
            |event| matches!(event, GitHubEvent::BugReports(state) if !state.automatic),
        )
        .await;
    }
    let script = github.0.lock().unwrap();
    assert_eq!(script.requests.len(), if matching_issue { 1 } else { 2 });
    if let Some(GitHubRequest::CreateIssue { repo, body, .. }) = script.requests.get(1) {
        assert_eq!(repo.full(), "Sovra-AI/SovraHarness");
        assert_eq!(body, &report.issue_body());
    }
}
