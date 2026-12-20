//! The GitHub connection's lifecycle: restore, sign-in on GitHub's page or with a
//! pasted key, signing out, and the guarded calls agent tools make.
//!
//! One task owns the state and is the only writer; sign-in results, tool failures
//! and commands all reach it as messages. The device-flow waits run in a task this
//! runtime owns and aborts on Cancel, Disconnect or a new attempt. Keychain work
//! runs on blocking workers.

mod approvals;

use std::sync::Arc;
use std::time::Duration;

use crate::bug_reports::{self, BugReportStorage, Reporter};
use approvals::Approvals;
use sovra_core::bug_reports::{BugReportState, CrashReport};

use async_channel::{Receiver, Sender};
use sovra_adk::GitHubTools;
use sovra_core::Event;
use sovra_core::github::{
    APPROVAL_WAIT_SECS, DevicePoll, GitHubAccount, GitHubCommand, GitHubConnector, GitHubError,
    GitHubEvent, GitHubKey, GitHubState, approval_for, poll_interval_secs,
};
use tokio::sync::RwLock;

/// People sometimes walk away mid sign-in; GitHub's codes last 15 minutes too.
const SIGN_IN_TIMEOUT: Duration = Duration::from_mins(15);

enum Message {
    Command(GitHubCommand),
    SignedIn {
        attempt: u64,
        result: Result<GitHubAccount, GitHubError>,
    },
    /// A tool call found the saved access no longer works.
    SignInExpired,
    BugReportFinished {
        id: u64,
        report: CrashReport,
        result: Result<u64, GitHubError>,
    },
}

pub(crate) struct GitHubRuntime {
    messages: Sender<Message>,
    state: Arc<RwLock<GitHubState>>,
    connector: Option<Arc<dyn GitHubConnector>>,
    approvals: Arc<Approvals>,
    task: tokio::task::JoinHandle<()>,
}

impl GitHubRuntime {
    pub(crate) fn start(
        connector: Option<Arc<dyn GitHubConnector>>,
        reports: Option<BugReportStorage>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (messages, inbox) = async_channel::bounded(32);
        let state = Arc::new(RwLock::new(GitHubState::Loading));
        let approvals = Arc::new(Approvals::new(
            events.clone(),
            Duration::from_secs(APPROVAL_WAIT_SECS),
        ));
        let worker = Worker {
            approvals: approvals.clone(),
            connector: connector.clone(),
            state: state.clone(),
            events,
            messages: messages.clone(),
            handle: handle.clone(),
            pending: None,
            attempt: 0,
            reporter: None,
            report_state: None,
            report_task: None,
            report_id: 0,
        };
        let task = handle.spawn(worker.run(inbox, reports));
        Self {
            messages,
            state,
            connector,
            approvals,
            task,
        }
    }

    pub(crate) fn send(&self, command: GitHubCommand) {
        if self.messages.try_send(Message::Command(command)).is_err() {
            tracing::warn!("github command dropped: too many pending");
        }
    }

    /// Tools for this turn, while GitHub is connected.
    pub(crate) async fn tools(&self) -> Option<GitHubTools> {
        let connector = self.connector.clone()?;
        if !matches!(&*self.state.read().await, GitHubState::Connected(_)) {
            return None;
        }
        let state = self.state.clone();
        let messages = self.messages.clone();
        let approvals = self.approvals.clone();
        Some(GitHubTools::from_fn(move |request| {
            let connector = connector.clone();
            let state = state.clone();
            let messages = messages.clone();
            let approvals = approvals.clone();
            async move {
                const GONE: &str = "GitHub isn't connected any more, so Sovra can't use it.";
                // Checked again per call: the person may disconnect mid-reply.
                if !matches!(&*state.read().await, GitHubState::Connected(_)) {
                    return Err(GONE.to_owned());
                }
                // A change that matters waits for the person's own click; the model's
                // word is never enough, whatever an issue or file told it.
                if let Some(card) = approval_for(approvals.next_id(), &request) {
                    let outcome = approvals.ask(card).await;
                    tracing::info!(?outcome, "github change answered");
                    if let Some(refusal) = outcome.refusal() {
                        return Err(refusal.to_owned());
                    }
                    if !matches!(&*state.read().await, GitHubState::Connected(_)) {
                        return Err(GONE.to_owned());
                    }
                }
                let changes = request.changes_things();
                match connector.call(request).await {
                    Ok(result) => {
                        tracing::info!(changes, "github tool call");
                        Ok(result)
                    }
                    Err(GitHubError::SignInNeeded(message)) => {
                        let _ = messages.send(Message::SignInExpired).await;
                        Err(message)
                    }
                    Err(GitHubError::Failed(message)) => Err(message),
                }
            }
        }))
    }
}

impl Drop for GitHubRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Pending {
    task: tokio::task::JoinHandle<()>,
    /// What to go back to if this attempt does not finish.
    before: GitHubState,
}

