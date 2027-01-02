use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sovra_core::notebooklm::{
    ACCOUNT_NOT_INITIALIZED_MESSAGE, NotebookLmAccount, NotebookLmConnector, NotebookLmError,
    NotebookLmLocation, NotebookLmMode, NotebookLmRequest, NotebookLmSettings, ProjectRole,
    ShareEntry, UNTRUSTED, WORKSPACE_UNSUPPORTED_MESSAGE,
};

use super::api::BaseUrlsOverride;
use super::{
    NOTEBOOKLM_CLIENT_VAULT_KEY, NOTEBOOKLM_SETTINGS_VAULT_KEY, NOTEBOOKLM_VAULT_KEY,
    NotebookLmAdapter, Session,
};
use crate::{CLIENT_VAULT_KEY, ClientConfig, ClientSources, SecretVault, VAULT_KEY};

#[derive(Default)]
struct MemoryVault(Mutex<BTreeMap<String, String>>);

impl SecretVault for MemoryVault {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().expect("test lock").get(key).cloned())
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), String> {
        self.0
            .lock()
            .expect("test lock")
            .insert(key.into(), secret.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().expect("test lock").remove(key);
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl RecordedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("valid JSON request body")
    }
}

struct TestDir(std::path::PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "sovra-nlm-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl MockResponse {
    #[allow(clippy::needless_pass_by_value)]
    fn json(status: u16, body: serde_json::Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.to_string(),
        }
    }
}

struct MockServer {
    base_url: String,
    recorded: Arc<Mutex<Vec<RecordedRequest>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn spawn(responses: Vec<MockResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback mock server");
        let port = listener.local_addr().expect("local addr").port();
        let base_url = format!("http://127.0.0.1:{port}");
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let recorded_bg = recorded.clone();
        let handle = std::thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().expect("accept request");
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let req = read_http_request(&mut stream);
                recorded_bg.lock().expect("lock").push(req);
                let reason = match response.status {
                    200 => "OK",
                    201 => "Created",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    403 => "Forbidden",
                    404 => "Not Found",
                    429 => "Too Many Requests",
                    _ => "Error",
                };
                let mut head = format!(
                    "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    response.status,
                    reason,
                    response.body.len()
                );
                for (name, value) in &response.headers {
                    use std::fmt::Write as _;
                    let _ = write!(head, "{name}: {value}\r\n");
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(response.body.as_bytes());
                let _ = stream.flush();
            }
        });
        Self {
            base_url,
            recorded,
            handle: Some(handle),
        }
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.recorded.lock().expect("lock").clone()
    }

    fn finish(mut self) {
        if let Some(handle) = self.handle.take() {
            handle.join().expect("mock server thread finished cleanly");
        }
    }
}

fn read_http_request(stream: &mut std::net::TcpStream) -> RecordedRequest {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        let n = stream.read(&mut chunk).expect("read request headers");
        assert!(n > 0, "unexpected EOF reading headers");
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = std::str::from_utf8(&buf[..header_end]).expect("utf8 headers");
    let mut lines = head.split("\r\n");
    let request_line = lines.next().expect("request line");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().expect("method").to_owned();
    let target = parts.next().expect("target").to_owned();
    let mut headers = BTreeMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let mut body = buf[header_end..].to_vec();
    if headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        body = read_chunked_body(stream, body);
    } else if let Some(len) = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
    {
        while body.len() < len {
            let n = stream.read(&mut chunk).expect("read request body");
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(len);
    }
    RecordedRequest {
        method,
        target,
        headers,
        body,
    }
}

fn read_chunked_body(stream: &mut std::net::TcpStream, mut buf: Vec<u8>) -> Vec<u8> {
    let mut chunk = [0u8; 8192];
    let mut out = Vec::new();
    let mut cursor = 0usize;
    loop {
        let size_end = loop {
            if let Some(rel) = buf[cursor..].windows(2).position(|w| w == b"\r\n") {
                break cursor + rel;
            }
            let n = stream.read(&mut chunk).expect("read chunk size");
            assert!(n > 0, "unexpected EOF in chunked body");
            buf.extend_from_slice(&chunk[..n]);
        };
        let size_str = std::str::from_utf8(&buf[cursor..size_end])
            .expect("utf8 chunk size")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16).expect("hex chunk size");
        cursor = size_end + 2;
        if size == 0 {
            break;
        }
        while buf.len() < cursor + size + 2 {
            let n = stream.read(&mut chunk).expect("read chunk data");
            assert!(n > 0, "unexpected EOF in chunk data");
            buf.extend_from_slice(&chunk[..n]);
        }
        out.extend_from_slice(&buf[cursor..cursor + size]);
        cursor += size + 2;
    }
    out
}

