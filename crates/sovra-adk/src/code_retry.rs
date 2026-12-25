//! Retries interactive model calls on `OpenCode`'s schedule
//! (`sovra_core::code::retry`), with a status line for each wait.
//!
//! Only a call that fails before any output reaches the helper is retried: either
//! the request itself fails, or the reply's first item is an error. A reply that
//! fails halfway is reported, never replayed, so nothing is said twice. The interactive client
//! has its own internal retries disabled. This crate has no async
//! runtime, so the runtime supplies how to wait.
//!
//! A timeout after the service sent nothing for the transport's whole idle limit is
//! not retried: each try would keep the person waiting that long again for what is
//! almost always the same silence. A connect timeout, or a service's own timeout
//! status, comes sooner and is retried as usual.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use adk_core::{AdkError, ErrorCategory, Llm, LlmRequest, LlmResponseStream, SchemaAdapter};
use futures::StreamExt as _;
use futures::future::BoxFuture;
use sovra_core::code::retry::{Failure, Retry, RetryPolicy};

/// Waits for a duration (the runtime's timer).
pub type RetrySleep = Arc<dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync>;
/// Told before each wait, with the provider's reason.
pub type RetryNotice = Arc<dyn Fn(Retry, &str) + Send + Sync>;

/// How an interactive turn waits between attempts and reports them.
#[derive(Clone)]
pub struct RetryHooks {
    pub sleep: RetrySleep,
    pub on_retry: RetryNotice,
}

impl std::fmt::Debug for RetryHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RetryHooks")
    }
}

/// A transport may receive keep-alives or buffered tool arguments for minutes
/// without producing an event. Still bound an attempt that never produces output.
pub(crate) const STEP_BACKSTOP: Duration = Duration::from_mins(15);

/// Scoped to one turn, including parallel helpers. The transport owns the idle
/// timer until the first item. After that the ordinary progress timer applies.
#[derive(Clone, Debug)]
pub struct TurnRecovery {
    hooks: RetryHooks,
    waiting: crate::code_session::OtherWaits,
}

impl TurnRecovery {
    pub fn new(hooks: RetryHooks) -> Self {
        Self {
            hooks,
            waiting: crate::code_session::OtherWaits::default(),
        }
    }

    pub fn waiting(&self) -> bool {
        self.waiting.any()
    }

    // The research runner owns an idle timer for each independent stream.
    pub(crate) fn wrap_research(&self, inner: Arc<dyn Llm>) -> RetryingLlm {
        RetryingLlm::new(inner, self.hooks.clone())
    }

    pub(crate) fn wrap(&self, inner: Arc<dyn Llm>) -> RetryingLlm {
        let mut llm = RetryingLlm::new(inner, self.hooks.clone());
        llm.before_output = Some(self.waiting.clone());
        llm
    }
}

pub(crate) struct RetryingLlm {
    inner: Arc<dyn Llm>,
    hooks: RetryHooks,
    /// Told while a retry waits, so the pause is not read as a silent model.
    waits: Option<crate::code_session::OtherWaits>,
    before_output: Option<crate::code_session::OtherWaits>,
    /// The transport's idle limit: a timeout this long after the request is the
    /// service's silence, not a hiccup.
    idle: Option<Duration>,
}

impl RetryingLlm {
    pub(crate) fn new(inner: Arc<dyn Llm>, hooks: RetryHooks) -> Self {
        Self {
            inner,
            hooks,
            waits: None,
            before_output: None,
            idle: None,
        }
    }

    /// Does not retry a timeout that came `idle` or more after its request started.
    pub(crate) fn not_after_silence(mut self, idle: Option<Duration>) -> Self {
        self.idle = idle;
        self
    }

    pub(crate) fn reporting_waits(mut self, waits: crate::code_session::OtherWaits) -> Self {
        self.waits = Some(waits);
        self
    }

    /// Waits and returns `true` when `error`, for a request sent at `sent`, is
    /// worth another attempt.
    async fn retry(&self, policy: &mut RetryPolicy, error: &AdkError, sent: Instant) -> bool {
        if self
            .idle
            .is_some_and(|idle| error.category == ErrorCategory::Timeout && sent.elapsed() >= idle)
        {
            return false;
        }
        let failure = classify(error);
        let Some(retry) = policy.next(failure, now_ms(), jitter()) else {
            return false;
        };
        // A busy but reachable provider is still thinking from the user's
        // perspective. Code has a separate attempt counter for all retries.
        if self.before_output.is_none()
            || matches!(failure, Failure::Unreachable | Failure::Timeout)
            || error.code == "model.openrouter.request_failed"
        {
            (self.hooks.on_retry)(retry, &error.message);
        }
        let _wait = self
            .waits
            .as_ref()
            .map(crate::code_session::OtherWaits::begin);
        (self.hooks.sleep)(Duration::from_millis(retry.delay_ms)).await;
        true
    }
}

