//! A person's own private plugin repository is read with their GitHub connection,
//! while public repositories stay unsigned even when they are signed in.

use super::*;
use sovra_core::github::{
    DeviceCode, DevicePoll, GitHubAccount, GitHubConnector, GitHubError, GitHubKey, GitHubRequest,
};

const ACCESS: &str = "gho_test_access_for_private_plugins";

/// Signed in to GitHub (or not); every other GitHub action is out of scope here.
#[derive(Debug)]
struct SignedIn(Option<&'static str>);

#[async_trait::async_trait]
impl GitHubConnector for SignedIn {
    fn device_sign_in(&self) -> bool {
        false
    }
    fn access(&self) -> Option<GitHubKey> {
        self.0.and_then(GitHubKey::new)
    }
    fn restore(&self) -> Result<Option<GitHubAccount>, GitHubError> {
        Ok(None)
    }
    async fn start_device_sign_in(&self) -> Result<DeviceCode, GitHubError> {
        Err(GitHubError::Failed("not used".into()))
    }
    async fn poll_device_sign_in(&self, _: &DeviceCode) -> Result<DevicePoll, GitHubError> {
        Err(GitHubError::Failed("not used".into()))
    }
    async fn check_key(&self, _: &GitHubKey) -> Result<GitHubAccount, GitHubError> {
        Err(GitHubError::Failed("not used".into()))
    }
    fn save(&self, _: &GitHubAccount) -> Result<(), GitHubError> {
        Ok(())
    }
    fn forget(&self) -> Result<(), GitHubError> {
        Ok(())
    }
    async fn call(&self, _: GitHubRequest) -> Result<serde_json::Value, GitHubError> {
        Err(GitHubError::Failed("not used".into()))
    }
}

/// `owner/secret` exists only for requests signed with [`ACCESS`], like a private
/// repository; its files are served by the contents API. `owner/skills` is public.
fn routes() -> BTreeMap<String, Vec<u8>> {
    let mut routes = BTreeMap::from([
        (
            "/api/repos/owner/skills".to_owned(),
            br#"{"default_branch":"main","private":false}"#.to_vec(),
        ),
        (
            "/api/repos/owner/secret".to_owned(),
            br#"{"default_branch":"main","description":"My own helpers","private":true}"#.to_vec(),
        ),
    ]);
    github_commit_in(
        &mut routes,
        "owner/skills",
        FIRST,
        &[("notes", "Take tidy notes.")],
    );
    let mut private = BTreeMap::new();
    github_commit_in(
        &mut private,
        "owner/secret",
        SECOND,
        &[("diary", "Keep my diary.")],
    );
    for (path, body) in private {
        let path = match path.strip_prefix(&format!("/raw/owner/secret/{SECOND}/")) {
            Some(file) => format!("/api/repos/owner/secret/contents/{file}?ref={SECOND}"),
            None => path,
        };
        routes.insert(format!("signed:{path}"), body);
    }
    routes
}

fn signed(request: &str) -> bool {
    request
        .to_ascii_lowercase()
        .contains(&format!("authorization: bearer {ACCESS}"))
}

/// Answers like GitHub: signed requests also see `signed:` routes.
fn serve(listener: tokio::net::TcpListener, raw_requests: Arc<Mutex<Vec<String>>>) {
    let routes = routes();
    tokio::runtime::Handle::current().spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.expect("test fixture");
            let mut buffer = vec![0; 8192];
            let length = socket.read(&mut buffer).await.expect("test fixture");
            let request = String::from_utf8_lossy(&buffer[..length]).into_owned();
            let path = request
                .split_whitespace()
                .nth(1)
                .expect("test fixture")
                .to_owned();
            let body = routes.get(&path).cloned().or_else(|| {
                signed(&request)
                    .then(|| routes.get(&format!("signed:{path}")).cloned())
                    .flatten()
            });
            raw_requests.lock().expect("test fixture").push(request);
            let head = match &body {
                Some(body) => format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                ),
                None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .into(),
            };
            socket
                .write_all(head.as_bytes())
                .await
                .expect("test fixture");
            socket
                .write_all(&body.unwrap_or_default())
                .await
                .expect("test fixture");
        }
    });
}