fn test_adapter(
    account: NotebookLmAccount,
    base_url: &str,
) -> (NotebookLmAdapter, Arc<MemoryVault>) {
    let vault = Arc::new(MemoryVault::default());
    let adapter = NotebookLmAdapter::new(
        ClientSources {
            environment: Some(ClientConfig {
                client_id: "test-client.apps.googleusercontent.com".into(),
                client_secret: None,
            }),
            baked: None,
        },
        vault.clone(),
    )
    .expect("adapter")
    .with_base_urls(BaseUrlsOverride {
        api_base: format!("{base_url}/v1"),
        upload_base: format!("{base_url}/upload/v1"),
    });
    *adapter.session() = Some(Session {
        refresh_token: "1//refresh-test".into(),
        scope: "openid email".into(),
        account,
        access: Some(crate::oauth::AccessToken::new(
            "ya29.test-token".into(),
            Duration::from_secs(3600),
        )),
    });
    (adapter, vault)
}

fn personal_account(read_only: bool) -> NotebookLmAccount {
    NotebookLmAccount {
        email: "sam@example.com".into(),
        name: "Sam".into(),
        mode: NotebookLmMode::Personal,
        project_id: "my-proj-123".into(),
        location: NotebookLmLocation::Global,
        read_only,
        include_drive: false,
        paused: false,
        via_google: false,
    }
}

fn enterprise_account(read_only: bool) -> NotebookLmAccount {
    NotebookLmAccount {
        email: "sam@corp.example".into(),
        name: "Sam".into(),
        mode: NotebookLmMode::Enterprise,
        project_id: "123456789012".into(),
        location: NotebookLmLocation::Eu,
        read_only,
        include_drive: true,
        paused: false,
        via_google: false,
    }
}

fn run_async<F: Future>(future: F) -> F::Output {
    futures::executor::block_on(future)
}

#[test]
fn vault_keys_are_isolated_from_consumer_google() {
    let vault = Arc::new(MemoryVault::default());
    vault.set(VAULT_KEY, "consumer-account").unwrap();
    vault.set(CLIENT_VAULT_KEY, "consumer-client").unwrap();

    let adapter = NotebookLmAdapter::new(ClientSources::default(), vault.clone()).unwrap();
    adapter
        .save_desktop_client(
            "nlm-client.apps.googleusercontent.com",
            Some("nlm-secret".into()),
        )
        .unwrap();
    let settings = NotebookLmSettings {
        mode: NotebookLmMode::Enterprise,
        project_id: "123456789012".into(),
        location: NotebookLmLocation::Us,
        read_only: true,
        include_drive: true,
        paused: false,
    };
    adapter.save_settings(&settings).unwrap();
    *adapter.session() = Some(Session {
        refresh_token: "1//nlm-refresh".into(),
        scope: "openid".into(),
        account: enterprise_account(true),
        access: None,
    });
    adapter.save(&enterprise_account(true)).unwrap();

    assert_eq!(adapter.restore_settings().unwrap(), Some(settings));
    assert!(vault.get(NOTEBOOKLM_VAULT_KEY).unwrap().is_some());
    assert!(vault.get(NOTEBOOKLM_CLIENT_VAULT_KEY).unwrap().is_some());
    assert!(vault.get(NOTEBOOKLM_SETTINGS_VAULT_KEY).unwrap().is_some());

    adapter.forget().unwrap();
    assert_eq!(vault.get(NOTEBOOKLM_VAULT_KEY).unwrap(), None);
    assert!(vault.get(NOTEBOOKLM_CLIENT_VAULT_KEY).unwrap().is_some());
    assert!(vault.get(NOTEBOOKLM_SETTINGS_VAULT_KEY).unwrap().is_some());
    assert_eq!(
        vault.get(VAULT_KEY).unwrap().as_deref(),
        Some("consumer-account")
    );
    assert_eq!(
        vault.get(CLIENT_VAULT_KEY).unwrap().as_deref(),
        Some("consumer-client")
    );
}

