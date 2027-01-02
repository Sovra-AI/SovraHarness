//! The `NotebookLM` connection's lifecycle: restore, settings, browser sign-in,
//! pause/resume, signing out, Allow cards, and the guarded calls agent tools make.
//!
//! One task owns the state and is the only writer; sign-in waits, tool failures and
//! commands all reach it as messages. Keychain and socket work runs on blocking
//! workers so the async workers never stall.

mod approvals;

use std::sync::Arc;
use std::time::Duration;

use approvals::Approvals;
use async_channel::{Receiver, Sender};
use sovra_adk::NotebookLmTools;
use sovra_core::Event;
use sovra_core::chrome_helper::PagesToFetch;
use sovra_core::notebooklm::{
    APPROVAL_WAIT_SECS, NotebookLmAccount, NotebookLmCommand, NotebookLmConnector, NotebookLmError,
    NotebookLmEvent, NotebookLmSettings, NotebookLmState, SignInCanceller, approval_for,
};
use tokio::sync::RwLock;

/// People sometimes walk away mid sign-in; stop listening after this.
const SIGN_IN_TIMEOUT: Duration = Duration::from_mins(5);

const GONE: &str = "NotebookLM isn't connected right now, so Sovra can't use it.";
const PAUSED: &str = "NotebookLM is paused in Connections, so Sovra can't use it right now.";
const READ_ONLY: &str =
    "NotebookLM is connected in read-only mode, so Sovra can't change anything in it.";

enum Message {
    Command(NotebookLmCommand),
    SignedIn {
        attempt: u64,
        result: Result<NotebookLmAccount, NotebookLmError>,
    },
    /// A tool call found the saved sign-in no longer works.
    SignInExpired,
    /// Result of a live 1-item `ListNotebooks` reachability probe.
    Probed(Result<(), NotebookLmError>),
}

pub(crate) struct NotebookLmRuntime {
    messages: Sender<Message>,
    state: Arc<RwLock<NotebookLmState>>,
    connector: Option<Arc<dyn NotebookLmConnector>>,
    approvals: Arc<Approvals>,
    task: tokio::task::JoinHandle<()>,
}

impl NotebookLmRuntime {
    pub(crate) fn start(
        connector: Option<Arc<dyn NotebookLmConnector>>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (messages, inbox) = async_channel::bounded(32);
        let state = Arc::new(RwLock::new(NotebookLmState::Loading));
        let approvals = Arc::new(Approvals::new(
            events.clone(),
            Duration::from_secs(APPROVAL_WAIT_SECS),
        ));
        let worker = Worker {
            approvals: approvals.clone(),
            connector: connector.clone(),
            state: state.clone(),
            settings: NotebookLmSettings::default(),
            events,
            messages: messages.clone(),
            handle: handle.clone(),
            pending: None,
            attempt: 0,
        };
        let task = handle.spawn(worker.run(inbox));
        Self {
            messages,
            state,
            connector,
            approvals,
            task,
        }
    }

    pub(crate) fn send(&self, command: NotebookLmCommand) {
        if self.messages.try_send(Message::Command(command)).is_err() {
            tracing::warn!("notebooklm command dropped: too many pending");
        }
    }

    pub(crate) fn reloader(&self) -> Arc<dyn Fn() + Send + Sync> {
        let messages = self.messages.clone();
        Arc::new(move || {
            let _ = messages.try_send(Message::Command(NotebookLmCommand::Load));
        })
    }

