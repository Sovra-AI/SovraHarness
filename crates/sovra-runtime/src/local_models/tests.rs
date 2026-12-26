//! Real child startup and ownership, without an installed model or external network.
use super::*;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// How long a test waits for a child to start, exit or let go of its port. Kept
/// under the 30-second startup deadline in `ensure_ready`, so passing still proves
/// an early exit is reported before that deadline. It is not tighter because
/// macOS checks each freshly written script and test binary before running it,
/// which under a loaded full run took several seconds on its own.
const TEST_DEADLINE: Duration = Duration::from_secs(20);

fn connection() -> ModelConnection {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut connection = ModelConnection::new("test", sovra_core::models::ProviderKind::Ollama);
    connection.base_url = format!("http://{}", listener.local_addr().unwrap());
    connection
}

#[tokio::test]
async fn missing_installation_is_actionable_and_remote_connections_do_not_launch() {
    let servers = LocalModelServers::new(vec![]);
    let mut connection = connection();
    assert!(
        servers
            .ensure_ready(&connection)
            .await
            .unwrap_err()
            .0
            .contains("Install")
    );
    connection.base_url = "http://remote.invalid:11434".into();
    servers.ensure_ready(&connection).await.unwrap();
    connection.base_url = "http://localhost:1234/v1".into();
    connection.kind = sovra_core::models::ProviderKind::OpenAiCompatible;
    servers.ensure_ready(&connection).await.unwrap();
    assert!(servers.children.lock().await.is_empty());
}