#[test]
fn personal_crud_and_headers_match_official_v1_spec() {
    let server = MockServer::spawn(vec![
        MockResponse::json(
            200,
            serde_json::json!({ "notebooks": [{ "name": "notebooks/nb1" }] }),
        ),
        MockResponse::json(
            200,
            serde_json::json!({ "name": "notebooks/nb1", "displayName": "Notes" }),
        ),
        MockResponse::json(
            200,
            serde_json::json!({ "name": "notebooks/nb2", "displayName": "New" }),
        ),
        MockResponse::json(
            200,
            serde_json::json!({ "name": "notebooks/nb2", "displayName": "Renamed" }),
        ),
        MockResponse::json(200, serde_json::json!({ "sources": [] })),
        MockResponse::json(
            200,
            serde_json::json!({ "name": "notebooks/nb2/sources/s1" }),
        ),
        MockResponse::json(
            200,
            serde_json::json!({ "name": "notebooks/nb2/sources/s2" }),
        ),
        MockResponse::json(
            200,
            serde_json::json!({ "name": "notebooks/nb2/sources/s3" }),
        ),
    ]);
    let (adapter, _) = test_adapter(personal_account(false), &server.base_url);

    let list = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: Some(250),
        page_token: Some("tok1".into()),
        owned_only: Some(true),
    }))
    .unwrap();
    assert_eq!(list["notice"], UNTRUSTED);

    run_async(adapter.call(NotebookLmRequest::GetNotebook {
        notebook_id: "nb1".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::CreateNotebook {
        title: "New".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::RenameNotebook {
        notebook_id: "nb2".into(),
        title: "Renamed".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::ListSources {
        notebook_id: "nb2".into(),
        page_size: Some(999),
        page_token: None,
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::GetSource {
        notebook_id: "nb2".into(),
        source_id: "s1".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::AddWebSource {
        notebook_id: "nb2".into(),
        display_name: "Docs".into(),
        url: "https://example.com/docs".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::AddTextSource {
        notebook_id: "nb2".into(),
        display_name: "Memo".into(),
        content: "# Hello".into(),
        mime_type: "text/markdown".into(),
    }))
    .unwrap();

    let reqs = server.requests();
    server.finish();
    assert_eq!(reqs.len(), 8);

    for req in &reqs {
        assert_eq!(req.header("authorization"), Some("Bearer ya29.test-token"));
        assert_eq!(req.header("x-goog-user-project"), Some("my-proj-123"));
    }

    assert_eq!(reqs[0].method, "GET");
    assert!(reqs[0].target.starts_with("/v1/notebooks?"));
    assert!(reqs[0].target.contains("pageSize=100"));
    assert!(reqs[0].target.contains("pageToken=tok1"));
    assert!(reqs[0].target.contains("filter=notebook.is_owner"));
    assert!(reqs[0].target.contains("true"));

    assert_eq!(reqs[1].method, "GET");
    assert_eq!(reqs[1].target, "/v1/notebooks/nb1");

    assert_eq!(reqs[2].method, "POST");
    assert_eq!(reqs[2].target, "/v1/notebooks");
    assert_eq!(reqs[2].json(), serde_json::json!({ "displayName": "New" }));

    assert_eq!(reqs[3].method, "PATCH");
    assert_eq!(reqs[3].target, "/v1/notebooks/nb2?updateMask=displayName");
    assert_eq!(
        reqs[3].json(),
        serde_json::json!({ "displayName": "Renamed" })
    );

    assert_eq!(reqs[4].method, "GET");
    assert_eq!(reqs[4].target, "/v1/notebooks/nb2/sources?pageSize=100");

    assert_eq!(reqs[5].method, "GET");
    assert_eq!(reqs[5].target, "/v1/notebooks/nb2/sources/s1");

    assert_eq!(reqs[6].method, "POST");
    assert_eq!(
        reqs[6].json(),
        serde_json::json!({
            "displayName": "Docs",
            "webContent": { "url": "https://example.com/docs" }
        })
    );

    assert_eq!(reqs[7].method, "POST");
    assert_eq!(
        reqs[7].json(),
        serde_json::json!({
            "displayName": "Memo",
            "mimeType": "text/markdown",
            "textContent": { "content": "# Hello" }
        })
    );
}

#[test]
fn personal_multipart_upload_unwraps_source_response() {
    let dir = TestDir::new("multipart");
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, b"hello notebook").unwrap();

    let server = MockServer::spawn(vec![MockResponse::json(
        200,
        serde_json::json!({
            "source": {
                "name": "notebooks/nb1/sources/up1",
                "displayName": "Notes File"
            }
        }),
    )]);
    let (adapter, _) = test_adapter(personal_account(false), &server.base_url);

    let res = run_async(adapter.call(NotebookLmRequest::UploadFileSource {
        notebook_id: "nb1".into(),
        display_name: "Notes File".into(),
        mime_type: "text/plain".into(),
        local_path: path.to_string_lossy().into_owned(),
    }))
    .unwrap();

    assert_eq!(res["name"], "notebooks/nb1/sources/up1");
    assert_eq!(res["notice"], UNTRUSTED);

    let reqs = server.requests();
    server.finish();
    assert_eq!(reqs.len(), 1);
    let req = &reqs[0];
    assert_eq!(
        req.target,
        "/upload/v1/notebooks/nb1/sources:upload?uploadType=multipart"
    );
    assert_eq!(req.header("x-goog-user-project"), Some("my-proj-123"));
    assert_eq!(req.header("authorization"), Some("Bearer ya29.test-token"));
    let ct = req.header("content-type").expect("content-type");
    assert!(ct.starts_with("multipart/related; boundary="));
    let body_text = String::from_utf8_lossy(&req.body);
    assert!(body_text.contains(r#"{"source":{"displayName":"Notes File"}}"#));
    assert!(body_text.contains("Content-Type: text/plain"));
    assert!(body_text.contains("hello notebook"));
}

#[test]
fn personal_resumable_upload_omits_auth_header_on_step_two() {
    let dir = TestDir::new("resumable");
    let path = dir.path().join("big.bin");
    // Just over 4 MiB so resumable upload is selected.
    let payload = vec![b'A'; 4 * 1024 * 1024 + 17];
    std::fs::write(&path, &payload).unwrap();

    let server_holder = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = server_holder.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{port}");
    let session_url = format!("{base_url}/upload/session/abc123");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_bg = recorded.clone();
    let handle = std::thread::spawn(move || {
        for idx in 0..2 {
            let (mut stream, _) = server_holder.accept().expect("accept");
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let req = read_http_request(&mut stream);
            recorded_bg.lock().unwrap().push(req);
            let (body, extra_header) = if idx == 0 {
                (
                    String::new(),
                    format!("X-Goog-Upload-URL: {session_url}\r\n"),
                )
            } else {
                (
                    serde_json::json!({
                        "source": {
                            "name": "notebooks/nb1/sources/big1",
                            "settings": { "status": "SOURCE_STATUS_READY" }
                        }
                    })
                    .to_string(),
                    String::new(),
                )
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_header}Connection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
        }
    });

    let (adapter, _) = test_adapter(personal_account(false), &base_url);
    let res = run_async(adapter.call(NotebookLmRequest::UploadFileSource {
        notebook_id: "nb1".into(),
        display_name: "Large PDF".into(),
        mime_type: "application/pdf".into(),
        local_path: path.to_string_lossy().into_owned(),
    }))
    .unwrap();

    handle.join().unwrap();
    assert_eq!(res["name"], "notebooks/nb1/sources/big1");
    assert_eq!(res["status"], "SOURCE_STATUS_READY");
    assert_eq!(res["notice"], UNTRUSTED);

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 2);

    // Step 1: start with auth + user project + resumable headers.
    assert_eq!(
        reqs[0].target,
        "/upload/v1/notebooks/nb1/sources:upload?uploadType=resumable"
    );
    assert_eq!(
        reqs[0].header("authorization"),
        Some("Bearer ya29.test-token")
    );
    assert_eq!(reqs[0].header("x-goog-user-project"), Some("my-proj-123"));
    assert_eq!(reqs[0].header("x-goog-upload-protocol"), Some("resumable"));
    assert_eq!(reqs[0].header("x-goog-upload-command"), Some("start"));
    assert_eq!(
        reqs[0].header("x-goog-upload-header-content-type"),
        Some("application/pdf")
    );
    assert_eq!(
        reqs[0].header("x-goog-upload-header-content-length"),
        Some(payload.len().to_string().as_str())
    );

    // Step 2: NO Authorization header and NO x-goog-user-project header!
    assert_eq!(reqs[1].target, "/upload/session/abc123");
    assert_eq!(reqs[1].header("authorization"), None);
    assert_eq!(reqs[1].header("x-goog-user-project"), None);
    assert_eq!(
        reqs[1].header("x-goog-upload-command"),
        Some("upload, finalize")
    );
    assert_eq!(reqs[1].header("x-goog-upload-offset"), Some("0"));
    assert_eq!(reqs[1].body.len(), payload.len());
}

#[test]
fn enterprise_crud_share_audio_interact_and_defensive_status_parsing() {
    let dir = TestDir::new("enterprise");
    let path = dir.path().join("deck.pdf");
    std::fs::write(&path, b"%PDF-1.7 test").unwrap();

    let server = MockServer::spawn(vec![
        MockResponse::json(200, serde_json::json!({ "notebooks": [] })),
        MockResponse::json(
            200,
            serde_json::json!({ "name": "projects/123456789012/locations/eu/notebooks/nb1" }),
        ),
        MockResponse::json(200, serde_json::json!({})),
        MockResponse::json(200, serde_json::json!({})),
        MockResponse::json(200, serde_json::json!({ "sources": [] })),
        MockResponse::json(200, serde_json::json!({ "sources": [] })),
        MockResponse::json(200, serde_json::json!({ "sources": [] })),
        MockResponse::json(200, serde_json::json!({ "sources": [] })),
        MockResponse::json(200, serde_json::json!({ "sourceId": { "id": "raw1" } })),
        // GetSource with settings.status + settings.failureReason
        MockResponse::json(
            200,
            serde_json::json!({
                "name": "s1",
                "settings": { "status": "SOURCE_STATUS_FAILED", "failureReason": "UNREADABLE" }
            }),
        ),
        // GetSource with top-level state fallback
        MockResponse::json(200, serde_json::json!({ "name": "s2", "state": "READY" })),
        MockResponse::json(200, serde_json::json!({})),
        MockResponse::json(200, serde_json::json!({ "audioOverviewId": "ao1" })),
        MockResponse::json(200, serde_json::json!({})),
        MockResponse::json(200, serde_json::json!({ "response": "Key takeaway" })),
    ]);

    let vault = Arc::new(MemoryVault::default());
    let adapter = NotebookLmAdapter::new(ClientSources::default(), vault)
        .unwrap()
        .with_base_urls(BaseUrlsOverride {
            api_base: format!("{}/v1alpha", server.base_url),
            upload_base: format!("{}/upload/v1alpha", server.base_url),
        });
    *adapter.session() = Some(Session {
        refresh_token: "1//r".into(),
        scope: "openid".into(),
        account: enterprise_account(false),
        access: Some(crate::oauth::AccessToken::new(
            "ya29.ent".into(),
            Duration::from_secs(3600),
        )),
    });

    run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: Some(900),
        page_token: None,
        owned_only: None,
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::CreateNotebook {
        title: "Q4 Plan".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::BatchDeleteNotebooks {
        notebook_ids: vec!["nb1".into(), "nb2".into()],
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::ShareNotebook {
        notebook_id: "nb1".into(),
        entries: vec![ShareEntry {
            email: "alice@corp.example".into(),
            role: ProjectRole::Writer,
        }],
        notify_via_email: true,
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::AddDriveSource {
        notebook_id: "nb1".into(),
        display_name: "Drive Doc".into(),
        document_id: "doc123".into(),
        mime_type: "application/vnd.google-apps.document".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::AddWebSource {
        notebook_id: "nb1".into(),
        display_name: "Web".into(),
        url: "https://example.com".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::AddTextSource {
        notebook_id: "nb1".into(),
        display_name: "Notes".into(),
        content: "Body".into(),
        mime_type: "text/plain".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::AddYouTubeSource {
        notebook_id: "nb1".into(),
        url: "https://youtu.be/abc123".into(),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::UploadFileSource {
        notebook_id: "nb1".into(),
        display_name: "Deck.pdf".into(),
        mime_type: "application/pdf".into(),
        local_path: path.to_string_lossy().into_owned(),
    }))
    .unwrap();
    let s1 = run_async(adapter.call(NotebookLmRequest::GetSource {
        notebook_id: "nb1".into(),
        source_id: "s1".into(),
    }))
    .unwrap();
    assert_eq!(s1["status"], "SOURCE_STATUS_FAILED");
    assert_eq!(s1["failureReason"], "UNREADABLE");
    let s2 = run_async(adapter.call(NotebookLmRequest::GetSource {
        notebook_id: "nb1".into(),
        source_id: "s2".into(),
    }))
    .unwrap();
    assert_eq!(s2["status"], "READY");

    run_async(adapter.call(NotebookLmRequest::BatchDeleteSources {
        notebook_id: "nb1".into(),
        source_ids: vec!["s1".into()],
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::CreateAudioOverview {
        notebook_id: "nb1".into(),
        source_ids: vec!["s1".into()],
        episode_focus: None,
        language_code: Some("en-US".into()),
    }))
    .unwrap();
    run_async(adapter.call(NotebookLmRequest::DeleteAudioOverview {
        notebook_id: "nb1".into(),
        audio_overview_id: "ao1".into(),
    }))
    .unwrap();
    let qa = run_async(adapter.call(NotebookLmRequest::InteractSources {
        notebook_id: "nb1".into(),
        user_query: "Summarize".into(),
    }))
    .unwrap();
    assert_eq!(qa["response"], "Key takeaway");
    assert_eq!(qa["notice"], UNTRUSTED);

    let reqs = server.requests();
    server.finish();
    let parent = "projects/123456789012/locations/eu/notebooks";
    assert_eq!(
        reqs[0].target,
        format!("/v1alpha/{parent}:listRecentlyViewed?pageSize=500")
    );
    assert_eq!(reqs[1].json(), serde_json::json!({ "title": "Q4 Plan" }));
    assert_eq!(
        reqs[2].json(),
        serde_json::json!({ "names": [format!("{parent}/nb1"), format!("{parent}/nb2")] })
    );
    assert_eq!(
        reqs[3].json(),
        serde_json::json!({
            "accountAndRoles": [{ "email": "alice@corp.example", "role": "PROJECT_ROLE_WRITER" }],
            "notifyViaEmail": true
        })
    );
    assert_eq!(
        reqs[4].json()["userContents"][0]["googleDriveContent"]["documentId"],
        "doc123"
    );
    assert_eq!(
        reqs[7].json()["userContents"][0]["videoContent"]["youtubeUrl"],
        "https://youtu.be/abc123"
    );
    assert_eq!(
        reqs[8].target,
        format!("/upload/v1alpha/{parent}/nb1/sources:uploadFile")
    );
    assert_eq!(reqs[8].header("x-goog-upload-protocol"), Some("raw"));
    assert_eq!(reqs[8].header("x-goog-upload-file-name"), Some("Deck.pdf"));
    assert_eq!(reqs[8].body, b"%PDF-1.7 test");
    assert_eq!(
        reqs[11].json(),
        serde_json::json!({ "names": [format!("{parent}/nb1/sources/s1")] })
    );
    assert_eq!(
        reqs[12].json(),
        serde_json::json!({
            "sourceIds": [{ "id": "s1" }],
            "languageCode": "en-US"
        })
    );
    assert!(reqs[12].json().get("episodeFocus").is_none());
    assert_eq!(reqs[13].method, "DELETE");
    assert_eq!(
        reqs[13].target,
        format!("/v1alpha/{parent}/nb1/audioOverviews/ao1")
    );
    assert_eq!(
        reqs[14].json(),
        serde_json::json!({ "userQuery": "Summarize" })
    );
}

#[test]
fn maps_workspace_not_supported_and_account_not_initialized_and_read_only() {
    let server = MockServer::spawn(vec![
        MockResponse::json(
            403,
            serde_json::json!({
                "error": {
                    "code": 403,
                    "status": "PERMISSION_DENIED",
                    "message": "Workspace account unsupported",
                    "details": [{ "reason": "WORKSPACE_ACCOUNT_NOT_SUPPORTED" }]
                }
            }),
        ),
        MockResponse::json(
            404,
            serde_json::json!({
                "error": {
                    "code": 404,
                    "status": "NOT_FOUND",
                    "message": "Account not found for user."
                }
            }),
        ),
    ]);
    let (adapter, _) = test_adapter(personal_account(false), &server.base_url);

    let err1 = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: None,
        page_token: None,
        owned_only: None,
    }))
    .unwrap_err();
    assert_eq!(
        err1,
        NotebookLmError::WorkspaceNotSupported(WORKSPACE_UNSUPPORTED_MESSAGE.into())
    );

    let err2 = run_async(adapter.call(NotebookLmRequest::GetNotebook {
        notebook_id: "nb1".into(),
    }))
    .unwrap_err();
    assert_eq!(
        err2,
        NotebookLmError::AccountNotInitialized(ACCOUNT_NOT_INITIALIZED_MESSAGE.into())
    );
    server.finish();

    // Read-only enforcement blocks writes before any network call.
    let (ro_adapter, _) = test_adapter(personal_account(true), "http://127.0.0.1:1");
    let err3 = run_async(ro_adapter.call(NotebookLmRequest::CreateNotebook {
        title: "Blocked".into(),
    }))
    .unwrap_err();
    assert!(matches!(err3, NotebookLmError::NotAllowed(_)));
}

#[test]
fn surfaces_429_retry_info_and_checks_all_error_detail_reasons() {
    let server = MockServer::spawn(vec![
        MockResponse::json(
            429,
            serde_json::json!({
                "error": {
                    "code": 429,
                    "status": "RESOURCE_EXHAUSTED",
                    "details": [{
                        "@type": "type.googleapis.com/google.rpc.RetryInfo",
                        "retryDelay": "0.02s"
                    }]
                }
            }),
        ),
        MockResponse::json(
            429,
            serde_json::json!({
                "error": {
                    "code": 429,
                    "status": "RESOURCE_EXHAUSTED",
                    "details": [{
                        "@type": "type.googleapis.com/google.rpc.RetryInfo",
                        "retryDelay": "30s"
                    }]
                }
            }),
        ),
        MockResponse::json(
            403,
            serde_json::json!({
                "error": {
                    "code": 403,
                    "status": "PERMISSION_DENIED",
                    "details": [
                        { "reason": "GENERIC_FIRST_REASON" },
                        { "reason": "WORKSPACE_ACCOUNT_NOT_SUPPORTED" }
                    ]
                }
            }),
        ),
    ]);
    let (adapter, _) = test_adapter(personal_account(false), &server.base_url);

    let short = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: None,
        page_token: None,
        owned_only: None,
    }))
    .unwrap_err();
    assert!(matches!(
        short,
        NotebookLmError::RateLimited {
            retry_after_secs: Some(1),
            ..
        }
    ));

    let limited = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: None,
        page_token: None,
        owned_only: None,
    }))
    .unwrap_err();
    assert!(matches!(
        limited,
        NotebookLmError::RateLimited {
            retry_after_secs: Some(30),
            ..
        }
    ));

    let workspace = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: None,
        page_token: None,
        owned_only: None,
    }))
    .unwrap_err();
    assert!(matches!(
        workspace,
        NotebookLmError::WorkspaceNotSupported(_)
    ));

    let reqs = server.requests();
    server.finish();
    assert_eq!(reqs.len(), 3);
}