#[async_trait::async_trait]
impl Llm for RetryingLlm {
    fn name(&self) -> &str {
        self.inner.name()
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let _waiting = self
            .before_output
            .as_ref()
            .map(crate::code_session::OtherWaits::begin);
        let mut policy = RetryPolicy::default();
        loop {
            let sent = Instant::now();
            let first = async {
                let mut replies = self.inner.generate_content(request.clone(), stream).await?;
                let item = replies.next().await.transpose()?;
                Ok(Box::pin(futures::stream::iter(item.map(Ok)).chain(replies))
                    as LlmResponseStream)
            };
            // Code already has its own backstop, which also covers later chunks.
            let outcome = if self.before_output.is_some() {
                match futures::future::select(Box::pin(first), (self.hooks.sleep)(STEP_BACKSTOP))
                    .await
                {
                    futures::future::Either::Left((result, _)) => result,
                    futures::future::Either::Right(_) => {
                        return Err(AdkError::model(
                            "The AI took too long to start replying. Try again or choose another model.",
                        ));
                    }
                }
            } else {
                first.await
            };
            match outcome {
                Err(error) if self.retry(&mut policy, &error, sent).await => {}
                result => return result,
            }
        }
    }

    fn schema_adapter(&self) -> &dyn SchemaAdapter {
        self.inner.schema_adapter()
    }

    fn uses_interactions_api(&self) -> bool {
        self.inner.uses_interactions_api()
    }
}

/// What an ADK error means for retrying.
pub(crate) fn classify(error: &AdkError) -> Failure {
    let retry_after_ms = error.retry.retry_after_ms;
    match error.category {
        ErrorCategory::RateLimited => Failure::RateLimit { retry_after_ms },
        ErrorCategory::Timeout => Failure::Timeout,
        ErrorCategory::Unavailable | ErrorCategory::Internal if network_unreachable(error) => {
            Failure::Unreachable
        }
        ErrorCategory::Unavailable => Failure::ProviderInternal { retry_after_ms },
        ErrorCategory::Internal if error.retry.should_retry => Failure::Retryable,
        ErrorCategory::Internal
        | ErrorCategory::InvalidInput
        | ErrorCategory::Unauthorized
        | ErrorCategory::Forbidden
        | ErrorCategory::NotFound
        | ErrorCategory::Cancelled
        | ErrorCategory::Unsupported
        | ErrorCategory::ResourceExhausted
        | ErrorCategory::Conflict => Failure::Fatal,
    }
}

/// `OpenRouter` gives the same public message for every failure before headers.
/// Inspect the cause chain locally. URLs and raw transport errors stay out of logs.
fn network_unreachable(error: &AdkError) -> bool {
    use std::error::Error as _;
    use std::io::ErrorKind;
    let before_headers = error.code == "model.openrouter.request_failed";
    let mut cause = error.source();
    while let Some(source) = cause {
        if let Some(io) = source.downcast_ref::<std::io::Error>()
            && matches!(
                io.kind(),
                ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable | ErrorKind::NetworkDown
            )
        {
            return true;
        }
        // Hyper reports an incomplete HTTP message without a public IO
        // error kind. Only treat that as offline while awaiting headers.
        if before_headers
            && (source.downcast_ref::<std::io::Error>().is_some_and(|io| {
                matches!(
                    io.kind(),
                    ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::BrokenPipe
                        | ErrorKind::UnexpectedEof
                )
            }) || source.to_string() == "connection closed before message completed")
        {
            return true;
        }
        if unreachable(&source.to_string()) {
            return true;
        }
        cause = source.source();
    }
    unreachable(&error.message)
}

/// Whether the message says this machine couldn't reach the provider at all (the
/// name didn't resolve, or there is no route), which `OpenCode` retries for an hour.
fn unreachable(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "dns error",
        "failed to lookup address",
        "name or service not known",
        "nodename nor servname",
        "network is unreachable",
        "no route to host",
        "network is down",
    ]
    .iter()
    .any(|sign| message.contains(sign))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// A factor in 0.8–1.2 from the clock's sub-millisecond digits; enough to spread
/// sessions that fail together without a random-number dependency.
fn jitter() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    0.8 + f64::from(nanos % 401) / 1_000.0
}

#[cfg(test)]
#[path = "code_retry_tests.rs"]
mod tests;
