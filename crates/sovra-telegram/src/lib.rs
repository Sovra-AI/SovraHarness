//! Telegram adapter: implements `sovra_core::connections::MessagingChannel` over the
//! official Bot API (HTTPS long polling). A person creates a bot with `@BotFather`, pastes
//! its token into Settings, and sends the bot a code to become its owner; Sovra then
//! answers them in that chat.
//!
//! The token is the only secret and lives behind [`TokenStore`], which the composition
//! root backs with the OS keychain. This crate spawns nothing: the runtime calls
//! [`ChannelSession::poll`] in a loop and does the waiting.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use sovra_core::Timestamp;
use sovra_core::connections::{
    ChannelError, ChannelEvent, ChannelSession, ChannelSink, ChannelStartOptions, ChatKind,
    IncomingMessage, LinkedDevice, MessagingChannel, PollOutcome,
};

const API_BASE: &str = "https://api.telegram.org";
/// Long-poll wait Telegram holds the request open for.
const POLL_WAIT_SECS: u64 = 25;
/// Client-side cap: the long poll plus network slack.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(40);
/// Pause after a failed poll, so a dead network does not spin. Doubles with every
/// failure in a row, up to [`RETRY_AT_MOST`].
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(5);
/// The longest pause between polls while Telegram cannot be read.
const RETRY_AT_MOST: Duration = Duration::from_secs(300);
/// A gap this long since the last answered poll means Sovra was not listening (the
/// computer slept, or the network was down): longer than any one poll and its retry.
const RESUMED_AFTER: Duration = Duration::from_secs(100);
/// Messages older than this when first seen waited in Telegram's queue while Sovra was
/// closed; they are recorded but not answered.
const BACKLOG_AFTER: Duration = Duration::from_secs(60);
/// Telegram caps a message at 4096 UTF-16 code units (an emoji counts as two); longer
/// answers are split.
const MAX_MESSAGE_UNITS: usize = 4000;

/// Where the bot token is kept. The composition root decides (OS keychain in release).
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Option<String>;
    fn save(&self, token: &str) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

impl std::fmt::Debug for dyn TokenStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TokenStore")
    }
}

/// A Telegram bot linked through this app.
#[derive(Clone)]
pub struct TelegramChannel {
    tokens: Arc<dyn TokenStore>,
    http: reqwest::Client,
}

impl std::fmt::Debug for TelegramChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramChannel").finish_non_exhaustive()
    }
}

impl TelegramChannel {
    pub fn new(tokens: Arc<dyn TokenStore>) -> Result<Self, ChannelError> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|error| ChannelError::Unavailable(format!("HTTP client: {error}")))?;
        Ok(Self { tokens, http })
    }
}

#[async_trait]
impl MessagingChannel for TelegramChannel {
    async fn start(
        &self,
        options: ChannelStartOptions,
        events: ChannelSink,
    ) -> Result<Arc<dyn ChannelSession>, ChannelError> {
        let fresh = options.token.is_some();
        let Some(token) = options.token.or_else(|| self.tokens.load()) else {
            return Err(ChannelError::Unavailable(
                "No bot token is saved. Paste the token from @BotFather first.".into(),
            ));
        };
        events(ChannelEvent::Connecting);
        let api = Api {
            wire: Arc::new(Http {
                http: self.http.clone(),
                token: token.clone(),
            }),
        };
        let me: User = api.call("getMe", &serde_json::json!({})).await?;
        if fresh {
            self.tokens.save(&token).map_err(|error| {
                ChannelError::Failed(format!("Could not save the token: {error}"))
            })?;
        }
        let username = me.username.clone().unwrap_or_else(|| me.first_name.clone());
        tracing::info!(bot = %username, "telegram bot connected");
        events(ChannelEvent::Connected {
            device: LinkedDevice {
                phone_display: format!("@{username}"),
                device_jid: me.id.to_string(),
                companion_name: me.first_name,
                linked_at: Timestamp(0),
            },
        });
        Ok(Arc::new(Session::new(api, events, now_unix)))
    }

    fn has_saved_link(&self) -> bool {
        self.tokens.load().is_some()
    }