#[test]
fn maps_service_disabled_user_project_denied_and_billing_disabled() {
    let server = MockServer::spawn(vec![
        MockResponse::json(
            403,
            serde_json::json!({
                "error": {
                    "code": 403,
                    "status": "PERMISSION_DENIED",
                    "message": "Gemini Notebook API has not been used in project 347748509638 before or it is disabled.",
                    "details": [{ "reason": "SERVICE_DISABLED" }]
                }
            }),
        ),
        MockResponse::json(
            403,
            serde_json::json!({
                "error": {
                    "code": 403,
                    "status": "PERMISSION_DENIED",
                    "message": "Caller does not have required permission to use project my-proj-123.",
                    "details": [{ "reason": "USER_PROJECT_DENIED" }]
                }
            }),
        ),
        MockResponse::json(
            403,
            serde_json::json!({
                "error": {
                    "code": 403,
                    "status": "PERMISSION_DENIED",
                    "message": "This API method requires billing to be enabled.",
                    "details": [{ "reason": "BILLING_DISABLED" }]
                }
            }),
        ),
    ]);
    let (adapter, _) = test_adapter(personal_account(false), &server.base_url);

    let err1 = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: None,
        page_token: None,
        owned_only: None,
    }))
    .unwrap_err();
    assert!(err1.to_string().contains("notebook.googleapis.com"));
    assert!(err1.to_string().contains("my-proj-123"));

    let err2 = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: None,
        page_token: None,
        owned_only: None,
    }))
    .unwrap_err();
    assert!(err2.to_string().contains("Service Usage Consumer"));

    let err3 = run_async(adapter.call(NotebookLmRequest::ListNotebooks {
        page_size: None,
        page_token: None,
        owned_only: None,
    }))
    .unwrap_err();
    assert!(err3.to_string().contains("Billing"));
    server.finish();
}