/// The wait ends with its attempt, including when the worker is stopped at quit;
/// a wait left running would hold up closing the app.
impl Drop for Pending {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct PendingReport(tokio::task::JoinHandle<()>);

impl Drop for PendingReport {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Worker {
    approvals: Arc<Approvals>,
    connector: Option<Arc<dyn GitHubConnector>>,
    state: Arc<RwLock<GitHubState>>,
    events: Sender<Event>,
    messages: Sender<Message>,
    handle: tokio::runtime::Handle,
    pending: Option<Pending>,
    /// Ignores a late result from an attempt that was replaced or cancelled.
    attempt: u64,
    reporter: Option<Reporter>,
    report_state: Option<BugReportState>,
    report_task: Option<PendingReport>,
    report_id: u64,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, GitHubError> + Send + 'static,
) -> Result<T, GitHubError> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
        Err(GitHubError::Failed(
            "Sovra's GitHub helper stopped unexpectedly. Please try again.".into(),
        ))
    })
}

/// Asks GitHub every few seconds until the person finishes on its page.
async fn wait_for_device(
    connector: Arc<dyn GitHubConnector>,
    device: sovra_core::github::DeviceCode,
) -> Result<GitHubAccount, GitHubError> {
    let mut slowed = 0;
    loop {
        let wait = poll_interval_secs(device.interval_secs, slowed);
        tokio::time::sleep(Duration::from_secs(wait)).await;
        match connector.poll_device_sign_in(&device).await? {
            DevicePoll::Waiting => {}
            DevicePoll::SlowDown => slowed += 1,
            DevicePoll::Done(account) => return Ok(account),
        }
    }
}