#[cfg(unix)]
fn program(directory: &std::path::Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let path = directory.join("ollama");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[cfg(unix)]
#[tokio::test]
async fn starts_once_reuses_restarts_and_cleans_up_only_owned_servers() {
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .replace('\'', "'\\''");
    let program = program(
        dir.path(),
        &format!("exec '{exe}' --ignored --exact local_models::tests::serve"),
    );
    let servers = LocalModelServers::new(vec![program]);
    let connection = connection();
    let (a, b) = tokio::join!(
        servers.ensure_ready(&connection),
        servers.ensure_ready(&connection)
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(servers.children.lock().await.len(), 1);
    let address = sovra_providers::ollama_bind_address(&connection).unwrap();
    let pid = servers.children.lock().await[&address].child.id().unwrap();
    // Closing the terminal that started Sovra ends every program in Sovra's own group.
    let process = nix::unistd::Pid::from_raw(i32::try_from(pid).unwrap());
    assert_eq!(nix::unistd::getpgid(Some(process)), Ok(process));
    servers.ensure_ready(&connection).await.unwrap();
    assert_eq!(
        servers.children.lock().await[&address].child.id(),
        Some(pid)
    );
    // An independent manager must reuse this server without taking ownership.
    let other = LocalModelServers::new(vec![]);
    other.ensure_ready(&connection).await.unwrap();
    assert!(other.children.lock().await.is_empty());
    drop(other);
    servers
        .children
        .lock()
        .await
        .get_mut(&address)
        .unwrap()
        .child
        .kill()
        .await
        .unwrap();
    servers.ensure_ready(&connection).await.unwrap();
    assert_ne!(
        servers.children.lock().await[&address].child.id(),
        Some(pid)
    );
    drop(servers);
    tokio::time::timeout(TEST_DEADLINE, async {
        while tokio::net::TcpStream::connect(&address).await.is_ok() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn early_exit_is_reported_without_waiting_for_the_chat_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let servers = LocalModelServers::new(vec![program(dir.path(), "exit 1")]);
    let result = tokio::time::timeout(TEST_DEADLINE, servers.ensure_ready(&connection()))
        .await
        .unwrap();
    assert!(result.unwrap_err().0.contains("exited"));
    assert!(servers.children.lock().await.is_empty());
}

#[tokio::test]
#[ignore = "child-process fixture, launched only by the ownership test"]
#[expect(
    clippy::disallowed_methods,
    reason = "isolated child fixture receives the bind address from its parent"
)]
async fn serve() {
    let address = std::env::var("OLLAMA_HOST").unwrap();
    let listener = tokio::net::TcpListener::bind(address).await.unwrap();
    if std::env::var_os("SOVRA_TEST_START_DELAY").is_some() {
        sleep(Duration::from_secs(3)).await;
    }
    loop {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut input = [0; 4096];
        let count = stream.read(&mut input).await.unwrap_or(0);
        if count == 0 {
            continue;
        }
        let body = r#"{"version":"test"}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(response.as_bytes()).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn slow_initialization_can_outlast_one_health_probe() {
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .replace('\'', "'\\''");
    let program = program(
        dir.path(),
        &format!(
            "export SOVRA_TEST_START_DELAY=1\nexec '{exe}' --ignored --exact local_models::tests::serve"
        ),
    );
    let servers = LocalModelServers::new(vec![program]);
    tokio::time::timeout(TEST_DEADLINE, servers.ensure_ready(&connection()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(servers.children.lock().await.len(), 1);
}

/// A stand-in server that answers the version question after `delay` and
/// counts how often it was asked.
async fn counting_server(
    delay: Duration,
) -> (
    ModelConnection,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinSet<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut connection = ModelConnection::new("test", sovra_core::models::ProviderKind::Ollama);
    connection.base_url = format!("http://{}", listener.local_addr().unwrap());
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = hits.clone();
    let mut server = tokio::task::JoinSet::new();
    server.spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut input = [0; 4096];
            if stream.read(&mut input).await.unwrap_or(0) == 0 {
                continue;
            }
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            sleep(delay).await;
            let body = r#"{"version":"test"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    (connection, hits, server)
}

/// Regression (8.9): every model call asked the server again, one at a time.
#[tokio::test]
async fn a_server_that_just_answered_is_not_asked_before_every_call() {
    let (connection, hits, _server) = counting_server(Duration::ZERO).await;
    let servers = LocalModelServers::new(vec![]);
    for _ in 0..20 {
        servers.ensure_ready(&connection).await.unwrap();
    }
    let asked = hits.load(std::sync::atomic::Ordering::SeqCst);
    assert!((1..=2).contains(&asked), "asked {asked} times");
}

/// A server someone else runs that does not answer in time is still reported.
#[tokio::test]
async fn a_server_sovra_did_not_start_that_does_not_answer_is_reported() {
    let (connection, _hits, _server) = counting_server(Duration::from_secs(30)).await;
    let servers = LocalModelServers::new(vec![]);
    let error = servers.ensure_ready(&connection).await.unwrap_err();
    assert!(error.0.contains("not responding"), "{error:?}");
}

/// A stand-in for Ollama that loads a model when asked to and then says how much
/// room it made. Returns the requests it was sent, in order.
async fn ollama(
    says: Option<u64>,
) -> (
    ModelConnection,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    tokio::task::JoinSet<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut connection = ModelConnection::new("test", sovra_core::models::ProviderKind::Ollama);
    connection.base_url = format!("http://{}", listener.local_addr().unwrap());
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    let mut server = tokio::task::JoinSet::new();
    server.spawn(async move {
        let mut loaded = false;
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut input = [0; 4096];
            let count = stream.read(&mut input).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&input[..count]).into_owned();
            let line = request.lines().next().unwrap_or_default().to_owned();
            let body = if line.starts_with("POST /api/generate") {
                loaded = true;
                serde_json::json!({"done": true})
            } else if line.starts_with("GET /api/ps") {
                let models = if loaded {
                    vec![serde_json::json!({"model": "small:latest", "context_length": says})]
                } else {
                    vec![]
                };
                serde_json::json!({"models": models})
            } else {
                serde_json::json!({"version": "test"})
            }
            .to_string();
            seen.lock().unwrap().push(line);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    (connection, asked, server)
}

/// Regression: Sovra planned for the 262,144 tokens a model was trained on while the
/// server had made room for 65,536 and dropped the start of a long chat unnoticed.
#[tokio::test]
async fn the_room_a_server_made_is_asked_for_once_and_the_model_loaded_first() {
    let (connection, asked, _server) = ollama(Some(65_536)).await;
    let servers = LocalModelServers::new(vec![]);
    for _ in 0..3 {
        assert_eq!(
            servers.loaded_context(&connection, "small").await,
            Some(65_536)
        );
    }
    let asked = asked.lock().unwrap().clone();
    let count = |start: &str| asked.iter().filter(|line| line.starts_with(start)).count();
    assert_eq!(count("POST /api/generate"), 1, "{asked:?}");
    assert_eq!(
        count("GET /api/ps"),
        2,
        "before and after loading: {asked:?}"
    );
}

#[tokio::test]
async fn a_server_that_does_not_say_is_not_asked_to_load_again_and_again() {
    let (connection, asked, _server) = ollama(None).await;
    let servers = LocalModelServers::new(vec![]);
    for _ in 0..3 {
        assert_eq!(servers.loaded_context(&connection, "small").await, None);
    }
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 4, "version, loaded, load, loaded: {asked:?}");
    let mut remote = connection.clone();
    remote.base_url = "https://models.example.com".into();
    assert_eq!(servers.loaded_context(&remote, "small").await, None);
}
