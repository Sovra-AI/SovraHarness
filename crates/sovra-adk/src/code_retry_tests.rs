use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use adk_core::{
    AdkError, Content, ErrorCategory, ErrorComponent, Llm, LlmRequest, LlmResponse,
    LlmResponseStream,
};
use futures::StreamExt as _;
use sovra_core::code::retry::Failure;

use super::{RetryHooks, RetryingLlm, classify};

/// One scripted outcome per call: fail before replying, fail as the first item, or
/// reply (optionally failing after the first item).
#[derive(Clone)]
enum Step {
    Refuse(ErrorCategory),
    FirstItemFails(ErrorCategory),
    Reply { then_fail: bool },
}

struct Scripted {
    steps: Mutex<Vec<Step>>,
    calls: Mutex<usize>,
}

fn error(category: ErrorCategory) -> AdkError {
    AdkError::new(
        ErrorComponent::Model,
        category,
        "test.error",
        "provider said no",
    )
}

fn reply(text: &str) -> LlmResponse {
    LlmResponse {
        content: Some(Content::new("model").with_text(text)),
        ..LlmResponse::default()
    }
}

#[async_trait::async_trait]
impl Llm for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    async fn generate_content(
        &self,
        _request: LlmRequest,
        _stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        let step = self
            .steps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(0);
        match step {
            Step::Refuse(category) => Err(error(category)),
            Step::FirstItemFails(category) => {
                Ok(Box::pin(futures::stream::iter(vec![Err(error(category))])))
            }
            Step::Reply { then_fail } => {
                let mut items = vec![Ok(reply("hello"))];
                if then_fail {
                    items.push(Err(error(ErrorCategory::Unavailable)));
                }
                Ok(Box::pin(futures::stream::iter(items)))
            }
        }
    }
}

struct Run {
    items: Vec<adk_core::Result<LlmResponse>>,
    calls: usize,
    waits: Vec<Duration>,
    lines: Vec<(u32, String)>,
}

async fn run(steps: Vec<Step>) -> Run {
    run_with_idle(steps, None).await
}

async fn run_with_idle(steps: Vec<Step>, idle: Option<Duration>) -> Run {
    let scripted = Arc::new(Scripted {
        steps: Mutex::new(steps),
        calls: Mutex::new(0),
    });
    let waits = Arc::new(Mutex::new(Vec::new()));
    let lines = Arc::new(Mutex::new(Vec::new()));
    let hooks = RetryHooks {
        sleep: {
            let waits = Arc::clone(&waits);
            Arc::new(move |delay| {
                waits
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(delay);
                Box::pin(async {})
            })
        },
        on_retry: {
            let lines = Arc::clone(&lines);
            Arc::new(move |retry, reason: &str| {
                lines
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((retry.attempt, reason.to_owned()));
            })
        },
    };
    let llm =
        RetryingLlm::new(Arc::clone(&scripted) as Arc<dyn Llm>, hooks).not_after_silence(idle);
    let request = LlmRequest::new("scripted", Vec::new());
    let items = match llm.generate_content(request, true).await {
        Ok(stream) => stream.collect().await,
        Err(error) => vec![Err(error)],
    };
    let calls = *scripted
        .calls
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let waits = waits.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let lines = lines.lock().unwrap_or_else(PoisonError::into_inner).clone();
    Run {
        items,
        calls,
        waits,
        lines,
    }
}

#[tokio::test]
async fn refused_requests_are_retried_with_a_status_line_each() {
    let result = run(vec![
        Step::Refuse(ErrorCategory::RateLimited),
        Step::FirstItemFails(ErrorCategory::Unavailable),
        Step::Reply { then_fail: false },
    ])
    .await;
    assert_eq!(result.calls, 3);
    assert_eq!(result.items.len(), 1);
    assert!(result.items[0].is_ok());
    assert_eq!(result.waits.len(), 2);
    assert!(
        result.waits[0] >= Duration::from_millis(1_600)
            && result.waits[0] <= Duration::from_millis(2_400)
    );
    assert_eq!(
        result.lines,
        [
            (2, "provider said no".to_owned()),
            (3, "provider said no".to_owned())
        ]
    );
}

