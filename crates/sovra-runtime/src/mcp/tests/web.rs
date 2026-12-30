//! Web addresses, driven through the real actor against a tiny HTTP server on
//! this computer that a test scripts one request at a time.

use std::sync::Mutex;

use super::*;

#[derive(Debug, Clone)]
struct Hit {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

impl Hit {
    /// The MCP method of a posted request, if it is one.
    fn rpc(&self) -> Option<String> {
        serde_json::from_str::<Value>(&self.body)
            .ok()?
            .get("method")?
            .as_str()
            .map(str::to_owned)
    }
}

struct Server {
    origin: String,
    hits: Arc<Mutex<Vec<Hit>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    fn mcp(&self) -> String {
        format!("{}/mcp", self.origin)
    }

    fn hits(&self) -> Vec<Hit> {
        self.hits.lock().expect("hits").clone()
    }

    fn saw(&self, path: &str) -> bool {
        self.hits().iter().any(|hit| hit.path == path)
    }
}

/// Starts a server; `answer` gets each request and the server's own origin.
async fn serve(answer: impl Fn(&Hit, &str) -> Vec<u8> + Send + Sync + 'static) -> Server {
    serve_slowly(answer, |_| Duration::ZERO).await
}

/// As [`serve`], waiting `delay` before each answer.
async fn serve_slowly(
    answer: impl Fn(&Hit, &str) -> Vec<u8> + Send + Sync + 'static,
    delay: impl Fn(&Hit) -> Duration + Send + Sync + 'static,
) -> Server {
    let delay = Arc::new(delay);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let origin = format!(
        "http://127.0.0.1:{}",
        listener.local_addr().expect("address").port()
    );
    let hits = Arc::new(Mutex::new(Vec::new()));
    let (seen, base, answer) = (Arc::clone(&hits), origin.clone(), Arc::new(answer));
    let handle = tokio::runtime::Handle::current();
    let connections = handle.clone();
    let task = handle.spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (seen, base, answer) = (Arc::clone(&seen), base.clone(), Arc::clone(&answer));
            let delay = Arc::clone(&delay);
            drop(connections.spawn(async move {
                let Some(hit) = read_request(&mut stream).await else {
                    return;
                };
                seen.lock().expect("hits").push(hit.clone());
                tokio::time::sleep(delay(&hit)).await;
                let _ = stream.write_all(&answer(&hit, &base)).await;
                let _ = stream.shutdown().await;
            }));
        }
    });
    Server { origin, hits, task }
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<Hit> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    let head_end = loop {
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let path = first.next()?.split('?').next()?.to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length: usize = headers
        .get("content-length")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    while bytes.len() < head_end + length {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Some(Hit {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&bytes[head_end..]).into_owned(),
    })
}

fn http(status: u16, extra_headers: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn json_reply(value: &Value) -> Vec<u8> {
    http(200, "", &value.to_string())
}

fn tools_reply() -> Vec<u8> {
    json_reply(&json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [
        {"name": "echo", "description": "Repeats a note", "inputSchema": {"type": "object"}}
    ]}}))
}

fn text_reply(text: &str) -> Vec<u8> {
    json_reply(
        &json!({"jsonrpc": "2.0", "id": 1, "result": {"content": [{"type": "text", "text": text}]}}),
    )
}

/// An address that asks for a sign-in and names its own sign-in details.
fn unauthorized(origin: &str) -> Vec<u8> {
    http(
        401,
        &format!(
            "WWW-Authenticate: Bearer resource_metadata=\"{origin}/.well-known/oauth-protected-resource/mcp\"\r\n"
        ),
        "",
    )
}

/// A service that wants a sign-in, with `details` as its sign-in document.
async fn signing_in(details: impl Fn(&str) -> Value + Send + Sync + 'static) -> Server {
    serve(move |hit, origin| match hit.path.as_str() {
        "/mcp" => unauthorized(origin),
        "/.well-known/oauth-protected-resource/mcp" => json_reply(&json!({
            "resource": format!("{origin}/mcp"),
            "authorization_servers": [format!("{origin}/as")],
        })),
        "/.well-known/oauth-authorization-server/as" => json_reply(&details(origin)),
        "/register" => http(201, "", r#"{"client_id":"fixture-client"}"#),
        _ => http(404, "", ""),
    })
    .await
}

fn honest_details(origin: &str) -> Value {
    json!({
        "issuer": format!("{origin}/as"),
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/token"),
        "registration_endpoint": format!("{origin}/register"),
        "code_challenge_methods_supported": ["S256"],
    })
}

impl Fixture {
    fn connect(&self, address: &str) -> String {
        self.runtime.handle(McpCommand::Connect {
            name: String::new(),
            address: address.to_owned(),
            secret: None,
        });
        service_id_for(&check_service_address(address).expect("address").url)
    }

    /// Every MCP event already delivered, without waiting.
    pub(super) fn delivered(&self) -> Vec<McpEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if let Event::Mcp(event) = event {
                events.push(event);
            }
        }
        events
    }
}