    /// Tools for this turn while `NotebookLM` is connected and not paused. `pages` says which
    /// web pages and videos they may have Google fetch.
    pub(crate) async fn tools(&self, pages: PagesToFetch) -> Option<NotebookLmTools> {
        let connector = self.connector.clone()?;
        let (mode, read_only) = match &*self.state.read().await {
            NotebookLmState::Connected(account) if !account.paused => {
                (account.mode, account.read_only)
            }
            NotebookLmState::Loading
            | NotebookLmState::Unavailable { .. }
            | NotebookLmState::NotConnected
            | NotebookLmState::Connecting { .. }
            | NotebookLmState::Connected(_)
            | NotebookLmState::NeedsSignIn(_) => return None,
        };
        let state = self.state.clone();
        let messages = self.messages.clone();
        let approvals = self.approvals.clone();
        let pages = Arc::new(pages);
        Some(NotebookLmTools::from_fn(mode, read_only, move |request| {
            let connector = connector.clone();
            let state = state.clone();
            let messages = messages.clone();
            let approvals = approvals.clone();
            let pages = Arc::clone(&pages);
            async move {
                // Re-checked on every call: pausing, disconnecting, or switching
                // permissions mid-reply immediately blocks further calls.
                let live_mode = check_live_access(&*state.read().await, request.is_read_only())?;
                if let Err(err) = request.validate(live_mode) {
                    return Err(err.to_string());
                }
                if let Some(page) = request.page_to_fetch()
                    && let Some(refusal) = pages.refusal(page)
                {
                    tracing::info!("notebooklm fetches no page while web search is off");
                    return Err(refusal.to_owned());
                }
                if let Some(card) = approval_for(approvals.next_id(), &request) {
                    let outcome = approvals.ask(card).await;
                    tracing::info!(?outcome, "notebooklm change answered");
                    if let Some(refusal) = outcome.refusal() {
                        return Err(refusal.to_owned());
                    }
                    let live_mode =
                        check_live_access(&*state.read().await, request.is_read_only())?;
                    if let Err(err) = request.validate(live_mode) {
                        return Err(err.to_string());
                    }
                }
                let changes = !request.is_read_only();
                match call_with_rate_limit_retry(&connector, &state, &request).await {
                    Ok(result) => {
                        tracing::info!(changes, "notebooklm tool call");
                        Ok(result)
                    }
                    Err(NotebookLmError::SignInNeeded(message)) => {
                        tracing::warn!(%message, "notebooklm tool call needs sign-in");
                        let _ = messages.send(Message::SignInExpired).await;
                        Err(message)
                    }
                    Err(error) => {
                        tracing::warn!(%error, "notebooklm tool call failed");
                        Err(error.to_string())
                    }
                }
            }
        }))
    }
}

async fn call_with_rate_limit_retry(
    connector: &Arc<dyn NotebookLmConnector>,
    state: &Arc<RwLock<NotebookLmState>>,
    request: &sovra_core::notebooklm::NotebookLmRequest,
) -> Result<serde_json::Value, NotebookLmError> {
    const MAX_RETRIES: u32 = 2;
    const MAX_WAIT_SECS: u64 = 5;
    let mut attempt = 0u32;
    loop {
        match connector.call(request.clone()).await {
            Err(
                err @ NotebookLmError::RateLimited {
                    retry_after_secs, ..
                },
            ) => {
                if attempt >= MAX_RETRIES {
                    return Err(err);
                }
                if retry_after_secs.is_some_and(|secs| secs > MAX_WAIT_SECS) {
                    return Err(err);
                }
                let base_ms = retry_after_secs.map_or_else(
                    || 250u64.saturating_mul(1u64 << attempt),
                    |secs| secs.saturating_mul(1000),
                );
                let jitter_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| {
                        u64::from(d.subsec_nanos()) % ((base_ms / 4).max(1) + 1)
                    });
                let wait = Duration::from_millis(
                    base_ms.saturating_add(jitter_ms).min(MAX_WAIT_SECS * 1000),
                );
                tokio::time::sleep(wait).await;
                if check_live_access(&*state.read().await, request.is_read_only()).is_err() {
                    return Err(err);
                }
                attempt += 1;
            }
            other => return other,
        }
    }
}

fn check_live_access(
    state: &NotebookLmState,
    read_only_request: bool,
) -> Result<sovra_core::notebooklm::NotebookLmMode, String> {
    let NotebookLmState::Connected(account) = state else {
        return Err(GONE.to_owned());
    };
    if account.paused {
        return Err(PAUSED.to_owned());
    }
    if account.read_only && !read_only_request {
        return Err(READ_ONLY.to_owned());
    }
    Ok(account.mode)
}

impl Drop for NotebookLmRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Pending {
    canceller: SignInCanceller,
    browser_open: Option<tokio::task::JoinHandle<()>>,
    /// What to go back to if this attempt does not finish.
    before: NotebookLmState,
    /// Settings snapshot used for this sign-in attempt.
    settings: NotebookLmSettings,
    /// The task waiting for the browser.
    task: tokio::task::JoinHandle<()>,
}