    fn forget(&self) -> Result<(), ChannelError> {
        self.tokens.clear().map_err(ChannelError::Failed)
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// One Bot API client bound to a token. The token never appears in errors or logs.
#[derive(Clone)]
struct Api {
    wire: Arc<dyn Wire>,
}

/// How a Bot API call travels. Real calls go over HTTPS; tests answer from a script.
#[async_trait]
trait Wire: Send + Sync {
    async fn post(&self, method: &str, body: &serde_json::Value) -> Result<ApiResponse, ApiError>;
}

struct Http {
    http: reqwest::Client,
    token: String,
}

#[derive(Debug, Deserialize)]
struct ApiResponse {
    ok: bool,
    result: Option<serde_json::Value>,
    description: Option<String>,
    error_code: Option<u16>,
    parameters: Option<ResponseParameters>,
}

#[derive(Debug, Deserialize)]
struct ResponseParameters {
    retry_after: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
struct User {
    id: i64,
    first_name: String,
    #[serde(default)]
    last_name: Option<String>,
    #[serde(default)]
    username: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Chat {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Debug, Deserialize)]
struct Message {
    #[serde(rename = "message_id")]
    id: i64,
    date: i64,
    chat: Chat,
    #[serde(default)]
    from: Option<User>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Update {
    #[serde(default)]
    message: Option<Message>,
}

/// Why a Bot API call failed, with the parts the caller acts on.
#[derive(Debug)]
enum ApiError {
    /// Telegram answered with an error. 401 means the token was revoked.
    Rejected {
        code: u16,
        description: String,
        retry_after: Option<u64>,
    },
    /// No usable answer (network, timeout, bad JSON).
    Transport(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected {
                code, description, ..
            } => write!(f, "Telegram refused the request ({code}): {description}"),
            Self::Transport(message) => write!(f, "Telegram could not be reached: {message}"),
        }
    }
}

impl From<ApiError> for ChannelError {
    fn from(error: ApiError) -> Self {
        match &error {
            ApiError::Rejected { code: 401, .. } => Self::Failed(
                "Telegram does not accept this token. Check it in @BotFather and paste it again."
                    .into(),
            ),
            ApiError::Rejected { .. } | ApiError::Transport(_) => Self::Failed(error.to_string()),
        }
    }
}

#[async_trait]
impl Wire for Http {
    async fn post(&self, method: &str, body: &serde_json::Value) -> Result<ApiResponse, ApiError> {
        let url = format!("{API_BASE}/bot{}/{method}", self.token);
        let response = self
            .http
            .post(&url)
            .json(body)
            .send()
            .await
            .map_err(|error| ApiError::Transport(describe(&error)))?;
        response
            .json()
            .await
            .map_err(|error| ApiError::Transport(describe(&error)))
    }
}

impl Api {
    async fn call<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        body: &serde_json::Value,
    ) -> Result<T, ApiError> {
        let parsed = self.wire.post(method, body).await?;
        match (parsed.ok, parsed.result) {
            (true, Some(result)) => serde_json::from_value(result)
                .map_err(|_| ApiError::Transport("unexpected answer".into())),
            _ => Err(ApiError::Rejected {
                code: parsed.error_code.unwrap_or(0),
                description: parsed
                    .description
                    .unwrap_or_else(|| "no description".into()),
                retry_after: parsed.parameters.and_then(|p| p.retry_after),
            }),
        }
    }
}

/// Reqwest errors can embed the request URL, which carries the token; keep only the kind.
fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "timed out".into()
    } else if error.is_connect() {
        "connection failed".into()
    } else if error.is_decode() {
        "unexpected answer".into()
    } else if let Some(status) = error.status() {
        format!("HTTP {status}")
    } else {
        "request failed".into()
    }
}

struct Session {
    api: Api,
    events: ChannelSink,
    /// Next `update_id` to ask for; Telegram drops everything before it.
    offset: AtomicI64,
    /// Set by `stop`/`logout`. Every event is reported while holding this lock, so once
    /// `stop` has returned nothing more from this session reaches the link: the next
    /// session shares the same sink, and a poll that was still in the air must not speak
    /// into it.
    stopped: Mutex<bool>,
    /// Wakes the poll that is waiting on Telegram when the session stops.
    waiting: Mutex<Option<std::task::Waker>>,
    offline: AtomicBool,
    /// Failed polls in a row, for the growing pause between tries.
    failures: AtomicU32,
    /// When Sovra (re)started listening: at start, and again after a long gap.
    /// Messages from well before it waited in Telegram's queue.
    listening_since: AtomicI64,
    /// When the last answered poll finished.
    last_poll: AtomicI64,
    /// Seconds since 1970; swapped in tests.
    clock: fn() -> i64,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("stopped", &self.is_stopped())
            .finish_non_exhaustive()
    }
}