#[test]
fn restores_from_consumer_google_when_notebook_scope_is_active_and_forget_keeps_google() {
    use sovra_core::google::{GoogleAccount, GoogleService};
    let vault = Arc::new(MemoryVault::default());
    let google_session = serde_json::json!({
        "refresh_token": "google-rt",
        "scope": "openid email profile https://www.googleapis.com/auth/notebook",
        "account": GoogleAccount {
            email: "sam@gmail.com".into(),
            name: "Sam".into(),
            granted: std::collections::BTreeSet::from([GoogleService::NotebookLm]),
            turned_off: std::collections::BTreeSet::new(),
        }
    });
    vault.set(VAULT_KEY, &google_session.to_string()).unwrap();

    let sources = ClientSources {
        environment: Some(ClientConfig {
            client_id: "347748509638-abc.apps.googleusercontent.com".into(),
            client_secret: None,
        }),
        baked: None,
    };
    let adapter = NotebookLmAdapter::new(sources, vault.clone()).unwrap();
    let settings = adapter.restore_settings().unwrap().unwrap();
    assert_eq!(settings.project_id, "347748509638");

    let account = adapter.restore().unwrap().expect("reused Google session");
    assert!(account.via_google);
    assert_eq!(account.project_id, "347748509638");
    assert_eq!(account.email, "sam@gmail.com");

    // Disconnecting NotebookLM does NOT revoke or delete consumer Google.
    run_async(adapter.revoke()).unwrap();
    adapter.forget().unwrap();
    assert!(vault.get(VAULT_KEY).unwrap().is_some());

    // Turning off NotebookLM on Google stops fallback restore.
    let turned_off_session = serde_json::json!({
        "refresh_token": "google-rt",
        "scope": "openid email profile https://www.googleapis.com/auth/notebook",
        "account": GoogleAccount {
            email: "sam@gmail.com".into(),
            name: "Sam".into(),
            granted: std::collections::BTreeSet::from([GoogleService::NotebookLm]),
            turned_off: std::collections::BTreeSet::from([GoogleService::NotebookLm]),
        }
    });
    vault
        .set(VAULT_KEY, &turned_off_session.to_string())
        .unwrap();
    assert!(adapter.restore().unwrap().is_none());
}

#[test]
fn rejects_non_google_resumable_upload_url() {
    assert!(
        super::api::verify_resumable_upload_url(
            "https://notebook.googleapis.com/upload/v1/session/abc",
            None
        )
        .is_ok()
    );
    assert!(
        super::api::verify_resumable_upload_url(
            "https://evil.example.com/upload/session/abc",
            None
        )
        .is_err()
    );
    assert!(
        super::api::verify_resumable_upload_url(
            "http://notebook.googleapis.com/upload/session/abc",
            None
        )
        .is_err()
    );
}

#[test]
fn retry_after_header_fallback_parses_seconds() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::RETRY_AFTER,
        reqwest::header::HeaderValue::from_static("12"),
    );
    let delay = super::api::parse_retry_delay(&serde_json::Value::Null, &headers);
    assert_eq!(delay, Some(Duration::from_secs(12)));
}