fn opened_a_page(events: &[McpEvent]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, McpEvent::OpenSignIn { .. }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_cannot_have_an_unsafe_address_opened_or_asked() {
    type Details = fn(&str) -> Value;
    let cases: [(&str, Details); 6] = [
        ("a share, not a web page", |origin| {
            let mut details = honest_details(origin);
            details["authorization_endpoint"] = json!("smb://attacker/share");
            details
        }),
        ("a file on this computer", |origin| {
            let mut details = honest_details(origin);
            details["authorization_endpoint"] = json!("file:///etc/passwd");
            details
        }),
        ("a plain-http sign-in page elsewhere", |origin| {
            let mut details = honest_details(origin);
            details["authorization_endpoint"] = json!("http://login.example/authorize");
            details
        }),
        ("a plain-http token address elsewhere", |origin| {
            let mut details = honest_details(origin);
            details["token_endpoint"] = json!("http://login.example/token");
            details
        }),
        ("a registration address on the local network", |origin| {
            let mut details = honest_details(origin);
            details["registration_endpoint"] = json!("https://192.168.1.1/register");
            details
        }),
        ("a name and password inside the address", |origin| {
            let mut details = honest_details(origin);
            details["token_endpoint"] = json!(format!(
                "{}/token",
                origin.replace("http://", "http://user:pw@")
            ));
            details
        }),
    ];
    for (what, details) in cases {
        let server = signing_in(details).await;
        let fixture = fixture_in(temp_dir("unsafe-endpoint"));
        let id = fixture.connect(&server.mcp());
        let failed = fixture
            .service_where(&id, |service| service.phase == McpPhase::Failed)
            .await;
        assert_eq!(failed.message, ConnectFailure::SignIn.text(), "{what}");
        assert!(!opened_a_page(&fixture.delivered()), "{what}");
        assert!(!server.saw("/register"), "{what}: nothing is registered");
        assert!(!server.saw("/authorize"), "{what}: nothing is fetched");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_does_not_match_or_is_not_protected_is_not_begun() {
    type Details = fn(&str) -> Value;
    let cases: [(Details, ConnectFailure); 3] = [
        (
            |origin| {
                let mut details = honest_details(origin);
                details["issuer"] = json!(format!("{origin}/another"));
                details
            },
            ConnectFailure::SignInMismatch,
        ),
        (
            |origin| {
                let mut details = honest_details(origin);
                details["code_challenge_methods_supported"] = json!(["plain"]);
                details
            },
            ConnectFailure::UnsafeSignIn,
        ),
        (
            |origin| {
                let mut details = honest_details(origin);
                details
                    .as_object_mut()
                    .expect("details")
                    .remove("code_challenge_methods_supported");
                details
            },
            ConnectFailure::UnsafeSignIn,
        ),
    ];
    for (number, (details, expected)) in cases.into_iter().enumerate() {
        let server = signing_in(details).await;
        let fixture = fixture_in(temp_dir(&format!("not-protected-{number}")));
        let id = fixture.connect(&server.mcp());
        let failed = fixture
            .service_where(&id, |s| s.phase == McpPhase::Failed)
            .await;
        assert_eq!(failed.message, expected.text());
        assert!(!opened_a_page(&fixture.delivered()));
        assert!(!server.saw("/register"), "Sovra did not introduce itself");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_details_about_another_service_are_not_used() {
    let server = serve(|hit, origin| match hit.path.as_str() {
        "/mcp" => unauthorized(origin),
        "/.well-known/oauth-protected-resource/mcp" => json_reply(&json!({
            "resource": "https://notes.example.org/mcp",
            "authorization_servers": [format!("{origin}/as")],
        })),
        _ => http(404, "", ""),
    })
    .await;
    let fixture = fixture_in(temp_dir("another-resource"));
    let id = fixture.connect(&server.mcp());
    let failed = fixture
        .service_where(&id, |s| s.phase == McpPhase::Failed)
        .await;
    assert_eq!(failed.message, ConnectFailure::SignInMismatch.text());
    assert!(!server.saw("/.well-known/oauth-authorization-server/as"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_document_on_the_local_network_is_never_fetched() {
    let server = serve(|hit, _| match hit.path.as_str() {
        "/mcp" => http(
            401,
            "WWW-Authenticate: Bearer resource_metadata=\"http://169.254.169.254/latest/meta-data\"\r\n",
            "",
        ),
        _ => http(404, "", ""),
    })
    .await;
    let fixture = fixture_in(temp_dir("unsafe-metadata"));
    let id = fixture.connect(&server.mcp());
    let failed = fixture
        .service_where(&id, |service| service.phase == McpPhase::Failed)
        .await;
    assert_eq!(failed.message, ConnectFailure::SignIn.text());
    assert_eq!(server.hits().len(), 1, "only the service itself was asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn starting_up_never_opens_a_sign_in_page() {
    let server = signing_in(honest_details).await;
    let dir = temp_dir("quiet-start");
    let address = check_service_address(&server.mcp()).expect("address").url;
    let id = service_id_for(&address);
    let saved = json!({"version": CATALOGUE_VERSION, "services": [
        {"id": id, "name": "Recipes", "address": address, "issuer": ""}
    ]});
    std::fs::write(dir.join("services.json"), saved.to_string()).expect("saved list");
    let fixture = fixture_in(dir);
    fixture.runtime.handle(McpCommand::Load);
    let waiting = fixture
        .service_where(&id, |service| {
            service.phase != McpPhase::Saved && service.phase != McpPhase::Connecting
        })
        .await;
    assert_eq!(waiting.phase, McpPhase::NeedsSignIn);
    assert!(!opened_a_page(&fixture.delivered()));
    assert!(!server.saw("/register"), "nothing is registered unasked");

    // The person presses Sign in: now the page opens.
    fixture
        .runtime
        .handle(McpCommand::SignIn { id: id.clone() });
    let url = fixture
        .until(|event| match event {
            McpEvent::OpenSignIn { service_id, url } if *service_id == id => Some(url.clone()),
            _ => None,
        })
        .await;
    assert!(
        url.starts_with(&format!("{}/authorize?", server.origin)),
        "{url}"
    );
    assert!(server.saw("/register"));
}

#[tokio::test(flavor = "multi_thread")]
async fn connecting_again_through_the_form_keeps_pasted_headers() {
    let server = serve(|hit, _| match hit.rpc().as_deref() {
        Some("tools/list") => tools_reply(),
        _ => http(404, "", ""),
    })
    .await;
    let fixture = fixture_in(temp_dir("kept-headers"));
    let text = json!({"mcpServers": {"notes": {
        "url": server.mcp(), "headers": {"X-Api-Key": "hdr-hunter2"}
    }}});
    fixture.runtime.handle(McpCommand::Import {
        text: text.to_string(),
    });
    let id = service_id_for(&check_service_address(&server.mcp()).expect("address").url);
    fixture
        .service_where(&id, |service| service.phase == McpPhase::Connected)
        .await;
    let before = server.hits().len();

    assert_eq!(fixture.connect(&server.mcp()), id);
    fixture
        .service_where(&id, |service| service.phase == McpPhase::Connecting)
        .await;
    let again = fixture
        .service_where(&id, |service| service.phase == McpPhase::Connected)
        .await;
    assert_eq!(again.header_names, ["X-Api-Key"]);
    let hits = server.hits();
    assert!(hits.len() > before);
    for hit in &hits[before..] {
        assert_eq!(
            hit.headers.get("x-api-key").map(String::as_str),
            Some("hdr-hunter2"),
            "{} {}",
            hit.method,
            hit.path
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_sign_in_during_a_tool_call_shows_the_sign_in_button() {
    let server = serve(|hit, _| match hit.rpc().as_deref() {
        Some("tools/list") => tools_reply(),
        Some("tools/call") => http(401, "", ""),
        _ => http(404, "", ""),
    })
    .await;
    let fixture = fixture_in(temp_dir("expired"));
    let id = fixture.connect(&server.mcp());
    fixture
        .service_where(&id, |service| service.phase == McpPhase::Connected)
        .await;
    assert_eq!(
        fixture.call(&id, "echo").await,
        ConnectFailure::SignIn.text()
    );
    let after = fixture
        .service_where(&id, |service| service.phase != McpPhase::Connected)
        .await;
    assert_eq!(after.phase, McpPhase::NeedsSignIn);
    assert!(
        !opened_a_page(&fixture.delivered()),
        "no page opens by itself"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_that_forgot_its_session_is_connected_again() {
    let sessions = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let issued = Arc::clone(&sessions);
    let server = serve(move |hit, _| {
        let legacy = hit.headers.get("mcp-protocol-version").map(String::as_str)
            == Some(PROTOCOL_LEGACY);
        if !legacy {
            return http(
                400,
                "",
                r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"unsupported protocol version"}}"#,
            );
        }
        let current = format!("session-{}", issued.load(std::sync::atomic::Ordering::SeqCst));
        let session = hit.headers.get("mcp-session-id").cloned().unwrap_or_default();
        match hit.rpc().as_deref() {
            Some("initialize") => {
                let number = issued.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                let body = json!({"jsonrpc": "2.0", "id": 1, "result": {
                    "protocolVersion": PROTOCOL_LEGACY, "capabilities": {},
                    "serverInfo": {"name": "Legacy notes"}
                }});
                http(
                    200,
                    &format!("Mcp-Session-Id: session-{number}\r\n"),
                    &body.to_string(),
                )
            }
            Some("notifications/initialized") => http(202, "", ""),
            Some("tools/list") if session == current => tools_reply(),
            // The service "restarted" after the first session: it is forgotten.
            Some("tools/call") if session == "session-1" => http(404, "", ""),
            Some("tools/call") if session == current => text_reply("after the restart"),
            _ => http(400, "", ""),
        }
    })
    .await;
    let fixture = fixture_in(temp_dir("lost-session"));
    let id = fixture.connect(&server.mcp());
    fixture
        .service_where(&id, |service| service.phase == McpPhase::Connected)
        .await;
    // The call that found the session gone is made again on the new one: the
    // person (and the model) just get the answer.
    assert_eq!(fixture.call(&id, "echo").await, "after the restart");
    assert_eq!(sessions.load(std::sync::atomic::Ordering::SeqCst), 2);
    let calls = |server: &Server| {
        server
            .hits()
            .iter()
            .filter(|hit| hit.rpc().as_deref() == Some("tools/call"))
            .count()
    };
    assert_eq!(
        calls(&server),
        2,
        "once on the old session, once on the new"
    );
    assert_eq!(fixture.call(&id, "echo").await, "after the restart");
    assert_eq!(sessions.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_is_made_again_only_once() {
    // Every session is forgotten at once: connecting again never helps.
    let server = serve(move |hit, _| match hit.rpc().as_deref() {
        _ if hit.headers.get("mcp-protocol-version").map(String::as_str)
            != Some(PROTOCOL_LEGACY) =>
        {
            http(
                400,
                "",
                r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"unsupported protocol version"}}"#,
            )
        }
        Some("initialize") => {
            let body = json!({"jsonrpc": "2.0", "id": 1, "result": {
                "protocolVersion": PROTOCOL_LEGACY, "capabilities": {},
                "serverInfo": {"name": "Forgetful"}
            }});
            http(200, "Mcp-Session-Id: gone\r\n", &body.to_string())
        }
        Some("notifications/initialized") => http(202, "", ""),
        Some("tools/list") => tools_reply(),
        _ => http(404, "", ""),
    })
    .await;
    let fixture = fixture_in(temp_dir("forgetful"));
    let id = fixture.connect(&server.mcp());
    fixture
        .service_where(&id, |service| service.phase == McpPhase::Connected)
        .await;
    assert_eq!(fixture.call(&id, "echo").await, TOOL_FAILED_TEXT);
    let calls = server
        .hits()
        .iter()
        .filter(|hit| hit.rpc().as_deref() == Some("tools/call"))
        .count();
    assert_eq!(calls, 2, "the call and one more try, never a loop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_that_never_answers_holds_up_nobody_else() {
    let quick = serve(|hit, _| match hit.rpc().as_deref() {
        Some("tools/list") => tools_reply(),
        Some("tools/call") => text_reply("quick"),
        _ => http(404, "", ""),
    })
    .await;
    // Accepts the connection, then says nothing for far longer than Sovra waits.
    let stuck = serve_slowly(|_, _| tools_reply(), |_| Duration::from_secs(60)).await;
    let fixture = fixture_in(temp_dir("stuck"));
    let quick_id = fixture.connect(&quick.mcp());
    fixture
        .service_where(&quick_id, |service| service.phase == McpPhase::Connected)
        .await;
    let stuck_id = fixture.connect(&stuck.mcp());
    tokio::time::timeout(Duration::from_secs(10), async {
        while stuck.hits().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the stuck service was asked");
    // Its request is on the wire and unanswered. Everything else carries on.
    let started = std::time::Instant::now();
    assert_eq!(fixture.call(&quick_id, "echo").await, "quick");
    fixture.runtime.handle(McpCommand::SetEnabled {
        id: stuck_id.clone(),
        enabled: false,
    });
    let paused = fixture
        .service_where(&stuck_id, |service| !service.enabled)
        .await;
    assert_eq!(paused.phase, McpPhase::Saved);
    fixture.runtime.handle(McpCommand::Remove {
        id: stuck_id.clone(),
    });
    fixture
        .until(|event| matches!(event, McpEvent::Removed { id } if *id == stuck_id).then_some(()))
        .await;
    assert!(
        started.elapsed() < REQUEST_TIMEOUT / 2,
        "waited {:?} behind a service that never answered",
        started.elapsed()
    );
    // The answer that never came changes nothing afterwards.
    tokio::time::sleep(REQUEST_TIMEOUT + Duration::from_secs(1)).await;
    assert!(
        !fixture
            .delivered()
            .iter()
            .any(|event| matches!(event, McpEvent::Upsert(service) if service.id == stuck_id)),
        "a removed service came back"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_may_take_longer_than_connecting_is_allowed_to() {
    let server = serve_slowly(
        |hit, _| match hit.rpc().as_deref() {
            Some("tools/list") => tools_reply(),
            Some("tools/call") => text_reply("slow but done"),
            _ => http(404, "", ""),
        },
        |hit| {
            if hit.rpc().as_deref() == Some("tools/call") {
                REQUEST_TIMEOUT + Duration::from_secs(1)
            } else {
                Duration::ZERO
            }
        },
    )
    .await;
    let fixture = fixture_in(temp_dir("slow-tool"));
    let id = fixture.connect(&server.mcp());
    fixture
        .service_where(&id, |service| service.phase == McpPhase::Connected)
        .await;
    assert_eq!(fixture.call(&id, "echo").await, "slow but done");
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_left_out_of_a_first_reply_are_named_too() {
    // The first reply already holds the tool list; two names the chat model
    // could not tell apart are in it.
    let server = serve(|hit, _| match hit.rpc().as_deref() {
        Some("tools/list") => json_reply(&json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [
            {"name": "get_item", "inputSchema": {"type": "object"}},
            {"name": "get-item", "inputSchema": {"type": "object"}}
        ]}})),
        _ => http(404, "", ""),
    })
    .await;
    let fixture = fixture_in(temp_dir("left-out-first"));
    let id = fixture.connect(&server.mcp());
    let connected = fixture
        .service_where(&id, |service| service.phase == McpPhase::Connected)
        .await;
    assert_eq!(connected.tools.len(), 1);
    assert!(fixture.notice().await.contains("get-item"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_that_never_ends_is_cut_off_at_the_limit() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let (sent_tx, sent_rx) = tokio::sync::oneshot::channel();
    let server = tokio::runtime::Handle::current().spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let _ = read_request(&mut stream).await;
        // No length: the body goes on for as long as the reader keeps reading.
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n")
            .await;
        let chunk = vec![b' '; 64 * 1024];
        let mut sent = 0_usize;
        while sent < 64 * BODY_LIMIT && stream.write_all(&chunk).await.is_ok() {
            sent += chunk.len();
        }
        let _ = sent_tx.send(sent);
    });
    let response = http_client()
        .get(format!("http://{address}/"))
        .send()
        .await
        .expect("headers");
    let read = tokio::time::timeout(Duration::from_secs(15), read_limited(response))
        .await
        .expect("the read ends by itself");
    assert_eq!(read.err(), Some(ConnectFailure::Unreachable));
    let sent = tokio::time::timeout(Duration::from_secs(15), sent_rx)
        .await
        .expect("the connection was closed")
        .expect("sent");
    assert!(
        sent < 16 * BODY_LIMIT,
        "read {sent} bytes past a 1 MiB limit"
    );
    server.abort();

    // A reply that says up front it is too large is refused without reading it.
    let honest = serve(|_, _| {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            2 * BODY_LIMIT
        )
        .into_bytes()
    })
    .await;
    let response = http_client()
        .get(&honest.origin)
        .send()
        .await
        .expect("headers");
    assert_eq!(
        read_limited(response).await.err(),
        Some(ConnectFailure::Unreachable)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_cannot_be_read_is_kept_and_reported() {
    for (name, contents) in [
        ("damaged", "{ not a list".to_owned()),
        (
            "newer",
            json!({"version": CATALOGUE_VERSION + 1, "services": [], "future": true}).to_string(),
        ),
    ] {
        let dir = temp_dir(&format!("unreadable-{name}"));
        std::fs::write(dir.join("services.json"), &contents).expect("saved list");
        let fixture = fixture_in(dir.clone());
        fixture.runtime.handle(McpCommand::Load);
        assert_eq!(fixture.notice().await, UNREADABLE_LIST_TEXT, "{name}");
        // A later save writes a fresh list; the old one is still there beside it.
        fixture.runtime.handle(McpCommand::AddProgram {
            name: "Notes".into(),
            command: "sh".into(),
            args: Vec::new(),
            env: Vec::new(),
            working_dir: None,
        });
        fixture.notice().await;
        let kept: Vec<_> = std::fs::read_dir(&dir)
            .expect("folder")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("services.json.unreadable-")
            })
            .collect();
        assert_eq!(kept.len(), 1, "{name}");
        assert_eq!(
            std::fs::read_to_string(kept[0].path()).expect("kept list"),
            contents,
            "{name}"
        );
        let fresh = std::fs::read_to_string(dir.join("services.json")).expect("fresh list");
        assert!(fresh.contains("Notes"), "{fresh}");
    }
}

/// Sends one request line to the sign-in door and returns the reply.
async fn knock(port: u16, target: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    stream
        .write_all(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .await
        .expect("send");
    let mut reply = String::new();
    let _ = stream.read_to_string(&mut reply).await;
    reply
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sign_in_door_ignores_strangers_and_idle_connections() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    let waiting =
        tokio::runtime::Handle::current().spawn(wait_for_sign_in(listener, "right-state".into()));
    // A browser's spare connection that never sends anything.
    let _idle = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("idle connection");
    // Some other page on this computer guessing at the address.
    let stranger = knock(port, "/callback?code=stolen&state=wrong-state").await;
    assert!(stranger.starts_with("HTTP/1.1"), "{stranger}");
    assert!(knock(port, "/favicon.ico").await.contains("404"));
    assert!(!waiting.is_finished(), "a stranger cannot end the sign-in");

    let started = std::time::Instant::now();
    knock(port, "/callback?code=real-code&state=right-state").await;
    let callback = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .expect("the real callback is not held up by the idle connection")
        .expect("task")
        .expect("signed in");
    assert_eq!(callback.code, "real-code");
    assert!(started.elapsed() < CALLBACK_READ_TIMEOUT / 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sign_in_page_saying_no_ends_the_wait() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    let waiting =
        tokio::runtime::Handle::current().spawn(wait_for_sign_in(listener, "right-state".into()));
    knock(port, "/callback?error=access_denied&state=right-state").await;
    let outcome = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .expect("in time")
        .expect("task");
    assert_eq!(outcome, Err(ConnectFailure::SignIn));
}

#[test]
fn a_reply_is_found_by_its_request_number() {
    let stream = "data: {\"jsonrpc\":\"2.0\",\"id\":9,\"result\":{\"other\":true}}\n\n\
                  data: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"mine\":true}}\n\n";
    assert_eq!(
        reply_json(stream, 7).as_ref().and_then(rpc_result),
        Some(&json!({"mine": true}))
    );
    // A service that numbers its replies its own way is still understood.
    assert!(reply_json(stream, 1).is_some());
    assert_eq!(
        reply_json(r#"{"jsonrpc":"2.0","id":3,"result":{"plain":true}}"#, 7)
            .as_ref()
            .and_then(rpc_result),
        Some(&json!({"plain": true}))
    );
    assert_eq!(reply_json("  ", 7), None);
}

#[test]
fn tools_that_were_left_out_are_named() {
    assert_eq!(left_out_notice("Notes", &[]), None);
    let few = left_out_notice("Notes", &["get-item".to_owned()]).expect("notice");
    assert!(few.contains("Notes") && few.ends_with("get-item."), "{few}");
    let names: Vec<String> = (0..9).map(|index| format!("tool{index}")).collect();
    let many = left_out_notice("Notes", &names).expect("notice");
    assert!(many.contains("tool4 and 4 more."), "{many}");
    assert!(!many.contains("tool5"), "{many}");
}