/// The pause before the next poll after `failures` failed ones in a row.
fn retry_wait(failures: u32) -> Duration {
    RETRY_AFTER_ERROR
        .saturating_mul(1u32.checked_shl(failures).unwrap_or(u32::MAX))
        .min(RETRY_AT_MOST)
}

/// The wait used when Telegram says "slow down" without saying for how long.
const SLOW_DOWN_WAIT: Duration = Duration::from_secs(1);

/// Why `send_text` stopped, saying how much of the answer did reach the chat.
/// A "slow down" carries the wait Telegram asked for and the parts not sent
/// yet, so the caller can wait and send exactly the rest.
fn send_failed(error: ApiError, sent: usize, parts: &[String]) -> ChannelError {
    let total = parts.len();
    let progress = |reason: String| {
        if sent == 0 {
            reason
        } else {
            format!("Only the first {sent} of {total} parts of this answer were sent. {reason}")
        }
    };
    match &error {
        ApiError::Rejected {
            code: 429,
            retry_after,
            ..
        } => ChannelError::SlowDown {
            retry_after: retry_after.map_or(SLOW_DOWN_WAIT, Duration::from_secs),
            sent_parts: sent,
            // Splitting loses nothing, so the parts left are the text left.
            unsent: parts.get(sent..).unwrap_or_default().concat(),
            message: progress(match retry_after {
                Some(seconds) => {
                    format!("Telegram asked Sovra to slow down. Try again in {seconds} seconds.")
                }
                None => "Telegram asked Sovra to slow down. Try again in a moment.".into(),
            }),
        },
        ApiError::Rejected { .. } | ApiError::Transport(_) => {
            if sent == 0 {
                error.into()
            } else {
                ChannelError::Failed(progress(error.to_string()))
            }
        }
    }
}

impl Session {
    fn new(api: Api, events: ChannelSink, clock: fn() -> i64) -> Self {
        let now = clock();
        Self {
            api,
            events,
            offset: AtomicI64::new(0),
            stopped: Mutex::new(false),
            waiting: Mutex::new(None),
            offline: AtomicBool::new(false),
            failures: AtomicU32::new(0),
            listening_since: AtomicI64::new(now),
            last_poll: AtomicI64::new(now),
            clock,
        }
    }

    fn is_stopped(&self) -> bool {
        *self.stopped.lock().expect("stop lock is never poisoned")
    }

    fn halt(&self) {
        *self.stopped.lock().expect("stop lock is never poisoned") = true;
        let waiting = self
            .waiting
            .lock()
            .expect("waker lock is never poisoned")
            .take();
        if let Some(waiting) = waiting {
            waiting.wake();
        }
    }

    /// Reports `event` unless the session has stopped. `false` when it has.
    fn emit(&self, event: ChannelEvent) -> bool {
        let stopped = self.stopped.lock().expect("stop lock is never poisoned");
        if *stopped {
            return false;
        }
        (self.events)(event);
        true
    }

    /// Reports `event` as this session's last word and stops it.
    fn emit_and_halt(&self, event: ChannelEvent) {
        {
            let mut stopped = self.stopped.lock().expect("stop lock is never poisoned");
            if *stopped {
                return;
            }
            (self.events)(event);
            *stopped = true;
        }
        self.halt();
    }

    /// Runs `call` to its end, or drops it (`None`) the moment the session stops, so a
    /// long poll in the air is given up at once and its answer never acted on.
    async fn unless_stopped<T>(&self, call: impl Future<Output = T>) -> Option<T> {
        let mut call = std::pin::pin!(call);
        std::future::poll_fn(|cx| {
            *self.waiting.lock().expect("waker lock is never poisoned") = Some(cx.waker().clone());
            // Checked after the waker is in place: a stop from here on wakes this poll.
            if self.is_stopped() {
                return std::task::Poll::Ready(None);
            }
            // And once more when the answer is in: it may have crossed with the stop.
            call.as_mut()
                .poll(cx)
                .map(|answer| (!self.is_stopped()).then_some(answer))
        })
        .await
    }

