//! The Code helper against a stand-in model service over real HTTP, so the model
//! crates' adapters and the transport's idle limit take part.
//!
//! Live, a model streaming a whole file into `write_file` sent only keep-alives and
//! argument pieces the adapters hold back, and the event-level limit (then two
//! minutes) gave the step up mid-file. These tests scale the limits down: the
//! transport's idle limit, which sees every byte, ends a dead request; the event
//! limit is only a backstop.

use std::sync::Arc;
use std::time::{Duration, Instant};

use sovra_core::code::{CodeToolRequest, PermissionMode, ProjectAccess};
use sovra_core::models::{ModelConnection, ModelInfo, ModelSecret, ProviderKind};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{CodeDelta, FakeAccess, turn};
use crate::AdkHarness;

/// One step of a stand-in reply.
#[derive(Clone)]
enum Piece {
    /// Wait before sending the response headers (a local model still loading).
    Load(Duration),
    /// Send this text as one chunk of the body.
    Send(String),
    /// Wait between chunks.
    Pause(Duration),
    /// Keep the connection open and send nothing more.
    Hang,
}

/// A stand-in service: its address, and the future that serves it (run beside the
/// turn, since this crate spawns no tasks).
struct Service {
    base_url: String,
    serving: futures::future::BoxFuture<'static, ()>,
}

/// Serves `replies[n]` to the n-th request (the last again for any later one), as a
/// chunked `text/event-stream` on a fresh connection each time.
async fn serve(replies: Vec<Vec<Piece>>) -> Service {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let serving = Box::pin(async move {
        let mut playing = futures::stream::FuturesUnordered::new();
        let mut served = 0usize;
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((socket, _)) = accepted else { return };
                    let reply = replies
                        .get(served)
                        .or_else(|| replies.last())
                        .cloned()
                        .unwrap_or_default();
                    served += 1;
                    playing.push(play(socket, reply));
                }
                Some(()) = futures::StreamExt::next(&mut playing), if !playing.is_empty() => {}
            }
        }
    });
    Service {
        base_url: format!("http://{address}"),
        serving,
    }
}

async fn play(mut socket: tokio::net::TcpStream, reply: Vec<Piece>) {
    if read_request(&mut socket).await.is_none() {
        return;
    }
    let mut headers_sent = false;
    for piece in reply {
        if !headers_sent && !matches!(piece, Piece::Load(_)) {
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n";
            if socket.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            headers_sent = true;
        }
        match piece {
            Piece::Load(wait) | Piece::Pause(wait) => tokio::time::sleep(wait).await,
            Piece::Send(text) => {
                let chunk = format!("{:x}\r\n{text}\r\n", text.len());
                if socket.write_all(chunk.as_bytes()).await.is_err() {
                    return;
                }
            }
            Piece::Hang => {
                tokio::time::sleep(Duration::from_secs(3600)).await;
                return;
            }
        }
    }
    let _ = socket.write_all(b"0\r\n\r\n").await;
}

/// Reads one request (headers and a `content-length` body).
async fn read_request(socket: &mut tokio::net::TcpStream) -> Option<()> {
    let mut seen = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = socket.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        seen.extend_from_slice(&buffer[..read]);
        let Some(end) = seen.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&seen[..end]).to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if seen.len() >= end + 4 + length {
            return Some(());
        }
    }
}

fn data(value: &serde_json::Value) -> Piece {
    Piece::Send(format!("data: {value}\n\n"))
}

fn text_reply(text: &str) -> Vec<Piece> {
    vec![
        data(&serde_json::json!({
            "id": "r2", "object": "chat.completion.chunk", "model": "m",
            "choices": [{ "index": 0, "delta": { "role": "assistant", "content": text } }]
        })),
        data(&serde_json::json!({
            "id": "r2", "object": "chat.completion.chunk", "model": "m",
            "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }]
        })),
        Piece::Send("data: [DONE]\n\n".into()),
    ]
}

fn connection(kind: ProviderKind, base_url: &str) -> ModelConnection {
    ModelConnection {
        base_url: base_url.to_owned(),
        ..ModelConnection::new("stand-in", kind)
    }
}

fn model() -> ModelInfo {
    ModelInfo {
        id: "stand-in/model".into(),
        name: "Stand-in".into(),
        supported_parameters: vec!["tools".into()],
        ..ModelInfo::default()
    }
}

/// A selected-model harness against `base_url` whose Code helper's transport gives
/// up after `idle` without a byte.
fn harness(kind: ProviderKind, base_url: &str, idle: Duration) -> AdkHarness {
    AdkHarness::from_selected_model_with_timeouts(
        &sovra_core::AgentConfig::default(),
        &connection(kind, base_url),
        &model(),
        &ModelSecret("test-key".into()),
        sovra_core::ai_tiers::ThinkingLevel::ModelDefault,
        None,
        adk_model::HttpTimeouts::new(Duration::from_secs(5), idle),
    )
    .expect("harness")
}

/// What a turn on the stand-in service did.
struct Turn {
    outcome: Result<String, String>,
    access: Arc<FakeAccess>,
    deltas: Vec<CodeDelta>,
    /// How many retries the helper announced.
    retries: usize,
}