impl Worker {
    async fn run(mut self, inbox: Receiver<Message>, reports: Option<BugReportStorage>) {
        if let Some(storage) = reports {
            self.reporter = Some(Reporter::load(storage).await);
        }
        let mut check = tokio::time::interval(Duration::from_mins(1));
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let message = tokio::select! {
                biased;
                message = inbox.recv() => {
                    let Ok(message) = message else { break };
                    message
                }
                _ = check.tick(), if self.reporter.is_some() => {
                    self.check_bug_reports(None).await;
                    continue;
                }
            };
            match message {
                Message::Command(command) => self.command(command).await,
                Message::SignedIn { attempt, result } if attempt == self.attempt => {
                    self.signed_in(result).await;
                }
                Message::SignedIn { .. } => {}
                Message::BugReportFinished { id, report, result } => {
                    if self.report_task.is_some() && id == self.report_id {
                        self.report_task = None;
                        if matches!(result, Err(GitHubError::SignInNeeded(_))) {
                            let _ = self.messages.try_send(Message::SignInExpired);
                        }
                        if let Some(reporter) = &mut self.reporter {
                            reporter.finished(report, result).await;
                        }
                    }
                }
                Message::SignInExpired => {
                    self.report_task = None;
                    self.approvals.call_off_all();
                    let current = self.state.read().await.clone();
                    if let GitHubState::Connected(account) = current {
                        self.publish(GitHubState::NeedsSignIn(account)).await;
                    }
                }
            }
            self.check_bug_reports(None).await;
        }
        if let Some(pending) = self.pending.take() {
            pending.task.abort();
        }
    }

    async fn check_bug_reports(&mut self, requested: Option<&CrashReport>) {
        let Some(reporter) = &mut self.reporter else {
            return;
        };
        let login = match &*self.state.read().await {
            GitHubState::Connected(account) => Some(account.login.clone()),
            _ => None,
        };
        reporter
            .refresh(login.as_deref(), self.report_task.is_some())
            .await;
        if self.report_task.is_none()
            && login.is_some()
            && let Some(connector) = self.connector.clone()
            && let Some(report) = reporter.next(requested).await
        {
            self.report_id = self.report_id.wrapping_add(1);
            let id = self.report_id;
            let messages = self.messages.clone();
            let task = self.handle.spawn(async move {
                let result = bug_reports::deliver(connector.as_ref(), &report).await;
                let _ = messages
                    .send(Message::BugReportFinished { id, report, result })
                    .await;
            });
            self.report_task = Some(PendingReport(task));
        }
        let view = reporter
            .refresh(login.as_deref(), self.report_task.is_some())
            .await;
        if self.report_state.as_ref() != Some(&view) {
            self.report_state = Some(view.clone());
            let _ = self
                .events
                .send(Event::GitHub(GitHubEvent::BugReports(view)))
                .await;
        }
    }

    async fn publish(&self, state: GitHubState) {
        state.clone_into(&mut *self.state.write().await);
        let device_sign_in = self
            .connector
            .as_ref()
            .is_some_and(|connector| connector.device_sign_in());
        let _ = self
            .events
            .send(Event::GitHub(GitHubEvent::Changed {
                state,
                device_sign_in,
            }))
            .await;
    }

    async fn notice(&self, message: impl Into<String>) {
        let _ = self
            .events
            .send(Event::GitHub(GitHubEvent::Notice(message.into())))
            .await;
    }

    async fn command(&mut self, command: GitHubCommand) {
        // Runtimes started without GitHub (tests, embedders) say nothing about it.
        let Some(connector) = self.connector.clone() else {
            return;
        };
        match command {
            GitHubCommand::Load => {
                let restored = blocking({
                    let connector = connector.clone();
                    move || connector.restore()
                })
                .await;
                match restored {
                    Ok(Some(account)) => self.publish(GitHubState::Connected(account)).await,
                    Ok(None) => self.publish(GitHubState::NotConnected).await,
                    Err(error) => {
                        tracing::warn!(%error, "github restore failed");
                        self.publish(GitHubState::NotConnected).await;
                        self.notice(error.to_string()).await;
                    }
                }
            }
            GitHubCommand::Connect => {
                self.report_task = None;
                self.connect_on_github(&connector).await;
            }
            GitHubCommand::UseKey(key) => {
                self.report_task = None;
                self.use_key(&connector, key).await;
            }
            GitHubCommand::SetAutomaticBugReports(enabled) => {
                let account = match &*self.state.read().await {
                    GitHubState::Connected(account) => Some(account.login.clone()),
                    _ => None,
                };
                if let Some(reporter) = &mut self.reporter {
                    if enabled {
                        if account.is_some() {
                            reporter.set_consent(account).await;
                        }
                    } else {
                        self.report_task = None;
                        reporter.set_consent(None).await;
                    }
                }
            }
            GitHubCommand::PostBugReport(report) => self.check_bug_reports(Some(&report)).await,
            GitHubCommand::DiscardBugReport => {
                self.report_task = None;
                if let Some(reporter) = &mut self.reporter {
                    reporter.discard().await;
                }
            }
            GitHubCommand::Cancel => {
                if let Some(pending) = self.pending.take() {
                    pending.task.abort();
                    self.attempt += 1;
                    self.publish(pending.before.clone()).await;
                }
            }
            GitHubCommand::Answer { id, allow } => self.approvals.answer(id, allow),
            GitHubCommand::Disconnect => {
                self.report_task = None;
                if let Some(reporter) = &mut self.reporter {
                    reporter.set_consent(None).await;
                }
                self.approvals.call_off_all();
                if let Some(pending) = self.pending.take() {
                    pending.task.abort();
                    self.attempt += 1;
                }
                let forgotten = blocking({
                    let connector = connector.clone();
                    move || connector.forget()
                })
                .await;
                if let Err(error) = forgotten {
                    self.notice(error.to_string()).await;
                }
                self.publish(GitHubState::NotConnected).await;
            }
        }
    }

    /// Replaces any attempt in progress, keeping what it would go back to.
    async fn begin_attempt(&mut self) -> (u64, GitHubState) {
        let before = match self.pending.take() {
            Some(previous) => previous.before.clone(),
            None => self.state.read().await.clone(),
        };
        self.attempt += 1;
        (self.attempt, before)
    }

    async fn connect_on_github(&mut self, connector: &Arc<dyn GitHubConnector>) {
        let (attempt, before) = self.begin_attempt().await;
        let device = match connector.start_device_sign_in().await {
            Ok(device) => device,
            Err(error) => {
                self.publish(before).await;
                self.notice(error.to_string()).await;
                return;
            }
        };
        let url = device.verification_uri.clone();
        let code = device.user_code.clone();
        self.publish(GitHubState::Connecting {
            code: code.clone(),
            url: url.clone(),
        })
        .await;
        let _ = self
            .events
            .send(Event::GitHub(GitHubEvent::OpenSignIn { url, code }))
            .await;
        let connector = connector.clone();
        let messages = self.messages.clone();
        let lifetime = SIGN_IN_TIMEOUT.min(Duration::from_secs(device.expires_in_secs.max(60)));
        let task = self.handle.spawn(async move {
            let result = tokio::time::timeout(lifetime, wait_for_device(connector, device))
                .await
                .unwrap_or_else(|_| {
                    Err(GitHubError::Failed(
                        "Nothing happened on GitHub's page, so Sovra stopped waiting. Press \
                         Connect GitHub to try again."
                            .into(),
                    ))
                });
            let _ = messages.send(Message::SignedIn { attempt, result }).await;
        });
        self.pending = Some(Pending { task, before });
    }

    async fn use_key(&mut self, connector: &Arc<dyn GitHubConnector>, key: GitHubKey) {
        let (attempt, before) = self.begin_attempt().await;
        self.publish(GitHubState::CheckingKey).await;
        let connector = connector.clone();
        let messages = self.messages.clone();
        let task = self.handle.spawn(async move {
            let result = connector.check_key(&key).await;
            let _ = messages.send(Message::SignedIn { attempt, result }).await;
        });
        self.pending = Some(Pending { task, before });
    }

    async fn signed_in(&mut self, result: Result<GitHubAccount, GitHubError>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let Some(connector) = self.connector.clone() else {
            return;
        };
        match result {
            Ok(account) => {
                let saved = blocking({
                    let connector = connector.clone();
                    let account = account.clone();
                    move || connector.save(&account)
                })
                .await;
                // Publish first so the "connected" notice is not replaced by a save warning.
                self.publish(GitHubState::Connected(account)).await;
                if let Err(error) = saved {
                    self.notice(error.to_string()).await;
                }
            }
            Err(error) => {
                self.publish(pending.before.clone()).await;
                self.notice(error.to_string()).await;
            }
        }
    }
}