    /// The pause after one more failed poll.
    fn wait_after_failure(&self) -> Duration {
        retry_wait(self.failures.fetch_add(1, Ordering::SeqCst))
    }
}

#[async_trait]
impl ChannelSession for Session {
    async fn send_text(&self, chat_jid: &str, text: &str) -> Result<String, ChannelError> {
        let chat_id: i64 = chat_jid
            .parse()
            .map_err(|_| ChannelError::Failed(format!("Bad Telegram chat id: {chat_jid}")))?;
        // Telegram refuses an empty message, so one is never sent, alone or as a part.
        let parts: Vec<String> = split_message(text)
            .into_iter()
            .filter(|part| !part.trim().is_empty())
            .collect();
        if parts.is_empty() {
            return Err(ChannelError::Failed("There is nothing to send.".into()));
        }
        let mut last_id = String::new();
        for (sent, part) in parts.iter().enumerate() {
            let message: Message = self
                .api
                .call(
                    "sendMessage",
                    &serde_json::json!({ "chat_id": chat_id, "text": part }),
                )
                .await
                .map_err(|error| send_failed(error, sent, &parts))?;
            last_id = message.id.to_string();
        }
        Ok(last_id)
    }

    async fn logout(&self) {
        self.halt();
    }

    async fn stop(&self) {
        self.halt();
    }

    fn own_chat_jid(&self) -> Option<String> {
        None
    }

    async fn poll(&self) -> PollOutcome {
        if self.is_stopped() {
            return PollOutcome::Finished;
        }
        let body = serde_json::json!({
            "offset": self.offset.load(Ordering::SeqCst),
            "timeout": POLL_WAIT_SECS,
            "allowed_updates": ["message"],
        });
        // Each update is read on its own further down: one that cannot be read must not
        // hold back the rest, or the same batch would be fetched again for ever.
        let Some(answer) = self
            .unless_stopped(self.api.call::<Vec<serde_json::Value>>("getUpdates", &body))
            .await
        else {
            return PollOutcome::Finished;
        };
        let updates = match answer {
            Ok(updates) => updates,
            Err(ApiError::Rejected {
                code: 401,
                description,
                ..
            }) => {
                self.emit_and_halt(ChannelEvent::LoggedOut {
                    reason: description,
                });
                return PollOutcome::Finished;
            }
            Err(ApiError::Rejected { code: 409, .. }) => {
                if !self.offline.swap(true, Ordering::SeqCst) {
                    self.emit(ChannelEvent::Offline {
                        reason: "another program is reading this bot's messages".into(),
                    });
                }
                return PollOutcome::Wait(self.wait_after_failure().max(RETRY_AFTER_ERROR * 2));
            }
            Err(ApiError::Rejected {
                code: 429,
                retry_after,
                ..
            }) => {
                return PollOutcome::Wait(Duration::from_secs(retry_after.unwrap_or(5).max(1)));
            }
            Err(error) => {
                if !self.offline.swap(true, Ordering::SeqCst) {
                    self.emit(ChannelEvent::Offline {
                        reason: error.to_string(),
                    });
                }
                return PollOutcome::Wait(self.wait_after_failure());
            }
        };
        self.failures.store(0, Ordering::SeqCst);
        if self.offline.swap(false, Ordering::SeqCst) {
            let Some(me) = self
                .unless_stopped(self.api.call::<User>("getMe", &serde_json::json!({})))
                .await
            else {
                return PollOutcome::Finished;
            };
            if let Ok(me) = me {
                let username = me.username.clone().unwrap_or_else(|| me.first_name.clone());
                self.emit(ChannelEvent::Connected {
                    device: LinkedDevice {
                        phone_display: format!("@{username}"),
                        device_jid: me.id.to_string(),
                        companion_name: me.first_name,
                        linked_at: Timestamp(0),
                    },
                });
            } else {
                // Not announced yet: the next answered poll tries again.
                self.offline.store(true, Ordering::SeqCst);
            }
        }
        let now = (self.clock)();
        let previous = self.last_poll.swap(now, Ordering::SeqCst);
        if now.saturating_sub(previous) > seconds(RESUMED_AFTER) {
            // Nothing was read for a while (the computer slept, the network was down):
            // what queued meanwhile is old news, as it is after a start.
            self.listening_since.store(now, Ordering::SeqCst);
        }
        let backlog_before = self
            .listening_since
            .load(Ordering::SeqCst)
            .saturating_sub(seconds(BACKLOG_AFTER));
        for update in updates {
            let Some(update_id) = update.get("update_id").and_then(serde_json::Value::as_i64)
            else {
                tracing::warn!("skipped a Telegram update with no number");
                continue;
            };
            self.offset
                .store(update_id.saturating_add(1), Ordering::SeqCst);
            let update: Update = match serde_json::from_value(update) {
                Ok(update) => update,
                Err(error) => {
                    tracing::warn!(update_id, %error, "skipped a Telegram update that could not be read");
                    continue;
                }
            };
            let Some(message) = update.message else {
                continue;
            };
            let Some(text) = message.text else { continue };
            let sender = message.from.as_ref();
            let delivered = self.emit(ChannelEvent::Message(IncomingMessage {
                id: format!("{}:{}", message.chat.id, message.id),
                chat_jid: message.chat.id.to_string(),
                sender_jid: sender.map_or_else(String::new, |user| user.id.to_string()),
                sender_name: sender.map_or_else(String::new, display_name),
                text,
                from_me: false,
                chat: if message.chat.kind == "private" {
                    ChatKind::Direct
                } else {
                    ChatKind::Group
                },
                backlog: message.date < backlog_before,
            }));
            if !delivered {
                return PollOutcome::Finished;
            }
        }
        PollOutcome::Again
    }
}