/// Runs one Code turn on a selected-model harness against `base_url`, with the
/// transport idle limit `idle` and the event backstop `backstop`. Retry waits are
/// cut to at most a second; the backstop's one-second tick runs on the same timer,
/// so it stays real.
async fn run_turn(
    kind: ProviderKind,
    service: Service,
    idle: Duration,
    backstop: Duration,
) -> Turn {
    let harness = harness(kind, &service.base_url, idle);
    let access = Arc::new(FakeAccess::default());
    let retries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&retries);
    let hooks = crate::code_retry::RetryHooks {
        sleep: Arc::new(|delay| Box::pin(tokio::time::sleep(delay.min(Duration::from_secs(1))))),
        on_retry: Arc::new(move |_, _: &str| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }),
    };
    let helper = harness
        .code_helper("code-wire", Arc::clone(&access) as Arc<dyn ProjectAccess>)
        .with_retries(hooks)
        .with_stall(backstop);
    let (tx, rx) = async_channel::unbounded();
    let request = turn("write the page", PermissionMode::Auto);
    let outcome = tokio::select! {
        outcome = helper.run_turn(&request, &tx) => outcome,
        () = service.serving => Err("the stand-in service stopped".to_owned()),
    };
    drop(tx);
    let mut deltas = Vec::new();
    while let Ok(delta) = rx.recv().await {
        deltas.push(delta);
    }
    Turn {
        outcome,
        access,
        deltas,
        retries: retries.load(std::sync::atomic::Ordering::SeqCst),
    }
}

/// (a) Live: a model on `OpenRouter` streamed `write_file` arguments for minutes
/// with keep-alive comments between them; Sovra saw no event and gave up after the
/// event limit. Now only the backstop counts events, and the bytes keep the idle
/// limit from firing, so the file is written.
#[tokio::test]
async fn a_long_tool_call_with_keep_alives_completes_and_the_file_is_written() {
    let idle = Duration::from_millis(400);
    let content = "<h1>Hello</h1>\\n".repeat(8);
    let arguments = format!(r#"{{"path":"index.html","content":"{content}"}}"#);
    let mut pieces = vec![data(&serde_json::json!({
        "id": "r1", "object": "chat.completion.chunk", "model": "m",
        "choices": [{ "index": 0, "delta": {
            "role": "assistant",
            "tool_calls": [{ "index": 0, "id": "call-1", "type": "function",
                "function": { "name": "write_file", "arguments": "" } }]
        } }]
    }))];
    // Eight argument pieces 600 ms apart, each gap longer than the idle limit, with a
    // keep-alive comment halfway through it: only the keep-alives keep the request
    // alive, as on `OpenRouter` while a slow model writes.
    let step = arguments.len().div_ceil(8);
    for piece in arguments.as_bytes().chunks(step) {
        pieces.push(Piece::Pause(Duration::from_millis(300)));
        pieces.push(Piece::Send(": OPENROUTER PROCESSING\n\n".into()));
        pieces.push(Piece::Pause(Duration::from_millis(300)));
        pieces.push(data(&serde_json::json!({
            "id": "r1", "object": "chat.completion.chunk", "model": "m",
            "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0,
                "function": { "arguments": String::from_utf8_lossy(piece) } }] } }]
        })));
    }
    pieces.push(data(&serde_json::json!({
        "id": "r1", "object": "chat.completion.chunk", "model": "m",
        "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }]
    })));
    pieces.push(Piece::Send("data: [DONE]\n\n".into()));
    let service = serve(vec![pieces, text_reply("Wrote index.html.")]).await;

    let Turn {
        outcome,
        access,
        deltas,
        ..
    } = run_turn(
        ProviderKind::OpenRouter,
        service,
        idle,
        Duration::from_secs(20),
    )
    .await;

    assert_eq!(outcome.as_deref(), Ok("Wrote index.html."));
    let calls = access
        .calls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let written = calls.iter().find_map(|(_, request)| match request {
        CodeToolRequest::Write { path, content } => Some((path.clone(), content.clone())),
        _ => None,
    });
    assert_eq!(
        written,
        Some(("index.html".into(), "<h1>Hello</h1>\n".repeat(8)))
    );
    // Meanwhile the pane said a step was being prepared.
    assert!(
        deltas.contains(&CodeDelta::Preparing),
        "the pane keeps saying a change is being written: {deltas:?}"
    );
}