fn client(root: &str, access: Option<&'static str>) -> Client {
    sovra_runtime::start_with_services(
        "plugin-private-test",
        AgentConfig::default(),
        RuntimeServices {
            plugins: Some(Arc::new(Store::default())),
            plugin_hosts: sovra_core::plugins::GitHubHosts {
                api: format!("{root}/api"),
                raw: format!("{root}/raw"),
            },
            github: Some(Arc::new(SignedIn(access))),
            ..RuntimeServices::default()
        },
    )
    .expect("runtime starts")
}

async fn add(client: &Client, address: &str) -> PluginEvent {
    client
        .send(Command::Plugins(PluginCommand::AddFromGitHub {
            address: address.into(),
        }))
        .expect("runtime is running");
    let events = until(client, |event| {
        matches!(event, PluginEvent::Added { .. } | PluginEvent::Error(_))
    })
    .await;
    match events.last() {
        Some(Event::Plugins(event)) => event.clone(),
        other => panic!("expected an add result: {other:?}"),
    }
}

#[tokio::test]
async fn a_private_repository_is_added_with_the_persons_github_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let raw_requests = Arc::new(Mutex::new(Vec::new()));
    serve(listener, raw_requests.clone());
    let client = client(&root, Some(ACCESS));
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;

    // Public first: signed in or not, a public read never carries the access.
    let public = add(&client, "https://github.com/owner/skills").await;
    assert!(matches!(public, PluginEvent::Added { .. }), "{public:?}");
    assert!(
        raw_requests
            .lock()
            .unwrap()
            .iter()
            .all(|request| !carries_github_credential(request)),
        "a public repository is read without the person's GitHub access"
    );

    raw_requests.lock().unwrap().clear();
    let private = add(&client, "https://github.com/owner/secret").await;
    let PluginEvent::Added {
        id,
        package,
        enabled,
        ..
    } = private
    else {
        panic!("the private repository is added: {private:?}");
    };
    assert_eq!(id, "io.github.owner.secret");
    assert!(
        !enabled,
        "a private plugin is added switched off, like any other"
    );
    assert_eq!(package.skills[0].instructions, "Keep my diary.");
    let requests = raw_requests.lock().unwrap().clone();
    assert!(
        requests
            .iter()
            .any(|request| request.contains("/contents/skills/diary/SKILL.md") && signed(request)),
        "private files come from the contents API with the access: {requests:#?}"
    );
    assert!(
        requests
            .iter()
            .filter(|request| signed(request))
            .all(|request| request.contains("/api/repos/owner/secret")),
        "the access only goes with requests for the private repository"
    );
    client.send(Command::Shutdown).unwrap();
}

#[tokio::test]
async fn a_private_repository_asks_to_connect_github_when_signed_out() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    serve(listener, Arc::new(Mutex::new(Vec::new())));
    let client = client(&root, None);
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    let refused = add(&client, "https://github.com/owner/secret").await;
    let PluginEvent::Error(text) = refused else {
        panic!("a private repository cannot be read signed out: {refused:?}");
    };
    assert!(
        text.contains("If it is private, connect GitHub on Connections first"),
        "{text}"
    );
    client.send(Command::Shutdown).unwrap();
}

#[tokio::test]
async fn a_repository_the_person_cannot_see_says_so() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    serve(listener, Arc::new(Mutex::new(Vec::new())));
    let client = client(&root, Some(ACCESS));
    until(&client, |event| matches!(event, PluginEvent::Loaded(_))).await;
    let refused = add(&client, "https://github.com/someone/hidden").await;
    let PluginEvent::Error(text) = refused else {
        panic!("an invisible repository is refused: {refused:?}");
    };
    assert!(text.contains("your GitHub account can't see it"), "{text}");
    client.send(Command::Shutdown).unwrap();
}