#[tokio::test]
async fn a_reply_that_fails_halfway_is_not_replayed() {
    let result = run(vec![Step::Reply { then_fail: true }]).await;
    assert_eq!(result.calls, 1);
    assert_eq!(result.items.len(), 2);
    assert!(result.items[0].is_ok() && result.items[1].is_err());
    assert_eq!(result.waits, Vec::<Duration>::new());
}

#[tokio::test]
async fn a_timeout_after_the_whole_idle_limit_is_not_retried() {
    // Every request here is at least zero long, so its timeout is the silence.
    for step in [
        Step::Refuse(ErrorCategory::Timeout),
        Step::FirstItemFails(ErrorCategory::Timeout),
    ] {
        let result = run_with_idle(
            vec![step, Step::Reply { then_fail: false }],
            Some(Duration::ZERO),
        )
        .await;
        assert_eq!(result.calls, 1);
        assert!(result.items[0].is_err());
        assert_eq!(result.lines, Vec::<(u32, String)>::new());
    }
    // Other failures are still retried under the same limit.
    let other = run_with_idle(
        vec![
            Step::FirstItemFails(ErrorCategory::Unavailable),
            Step::Reply { then_fail: false },
        ],
        Some(Duration::ZERO),
    )
    .await;
    assert_eq!(other.calls, 2);
    // A timeout well inside the limit (a connect timeout) is retried.
    let early = run_with_idle(
        vec![
            Step::FirstItemFails(ErrorCategory::Timeout),
            Step::Reply { then_fail: false },
        ],
        Some(Duration::from_secs(3600)),
    )
    .await;
    assert_eq!(early.calls, 2);
    assert!(early.items[0].is_ok());
}

#[tokio::test]
async fn fatal_errors_are_reported_at_once() {
    let result = run(vec![Step::Refuse(ErrorCategory::Unauthorized)]).await;
    assert_eq!(result.calls, 1);
    assert!(result.items[0].is_err());
    assert_eq!(result.lines, Vec::<(u32, String)>::new());
    let first_item = run(vec![Step::FirstItemFails(ErrorCategory::InvalidInput)]).await;
    assert_eq!(first_item.calls, 1);
    assert!(first_item.items[0].is_err());
}

#[test]
fn errors_are_classified_like_opencode() {
    assert_eq!(
        classify(&error(ErrorCategory::RateLimited)),
        Failure::RateLimit {
            retry_after_ms: None
        }
    );
    assert_eq!(classify(&error(ErrorCategory::Timeout)), Failure::Timeout);
    let offline = AdkError::new(
        ErrorComponent::Model,
        ErrorCategory::Unavailable,
        "test.error",
        "error sending request: dns error: failed to lookup address",
    );
    assert_eq!(classify(&offline), Failure::Unreachable);
    assert_eq!(
        classify(&error(ErrorCategory::Unauthorized)),
        Failure::Fatal
    );
    assert_eq!(classify(&error(ErrorCategory::Cancelled)), Failure::Fatal);
    assert_eq!(
        classify(&error(ErrorCategory::ResourceExhausted)),
        Failure::Fatal
    );
    assert_eq!(classify(&error(ErrorCategory::Conflict)), Failure::Fatal);
}

#[test]
fn openrouter_offline_errors_keep_their_network_budget_despite_the_generic_message() {
    let offline = AdkError::new(
        ErrorComponent::Model,
        ErrorCategory::Unavailable,
        "model.openrouter.request_failed",
        "OpenRouter request failed before the server returned a response",
    )
    .with_source(std::io::Error::from(std::io::ErrorKind::NetworkUnreachable));
    assert_eq!(classify(&offline), Failure::Unreachable);
}

#[test]
fn an_interrupted_openrouter_connection_gets_the_offline_window_before_headers_only() {
    let failure = |code| {
        AdkError::new(
            ErrorComponent::Model,
            ErrorCategory::Unavailable,
            code,
            "no reply",
        )
    };
    for cause in [
        std::io::Error::from(std::io::ErrorKind::ConnectionReset),
        std::io::Error::other("connection closed before message completed"),
    ] {
        let dropped = failure("model.openrouter.request_failed").with_source(cause);
        assert_eq!(classify(&dropped), Failure::Unreachable);
    }
    let service = failure("model.openrouter.http_error")
        .with_source(std::io::Error::from(std::io::ErrorKind::ConnectionReset));
    assert!(matches!(
        classify(&service),
        Failure::ProviderInternal { .. }
    ));
}