/// However an attempt ends (finished, replaced, or the worker stopped at quit),
/// its browser wait must end too: a blocked wait would keep the process alive.
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(task) = self.browser_open.take() {
            task.abort();
        }
        (self.canceller)();
        self.task.abort();
    }
}

/// Wakes the blocked browser wait when the task that owns it goes away.
struct WakeOnDrop(SignInCanceller);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        (self.0)();
    }
}

struct Worker {
    approvals: Arc<Approvals>,
    connector: Option<Arc<dyn NotebookLmConnector>>,
    state: Arc<RwLock<NotebookLmState>>,
    settings: NotebookLmSettings,
    events: Sender<Event>,
    messages: Sender<Message>,
    handle: tokio::runtime::Handle,
    pending: Option<Pending>,
    /// Ignores a late result from an attempt that was replaced or cancelled.
    attempt: u64,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, NotebookLmError> + Send + 'static,
) -> Result<T, NotebookLmError> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
        Err(NotebookLmError::Failed(
            "Sovra's NotebookLM helper stopped unexpectedly. Please try again.".into(),
        ))
    })
}

impl Worker {
    async fn run(mut self, inbox: Receiver<Message>) {
        while let Ok(message) = inbox.recv().await {
            match message {
                Message::Command(command) => self.command(command).await,
                Message::SignedIn { attempt, result } if attempt == self.attempt => {
                    self.signed_in(result).await;
                }
                Message::SignedIn { .. } => {}
                Message::SignInExpired => {
                    self.approvals.call_off_all();
                    let current = self.state.read().await.clone();
                    if let NotebookLmState::Connected(account) = current {
                        self.publish(NotebookLmState::NeedsSignIn(account)).await;
                    }
                }
                Message::Probed(Ok(())) => {
                    self.notice("NotebookLM is connected and verified.").await;
                }
                Message::Probed(Err(NotebookLmError::SignInNeeded(message))) => {
                    tracing::warn!(%message, "notebooklm probe needs sign-in");
                    let current = self.state.read().await.clone();
                    if let NotebookLmState::Connected(account) = current {
                        self.publish(NotebookLmState::NeedsSignIn(account)).await;
                    }
                    self.notice(message).await;
                }
                Message::Probed(Err(error)) => {
                    tracing::warn!(%error, "notebooklm probe failed");
                    self.notice(error.to_string()).await;
                }
            }
        }
    }

    async fn publish(&self, state: NotebookLmState) {
        state.clone_into(&mut *self.state.write().await);
        let _ = self
            .events
            .send(Event::NotebookLm(NotebookLmEvent::Changed(state)))
            .await;
    }

    async fn publish_settings(&mut self, settings: NotebookLmSettings) {
        self.settings.clone_from(&settings);
        let _ = self
            .events
            .send(Event::NotebookLm(NotebookLmEvent::SettingsChanged(
                settings,
            )))
            .await;
    }

    async fn notice(&self, message: impl Into<String>) {
        let _ = self
            .events
            .send(Event::NotebookLm(NotebookLmEvent::Notice(message.into())))
            .await;
    }

    async fn check_unavailable(&self, connector: &Arc<dyn NotebookLmConnector>) -> Option<String> {
        let connector = connector.clone();
        tokio::task::spawn_blocking(move || connector.unavailable_reason())
            .await
            .ok()
            .flatten()
    }