fn seconds(duration: Duration) -> i64 {
    i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
}

fn display_name(user: &User) -> String {
    match (&user.last_name, &user.username) {
        (Some(last), _) if !last.is_empty() => format!("{} {last}", user.first_name),
        (_, Some(username)) if user.first_name.is_empty() => format!("@{username}"),
        _ => user.first_name.clone(),
    }
}

/// How much of Telegram's limit `text` uses: UTF-16 code units, as Telegram counts.
fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Splits long answers at paragraph or line breaks so each part fits Telegram's limit.
/// Lengths are kept as running counts, so a very long answer is walked once.
fn split_message(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut current_units = 0;
    for paragraph in text.split_inclusive('\n') {
        let paragraph_units = units(paragraph);
        if current_units + paragraph_units > MAX_MESSAGE_UNITS && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
            current_units = 0;
        }
        if paragraph_units > MAX_MESSAGE_UNITS {
            // One line longer than a message: cut wherever the limit falls.
            for ch in paragraph.chars() {
                if current_units + ch.len_utf16() > MAX_MESSAGE_UNITS {
                    parts.push(std::mem::take(&mut current));
                    current_units = 0;
                }
                current.push(ch);
                current_units += ch.len_utf16();
            }
        } else {
            current.push_str(paragraph);
            current_units += paragraph_units;
        }
    }
    if !current.trim().is_empty() || parts.is_empty() {
        parts.push(current);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Answers Bot API calls from a script, in order, and records what was asked.
    #[derive(Default)]
    struct Script {
        answers: Mutex<VecDeque<Result<serde_json::Value, ApiError>>>,
        calls: Mutex<Vec<(String, serde_json::Value)>>,
        /// Run when a call arrives, before it is answered.
        on_call: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    }

    #[async_trait]
    impl Wire for Script {
        async fn post(
            &self,
            method: &str,
            body: &serde_json::Value,
        ) -> Result<ApiResponse, ApiError> {
            self.calls
                .lock()
                .expect("not poisoned")
                .push((method.to_owned(), body.clone()));
            if let Some(on_call) = &*self.on_call.lock().expect("not poisoned") {
                on_call();
            }
            let answer = self.answers.lock().expect("not poisoned").pop_front();
            match answer {
                Some(Ok(result)) => Ok(ApiResponse {
                    ok: true,
                    result: Some(result),
                    description: None,
                    error_code: None,
                    parameters: None,
                }),
                Some(Err(error)) => Err(error),
                // Nothing scripted: Telegram holds the long poll open.
                None => std::future::pending().await,
            }
        }
    }

    type Seen = Arc<Mutex<Vec<ChannelEvent>>>;

    fn session(
        answers: Vec<Result<serde_json::Value, ApiError>>,
        clock: fn() -> i64,
    ) -> (Arc<Session>, Arc<Script>, Seen) {
        let script = Arc::new(Script {
            answers: Mutex::new(answers.into()),
            ..Script::default()
        });
        let seen = Seen::default();
        let sink = seen.clone();
        let events: ChannelSink = Arc::new(move |event| {
            sink.lock().expect("not poisoned").push(event);
        });
        let api = Api {
            wire: script.clone(),
        };
        (Arc::new(Session::new(api, events, clock)), script, seen)
    }

    fn rejected(code: u16, retry_after: Option<u64>) -> ApiError {
        ApiError::Rejected {
            code,
            description: "no".into(),
            retry_after,
        }
    }

    fn text_update(update_id: i64, date: i64, text: &str) -> serde_json::Value {
        serde_json::json!({
            "update_id": update_id,
            "message": {
                "message_id": update_id,
                "date": date,
                "chat": { "id": 5, "type": "private" },
                "from": { "id": 6, "first_name": "Sam" },
                "text": text,
            },
        })
    }

    fn messages(seen: &Seen) -> Vec<(String, bool)> {
        seen.lock()
            .expect("not poisoned")
            .iter()
            .filter_map(|event| match event {
                ChannelEvent::Message(message) => Some((message.text.clone(), message.backlog)),
                _ => None,
            })
            .collect()
    }

    fn fixed_clock() -> i64 {
        1_000_000
    }

    #[tokio::test]
    async fn a_poll_in_the_air_when_the_session_stops_is_dropped_and_says_nothing() {
        // Telegram never answers: the long poll is still open when the link is stopped.
        let (session, script, seen) = session(Vec::new(), fixed_clock);
        let mut polling = tokio::task::JoinSet::new();
        {
            let session = session.clone();
            polling.spawn(async move { session.poll().await });
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            while script.calls.lock().expect("not poisoned").is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the poll goes out");
        session.stop().await;
        let outcome = tokio::time::timeout(Duration::from_secs(10), polling.join_next())
            .await
            .expect("the poll ends at once, not when Telegram answers")
            .expect("the poll was started")
            .expect("task finishes");
        assert_eq!(outcome, PollOutcome::Finished);
        assert!(seen.lock().expect("not poisoned").is_empty());
    }

    #[tokio::test]
    async fn an_answer_that_arrives_after_the_session_stopped_reaches_nobody() {
        for answer in [
            Ok(serde_json::json!([text_update(
                1,
                1_000_000,
                "for the old bot"
            )])),
            // The old token was revoked: this must not log the *next* session out.
            Err(rejected(401, None)),
            // The newer session's poll displaced this one.
            Err(rejected(409, None)),
            Err(ApiError::Transport("timed out".into())),
        ] {
            let (session, script, seen) = session(vec![answer], fixed_clock);
            // The link is stopped while the request is on its way back.
            let stopping = session.clone();
            *script.on_call.lock().expect("not poisoned") = Some(Box::new(move || stopping.halt()));
            assert_eq!(session.poll().await, PollOutcome::Finished);
            assert!(
                seen.lock().expect("not poisoned").is_empty(),
                "a stopped session spoke: {:?}",
                seen.lock().expect("not poisoned")
            );
            assert_eq!(session.poll().await, PollOutcome::Finished);
        }
    }

    #[tokio::test]
    async fn another_reader_is_reported_once_and_polled_for_less_and_less_often() {
        let conflict = || Err(rejected(409, None));
        let (session, _script, seen) = session(
            vec![conflict(), conflict(), conflict(), conflict()],
            fixed_clock,
        );
        let mut waits = Vec::new();
        for _ in 0..4 {
            match session.poll().await {
                PollOutcome::Wait(wait) => waits.push(wait.as_secs()),
                other => panic!("expected a wait, got {other:?}"),
            }
        }
        assert_eq!(waits, vec![10, 10, 20, 40]);
        let offline = seen
            .lock()
            .expect("not poisoned")
            .iter()
            .filter(|event| matches!(event, ChannelEvent::Offline { .. }))
            .count();
        assert_eq!(offline, 1, "said once, not every ten seconds");
    }

    #[test]
    fn the_pause_between_failed_polls_doubles_up_to_five_minutes() {
        let waits: Vec<u64> = (0..9).map(|n| retry_wait(n).as_secs()).collect();
        assert_eq!(waits, vec![5, 10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(retry_wait(u32::MAX), RETRY_AT_MOST);
    }

    #[tokio::test]
    async fn the_pause_starts_over_once_telegram_answers_again() {
        let down = || Err(ApiError::Transport("connection failed".into()));
        let (session, _script, seen) = session(
            vec![
                down(),
                down(),
                Ok(serde_json::json!([])),
                Ok(serde_json::json!({ "id": 9, "first_name": "Bot" })),
                down(),
            ],
            fixed_clock,
        );
        assert_eq!(
            session.poll().await,
            PollOutcome::Wait(Duration::from_secs(5))
        );
        assert_eq!(
            session.poll().await,
            PollOutcome::Wait(Duration::from_secs(10))
        );
        assert_eq!(session.poll().await, PollOutcome::Again);
        assert_eq!(
            session.poll().await,
            PollOutcome::Wait(Duration::from_secs(5))
        );
        let kinds: Vec<&str> = seen
            .lock()
            .expect("not poisoned")
            .iter()
            .map(|event| match event {
                ChannelEvent::Offline { .. } => "offline",
                ChannelEvent::Connected { .. } => "connected",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, vec!["offline", "connected", "offline"]);
    }

    #[tokio::test]
    async fn an_update_that_cannot_be_read_is_skipped_and_never_fetched_again() {
        let batch = serde_json::json!([
            // A message with none of the fields this crate expects.
            { "update_id": 41, "message": { "surprise": true } },
            text_update(42, 1_000_000, "hello"),
        ]);
        let (session, script, seen) =
            session(vec![Ok(batch), Ok(serde_json::json!([]))], fixed_clock);
        assert_eq!(session.poll().await, PollOutcome::Again);
        assert_eq!(messages(&seen), vec![("hello".to_owned(), false)]);
        assert_eq!(session.poll().await, PollOutcome::Again);
        let calls = script.calls.lock().expect("not poisoned");
        assert_eq!(calls[1].1["offset"], 43, "the next poll starts past both");
    }

    static NOW: AtomicI64 = AtomicI64::new(0);

    fn moving_clock() -> i64 {
        NOW.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn messages_that_queued_while_the_computer_slept_are_marked_as_old_news() {
        let start = 2_000_000;
        NOW.store(start, Ordering::SeqCst);
        let (session, _script, seen) = session(
            vec![
                Ok(serde_json::json!([
                    text_update(1, start - 600, "sent before Sovra opened"),
                    text_update(2, start + 20, "fresh"),
                ])),
                Ok(serde_json::json!([
                    text_update(3, start + 3600, "sent while the lid was shut"),
                    text_update(4, start + 8 * 3600 - 5, "sent just before waking"),
                ])),
                Ok(serde_json::json!([text_update(
                    5,
                    start + 8 * 3600 + 30,
                    "fresh again"
                )])),
            ],
            moving_clock,
        );
        NOW.store(start + 25, Ordering::SeqCst);
        assert_eq!(session.poll().await, PollOutcome::Again);
        // The lid is shut for eight hours; the next answered poll is after waking.
        NOW.store(start + 8 * 3600, Ordering::SeqCst);
        assert_eq!(session.poll().await, PollOutcome::Again);
        NOW.store(start + 8 * 3600 + 31, Ordering::SeqCst);
        assert_eq!(session.poll().await, PollOutcome::Again);
        assert_eq!(
            messages(&seen),
            vec![
                ("sent before Sovra opened".to_owned(), true),
                ("fresh".to_owned(), false),
                ("sent while the lid was shut".to_owned(), true),
                ("sent just before waking".to_owned(), false),
                ("fresh again".to_owned(), false),
            ]
        );
    }

    fn sent(id: i64) -> serde_json::Value {
        serde_json::json!({
            "message_id": id,
            "date": 1,
            "chat": { "id": 5, "type": "private" },
        })
    }

    #[tokio::test]
    async fn an_empty_answer_is_refused_before_anything_is_sent() {
        let (session, script, _seen) = session(Vec::new(), fixed_clock);
        for nothing in ["", "  \n\n "] {
            assert!(session.send_text("5", nothing).await.is_err());
        }
        assert!(script.calls.lock().expect("not poisoned").is_empty());
    }

    #[tokio::test]
    async fn a_long_answer_cut_short_by_a_slow_down_says_how_much_was_sent() {
        let (session, script, _seen) =
            session(vec![Ok(sent(1)), Err(rejected(429, Some(7)))], fixed_clock);
        let text = format!(
            "{}\n{}\n{}",
            "a".repeat(3000),
            "b".repeat(3000),
            "c".repeat(3000)
        );
        let error = session
            .send_text("5", &text)
            .await
            .expect_err("the second part was refused");
        let message = error.to_string();
        assert!(message.contains("first 1 of 3 parts"), "{message}");
        assert!(message.contains("7 seconds"), "{message}");
        assert_eq!(script.calls.lock().expect("not poisoned").len(), 2);
        // The error says how long to wait and holds exactly what is left, so
        // the runtime can finish the answer instead of leaving it half sent.
        let ChannelError::SlowDown {
            retry_after,
            sent_parts,
            unsent,
            ..
        } = error
        else {
            panic!("a slow-down is its own kind of error: {error:?}");
        };
        assert_eq!(retry_after, Duration::from_secs(7));
        assert_eq!(sent_parts, 1);
        assert_eq!(
            unsent,
            format!("{}\n{}", "b".repeat(3000), "c".repeat(3000))
        );
        assert!(text.ends_with(&unsent));

        // Nothing sent yet: the plain reason, with the wait Telegram asked for.
        let (session, _script, _seen) = session_refusing_first();
        let message = session
            .send_text("5", "hello")
            .await
            .expect_err("refused")
            .to_string();
        assert!(
            message.contains("3 seconds") && !message.contains("parts"),
            "{message}"
        );
    }

    fn session_refusing_first() -> (Arc<Session>, Arc<Script>, Seen) {
        session(vec![Err(rejected(429, Some(3)))], fixed_clock)
    }

    #[test]
    fn long_answers_split_at_line_breaks_within_the_limit() {
        let text = format!("{}\n{}", "a".repeat(3000), "b".repeat(3000));
        let parts = split_message(&text);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| units(p) <= MAX_MESSAGE_UNITS));
        assert_eq!(parts.concat(), text, "nothing is lost or reordered");
        assert_eq!(split_message("short"), vec!["short".to_owned()]);
        let huge = "x".repeat(9000);
        let parts = split_message(&huge);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.concat(), huge);
    }

    #[test]
    fn emoji_count_twice_towards_the_limit_as_telegram_counts_them() {
        // 4000 emoji are 4000 characters but 8000 of Telegram's units.
        for text in [
            "😀".repeat(4000),
            format!("{}\n{}", "😀".repeat(1500), "😀".repeat(1500)),
        ] {
            let parts = split_message(&text);
            assert!(parts.len() >= 2);
            assert!(
                parts.iter().all(|part| part.encode_utf16().count() <= 4096),
                "a part is over Telegram's limit"
            );
            assert_eq!(parts.concat(), text);
        }
    }

    #[test]
    fn a_very_long_single_line_is_split_in_one_pass() {
        let text = "y".repeat(1024 * 1024);
        let started = std::time::Instant::now();
        let parts = split_message(&text);
        assert_eq!(parts.len(), (1024 * 1024usize).div_ceil(MAX_MESSAGE_UNITS));
        assert!(parts.iter().all(|part| units(part) <= MAX_MESSAGE_UNITS));
        // Recounting the buffer for every character took minutes at this size.
        assert!(started.elapsed() < Duration::from_secs(5));
        // Many short lines are not recounted either.
        let lines = "line\n".repeat(200_000);
        let parts = split_message(&lines);
        assert_eq!(parts.concat(), lines);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn names_fall_back_sensibly() {
        let user = User {
            id: 1,
            first_name: "Sam".into(),
            last_name: Some("Lee".into()),
            username: Some("sam".into()),
        };
        assert_eq!(display_name(&user), "Sam Lee");
        let only_handle = User {
            id: 2,
            first_name: String::new(),
            last_name: None,
            username: Some("handle".into()),
        };
        assert_eq!(display_name(&only_handle), "@handle");
    }
}