/// (b) A service that answers with headers and then sends nothing is given up by
/// the transport's idle limit, in plain words, long before the backstop. A service
/// silent for the whole limit is not asked again: four tries would keep the person
/// waiting four times as long for the same answer.
#[tokio::test]
async fn headers_then_silence_fail_with_the_plain_message_at_the_idle_limit() {
    for kind in [ProviderKind::OpenRouter, ProviderKind::OpenAiCompatible] {
        let idle = Duration::from_secs(1);
        let service = serve(vec![vec![Piece::Send(": hello\n\n".into()), Piece::Hang]]).await;
        let started = Instant::now();
        let Turn {
            outcome,
            access,
            retries,
            ..
        } = run_turn(kind, service, idle, Duration::from_secs(60)).await;
        let took = started.elapsed();
        assert_eq!(
            outcome,
            Err(sovra_core::models::waiting::service_silent_message(idle)),
            "{kind:?}"
        );
        assert_eq!(
            outcome.as_ref().err().map(String::as_str),
            Some(
                "The AI service sent nothing for 1 second, so Sovra stopped waiting. Send the request again; if it keeps happening, pick another model under More."
            )
        );
        assert_eq!(
            retries, 0,
            "{kind:?}: silence for the idle limit is not retried"
        );
        assert!(
            took < Duration::from_secs(3),
            "{kind:?} took {took:?}; it must end at the idle limit"
        );
        assert!(access.calls.lock().expect("calls").is_empty());
    }
}

/// (c) A model on this computer that takes a while to load before its first byte
/// still answers: local services get the long idle limit, and the backstop is not
/// reached.
#[tokio::test]
async fn a_slow_first_byte_from_a_local_model_within_the_limits_succeeds() {
    let mut reply = vec![Piece::Load(Duration::from_millis(1500))];
    reply.extend(text_reply("Ready."));
    let service = serve(vec![reply]).await;
    // Standing in for LOCAL_IDLE: longer than the load, unlike a remote limit.
    let Turn { outcome, .. } = run_turn(
        ProviderKind::Ollama,
        service,
        Duration::from_secs(3),
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(outcome.as_deref(), Ok("Ready."));
    assert_eq!(
        sovra_core::models::waiting::idle_for(&connection(
            ProviderKind::Ollama,
            "http://127.0.0.1:11434"
        )),
        sovra_core::models::waiting::LOCAL_IDLE
    );
}

/// (d) Only the Code helper's requests get the short idle limit. Chat, documents and
/// the other one-off calls keep the model crates' 10 minutes: a reasoning model on a
/// plain `OpenAI`-style service can think for minutes before its first byte, and a
/// non-streaming reply sends nothing until it is complete.
#[tokio::test]
async fn chat_keeps_the_long_idle_limit_while_code_uses_the_short_one() {
    let mut reply = vec![Piece::Load(Duration::from_millis(1500))];
    reply.extend(text_reply("Thought it through."));
    let idle = Duration::from_secs(1);

    let service = serve(vec![reply.clone()]).await;
    let chat = harness(ProviderKind::OpenAiCompatible, &service.base_url, idle);
    let request = adk_core::LlmRequest::new(
        "stand-in/model",
        vec![adk_core::Content::new("user").with_text("think hard")],
    );
    let answer = async {
        let mut replies = chat.llm.generate_content(request, true).await?;
        let mut text = String::new();
        while let Some(item) = futures::StreamExt::next(&mut replies).await {
            for part in item?
                .content
                .map(|content| content.parts)
                .unwrap_or_default()
            {
                if let adk_core::Part::Text { text: piece } = part {
                    text.push_str(&piece);
                }
            }
        }
        Ok::<_, adk_core::AdkError>(text)
    };
    let answer = tokio::select! {
        answer = answer => answer,
        () = service.serving => panic!("the stand-in service stopped"),
    };
    assert_eq!(
        answer.expect("chat waits past the Code idle limit"),
        "Thought it through."
    );

    let service = serve(vec![reply]).await;
    let Turn { outcome, .. } = run_turn(
        ProviderKind::OpenAiCompatible,
        service,
        idle,
        Duration::from_secs(60),
    )
    .await;
    assert_eq!(
        outcome,
        Err(sovra_core::models::waiting::service_silent_message(idle))
    );
}

/// The production limits, which the tests above scale down: a Code helper waits
/// for the step backstop by default, and that outlasts every idle limit, so a dead
/// request is always ended by the idle limit and named as the service's silence.
#[test]
fn a_code_helper_uses_the_backstop_and_it_outlasts_every_idle_limit() {
    use sovra_core::models::waiting::{LOCAL_IDLE, REMOTE_IDLE, STEP_BACKSTOP, idle_for};

    for (kind, url) in [
        (ProviderKind::OpenRouter, "https://openrouter.ai/api/v1"),
        (ProviderKind::Ollama, "http://127.0.0.1:11434"),
        (ProviderKind::OpenAiCompatible, "http://localhost:1234/v1"),
        (ProviderKind::Anthropic, "https://api.anthropic.com"),
    ] {
        let harness = AdkHarness::from_selected_model(
            &sovra_core::AgentConfig::default(),
            &connection(kind, url),
            &model(),
            &ModelSecret("test-key".into()),
        )
        .expect("harness");
        let idle = idle_for(&connection(kind, url));
        assert_eq!(harness.code_idle(), Some(idle), "{kind:?}");
        let helper = harness.code_helper("limits", Arc::new(FakeAccess::default()));
        assert_eq!(helper.stall, STEP_BACKSTOP, "{kind:?}");
        assert!(helper.stall > idle, "{kind:?}");
    }
    assert!(STEP_BACKSTOP > REMOTE_IDLE && STEP_BACKSTOP > LOCAL_IDLE);
}