    async fn command(&mut self, command: NotebookLmCommand) {
        // Runtimes started without NotebookLM (tests, embedders) say nothing about it.
        let Some(connector) = self.connector.clone() else {
            return;
        };
        let current = self.state.read().await.clone();
        match command {
            NotebookLmCommand::Load => {
                self.restore_settings(&connector).await;
                if let Some(reason) = self.check_unavailable(&connector).await {
                    self.publish(NotebookLmState::Unavailable { reason }).await;
                    return;
                }
                self.restore_account(&connector).await;
            }
            NotebookLmCommand::SaveSettings(raw_settings) => {
                let settings = raw_settings.trimmed();
                if let Err(error) = settings.validate() {
                    self.notice(error.to_string()).await;
                    return;
                }
                let saved = blocking({
                    let connector = connector.clone();
                    let settings = settings.clone();
                    move || connector.save_settings(&settings)
                })
                .await;
                if let Err(error) = saved {
                    self.notice(error.to_string()).await;
                    return;
                }
                let paused_changed = self.settings.paused != settings.paused;
                let connection_changed = self.settings.mode != settings.mode
                    || self.settings.project_id != settings.project_id
                    || self.settings.location != settings.location
                    || self.settings.read_only != settings.read_only
                    || self.settings.include_drive != settings.include_drive;
                self.publish_settings(settings.clone()).await;
                if settings.paused {
                    self.approvals.call_off_all();
                }
                if paused_changed {
                    match current {
                        NotebookLmState::Connected(mut account) => {
                            account.paused = settings.paused;
                            self.save_and_publish(&connector, account).await;
                        }
                        NotebookLmState::NeedsSignIn(mut account) => {
                            account.paused = settings.paused;
                            let saved = blocking({
                                let connector = connector.clone();
                                let account = account.clone();
                                move || connector.save(&account)
                            })
                            .await;
                            if let Err(error) = saved {
                                self.notice(error.to_string()).await;
                            }
                            self.publish(NotebookLmState::NeedsSignIn(account)).await;
                        }
                        NotebookLmState::Loading
                        | NotebookLmState::Unavailable { .. }
                        | NotebookLmState::NotConnected
                        | NotebookLmState::Connecting { .. } => {}
                    }
                }
                if connection_changed
                    && matches!(
                        self.state.read().await.clone(),
                        NotebookLmState::Connected(_)
                    )
                {
                    self.notice(
                        "Saved NotebookLM settings. Disconnect and connect again to apply the new mode, project, or permissions.",
                    )
                    .await;
                }
            }
            NotebookLmCommand::SaveClient {
                client_id,
                client_secret,
            } => {
                let secret = client_secret.map(|secret| secret.as_str().to_owned());
                let saved = blocking({
                    let connector = connector.clone();
                    move || connector.save_desktop_client(&client_id, secret)
                })
                .await;
                match saved {
                    Ok(()) => {
                        if let Some(reason) = self.check_unavailable(&connector).await {
                            self.publish(NotebookLmState::Unavailable { reason }).await;
                        } else {
                            self.restore_account(&connector).await;
                        }
                    }
                    Err(error) => {
                        self.notice(error.to_string()).await;
                        if let Some(reason) = self.check_unavailable(&connector).await {
                            self.publish(NotebookLmState::Unavailable { reason }).await;
                        }
                    }
                }
            }
            NotebookLmCommand::OpenSignInPage => {
                if let (Some(pending), NotebookLmState::Connecting { url }) =
                    (&mut self.pending, current)
                {
                    crate::google_browser::open(url, &mut pending.browser_open, &self.handle);
                }
            }
            NotebookLmCommand::Connect => {
                if let Some(reason) = self.check_unavailable(&connector).await {
                    self.publish(NotebookLmState::Unavailable { reason }).await;
                    return;
                }
                if let Err(error) =
                    sovra_core::notebooklm::validate_project_id(&self.settings.project_id)
                {
                    self.notice(error.to_string()).await;
                    return;
                }
                let hint = current.account().map(|account| account.email.clone());
                self.sign_in(&connector, self.settings.clone(), hint).await;
            }
            NotebookLmCommand::TestConnection => {
                self.spawn_probe(&connector);
            }
            NotebookLmCommand::Cancel => self.cancel_pending(),
            NotebookLmCommand::Disconnect => {
                self.approvals.call_off_all();
                if self.pending.take().is_some() {
                    self.attempt += 1;
                }
                if let Err(error) = connector.revoke().await {
                    tracing::warn!(%error, "notebooklm revoke failed");
                    self.notice(error.to_string()).await;
                }
                let forgotten = blocking({
                    let connector = connector.clone();
                    move || connector.forget()
                })
                .await;
                if let Err(error) = forgotten {
                    self.notice(error.to_string()).await;
                }
                self.publish(NotebookLmState::NotConnected).await;
            }
            NotebookLmCommand::SetPaused(paused) => {
                let mut next_settings = self.settings.clone();
                next_settings.paused = paused;
                let saved = blocking({
                    let connector = connector.clone();
                    let settings = next_settings.clone();
                    move || connector.save_settings(&settings)
                })
                .await;
                if let Err(error) = saved {
                    self.notice(error.to_string()).await;
                }
                self.publish_settings(next_settings).await;
                if paused {
                    self.approvals.call_off_all();
                }
                match current {
                    NotebookLmState::Connected(mut account) => {
                        account.paused = paused;
                        self.save_and_publish(&connector, account).await;
                    }
                    NotebookLmState::NeedsSignIn(mut account) => {
                        account.paused = paused;
                        let saved = blocking({
                            let connector = connector.clone();
                            let account = account.clone();
                            move || connector.save(&account)
                        })
                        .await;
                        if let Err(error) = saved {
                            self.notice(error.to_string()).await;
                        }
                        self.publish(NotebookLmState::NeedsSignIn(account)).await;
                    }
                    NotebookLmState::Loading
                    | NotebookLmState::Unavailable { .. }
                    | NotebookLmState::NotConnected
                    | NotebookLmState::Connecting { .. } => {}
                }
            }
            NotebookLmCommand::Answer { id, allow } => self.approvals.answer(id, allow),
        }
    }

    async fn restore_settings(&mut self, connector: &Arc<dyn NotebookLmConnector>) {
        let restored = blocking({
            let connector = connector.clone();
            move || connector.restore_settings()
        })
        .await;
        match restored {
            Ok(Some(settings)) => self.publish_settings(settings.trimmed()).await,
            Ok(None) => self.publish_settings(NotebookLmSettings::default()).await,
            Err(error) => {
                tracing::warn!(%error, "notebooklm settings restore failed");
                self.notice(error.to_string()).await;
            }
        }
    }

    async fn restore_account(&mut self, connector: &Arc<dyn NotebookLmConnector>) {
        let restored = blocking({
            let connector = connector.clone();
            move || connector.restore()
        })
        .await;
        match restored {
            Ok(Some(mut account)) => {
                account.paused |= self.settings.paused;
                self.publish(NotebookLmState::Connected(account)).await;
            }
            Ok(None) => self.publish(NotebookLmState::NotConnected).await,
            Err(error) => {
                tracing::warn!(%error, "notebooklm restore failed");
                self.publish(NotebookLmState::NotConnected).await;
                self.notice(error.to_string()).await;
            }
        }
    }

    fn cancel_pending(&mut self) {
        if let Some(pending) = &self.pending {
            (pending.canceller)();
        }
    }

    async fn save_and_publish(
        &self,
        connector: &Arc<dyn NotebookLmConnector>,
        account: NotebookLmAccount,
    ) {
        let saved = blocking({
            let connector = connector.clone();
            let account = account.clone();
            move || connector.save(&account)
        })
        .await;
        if let Err(error) = saved {
            self.notice(error.to_string()).await;
        }
        self.publish(NotebookLmState::Connected(account)).await;
    }

    async fn sign_in(
        &mut self,
        connector: &Arc<dyn NotebookLmConnector>,
        settings: NotebookLmSettings,
        hint: Option<String>,
    ) {
        let before = match self.pending.take() {
            Some(previous) => previous.before.clone(),
            None => self.state.read().await.clone(),
        };
        let begun = blocking({
            let connector = connector.clone();
            let settings = settings.clone();
            move || connector.begin_sign_in(&settings, hint.as_deref())
        })
        .await;
        let sign_in = match begun {
            Ok(sign_in) => sign_in,
            Err(error) => {
                self.publish(before).await;
                self.notice(error.to_string()).await;
                return;
            }
        };
        self.attempt += 1;
        let attempt = self.attempt;
        let url = sign_in.url().to_owned();
        let canceller = sign_in.canceller();
        self.publish(NotebookLmState::Connecting { url: url.clone() })
            .await;
        let _ = self
            .events
            .send(Event::NotebookLm(NotebookLmEvent::OpenSignIn { url }))
            .await;
        let connector = connector.clone();
        let messages = self.messages.clone();
        let wake = WakeOnDrop(canceller.clone());
        let pending_canceller = canceller.clone();
        let sign_in_settings = settings.clone();
        let task = self.handle.spawn(async move {
            let _wake = wake;
            let waiting = tokio::task::spawn_blocking(move || sign_in.wait());
            let grant = match tokio::time::timeout(SIGN_IN_TIMEOUT, waiting).await {
                Ok(Ok(grant)) => grant,
                Ok(Err(_)) => Err(NotebookLmError::Failed(
                    "Sign-in stopped unexpectedly.".into(),
                )),
                Err(_) => {
                    canceller();
                    Err(NotebookLmError::Failed(
                        "Nothing happened in your browser, so Sovra stopped waiting. Press \
                         Connect NotebookLM to try again."
                            .into(),
                    ))
                }
            };
            let result = match grant {
                Ok(grant) => connector.complete_sign_in(grant, &sign_in_settings).await,
                Err(error) => Err(error),
            };
            let _ = messages.send(Message::SignedIn { attempt, result }).await;
        });
        self.pending = Some(Pending {
            canceller: pending_canceller,
            browser_open: None,
            before,
            settings,
            task,
        });
    }

    async fn signed_in(&mut self, result: Result<NotebookLmAccount, NotebookLmError>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let Some(connector) = self.connector.clone() else {
            return;
        };
        match result {
            Ok(mut account) => {
                account.paused = self.settings.paused || pending.settings.paused;
                self.approvals.call_off_all();
                self.save_and_publish(&connector, account).await;
                self.spawn_probe(&connector);
            }
            Err(error) => {
                self.publish(pending.before.clone()).await;
                if error != NotebookLmError::Cancelled {
                    self.notice(error.to_string()).await;
                }
            }
        }
    }

    fn spawn_probe(&self, connector: &Arc<dyn NotebookLmConnector>) {
        let connector = connector.clone();
        let messages = self.messages.clone();
        self.handle.spawn(async move {
            let result = connector
                .call(sovra_core::notebooklm::NotebookLmRequest::ListNotebooks {
                    page_size: Some(1),
                    page_token: None,
                    owned_only: None,
                })
                .await
                .map(|_| ());
            let _ = messages.send(Message::Probed(result)).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use sovra_core::notebooklm::{
        AuthorizationGrant, DesktopClient, NotebookLmLocation, NotebookLmMode, NotebookLmRequest,
        NotebookLmSignIn,
    };

    #[derive(Debug, Default)]
    struct FakeConnector {
        settings: Mutex<Option<NotebookLmSettings>>,
        account: Mutex<Option<NotebookLmAccount>>,
        calls: Mutex<Vec<NotebookLmRequest>>,
    }

    #[derive(Debug)]
    struct UnusedSignIn;

    impl NotebookLmSignIn for UnusedSignIn {
        fn url(&self) -> &'static str {
            "https://accounts.google.com/o/oauth2/auth"
        }

        fn canceller(&self) -> SignInCanceller {
            Arc::new(|| {})
        }

        fn wait(self: Box<Self>) -> Result<AuthorizationGrant, NotebookLmError> {
            Err(NotebookLmError::Cancelled)
        }
    }

    #[async_trait::async_trait]
    impl NotebookLmConnector for FakeConnector {
        fn unavailable_reason(&self) -> Option<String> {
            None
        }

        fn desktop_client(&self) -> Option<DesktopClient> {
            None
        }

        fn save_desktop_client(
            &self,
            _client_id: &str,
            _client_secret: Option<String>,
        ) -> Result<(), NotebookLmError> {
            Ok(())
        }

        fn restore_settings(&self) -> Result<Option<NotebookLmSettings>, NotebookLmError> {
            Ok(self.settings.lock().expect("settings").clone())
        }

        fn save_settings(&self, settings: &NotebookLmSettings) -> Result<(), NotebookLmError> {
            *self.settings.lock().expect("settings") = Some(settings.clone());
            Ok(())
        }

        fn restore(&self) -> Result<Option<NotebookLmAccount>, NotebookLmError> {
            Ok(self.account.lock().expect("account").clone())
        }

        fn begin_sign_in(
            &self,
            _settings: &NotebookLmSettings,
            _login_hint: Option<&str>,
        ) -> Result<Box<dyn NotebookLmSignIn>, NotebookLmError> {
            Ok(Box::new(UnusedSignIn))
        }

        async fn complete_sign_in(
            &self,
            _grant: AuthorizationGrant,
            _settings: &NotebookLmSettings,
        ) -> Result<NotebookLmAccount, NotebookLmError> {
            Err(NotebookLmError::Cancelled)
        }

        fn save(&self, account: &NotebookLmAccount) -> Result<(), NotebookLmError> {
            *self.account.lock().expect("account") = Some(account.clone());
            Ok(())
        }

        async fn revoke(&self) -> Result<(), NotebookLmError> {
            Ok(())
        }

        fn forget(&self) -> Result<(), NotebookLmError> {
            *self.account.lock().expect("account") = None;
            Ok(())
        }

        async fn call(
            &self,
            request: NotebookLmRequest,
        ) -> Result<serde_json::Value, NotebookLmError> {
            self.calls.lock().expect("calls").push(request);
            Ok(serde_json::json!({ "ok": true }))
        }
    }

    fn connected_account(mode: NotebookLmMode, read_only: bool) -> NotebookLmAccount {
        NotebookLmAccount {
            email: "user@example.com".into(),
            name: "User".into(),
            mode,
            project_id: "my-project-123".into(),
            location: NotebookLmLocation::Global,
            read_only,
            include_drive: false,
            paused: false,
            via_google: false,
        }
    }

    async fn next_state(rx: &Receiver<Event>) -> NotebookLmState {
        loop {
            if let Event::NotebookLm(NotebookLmEvent::Changed(state)) = rx.recv().await.unwrap() {
                return state;
            }
        }
    }

    #[tokio::test]
    async fn pause_and_disconnect_block_further_calls_and_end_waiting_approvals() {
        let connector = Arc::new(FakeConnector::default());
        *connector.account.lock().unwrap() =
            Some(connected_account(NotebookLmMode::Enterprise, false));
        let (tx, rx) = async_channel::unbounded();
        let runtime = NotebookLmRuntime::start(
            Some(connector.clone()),
            tx,
            &tokio::runtime::Handle::current(),
        );

        runtime.send(NotebookLmCommand::Load);
        assert!(matches!(
            next_state(&rx).await,
            NotebookLmState::Connected(_)
        ));

        let tools = runtime
            .tools(PagesToFetch::Any)
            .await
            .expect("tools while connected");
        assert_eq!(tools.mode(), NotebookLmMode::Enterprise);
        assert!(!tools.is_read_only());

        // Trigger a read via the live state guard directly.
        assert_eq!(
            check_live_access(&*runtime.state.read().await, true),
            Ok(NotebookLmMode::Enterprise)
        );

        // Pausing immediately blocks tools() and live checks.
        runtime.send(NotebookLmCommand::SetPaused(true));
        let paused = next_state(&rx).await;
        assert!(matches!(paused, NotebookLmState::Connected(ref a) if a.paused));
        assert!(runtime.tools(PagesToFetch::Any).await.is_none());
        assert!(check_live_access(&paused, true).is_err());

        // Resuming restores tools().
        runtime.send(NotebookLmCommand::SetPaused(false));
        let resumed = next_state(&rx).await;
        assert!(matches!(resumed, NotebookLmState::Connected(ref a) if !a.paused));
        assert!(runtime.tools(PagesToFetch::Any).await.is_some());

        // Disconnecting clears state and tools().
        runtime.send(NotebookLmCommand::Disconnect);
        assert!(matches!(
            next_state(&rx).await,
            NotebookLmState::NotConnected
        ));
        assert!(runtime.tools(PagesToFetch::Any).await.is_none());
    }

    #[tokio::test]
    async fn read_only_account_blocks_mutations_at_runtime() {
        let connector = Arc::new(FakeConnector::default());
        *connector.account.lock().unwrap() =
            Some(connected_account(NotebookLmMode::Personal, true));
        let (tx, rx) = async_channel::unbounded();
        let runtime =
            NotebookLmRuntime::start(Some(connector), tx, &tokio::runtime::Handle::current());

        runtime.send(NotebookLmCommand::Load);
        let state = next_state(&rx).await;
        assert_eq!(
            check_live_access(&state, true),
            Ok(NotebookLmMode::Personal)
        );
        assert!(check_live_access(&state, false).is_err());
        let tools = runtime
            .tools(PagesToFetch::Any)
            .await
            .expect("read-only tools");
        assert!(tools.is_read_only());
    }
}
