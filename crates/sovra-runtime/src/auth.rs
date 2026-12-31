//! Sign-in runtime: owns the account records, verifies passwords off the
//! executor, runs the RFC 8252 loopback listener for Google Sign-In, and
//! persists everything through the memory store. One task owns all state.
//!
//! Secrets policy: password hashes (PHC strings) live in the memory store;
//! the Google refresh token goes to the providers' credential store — the OS
//! keychain, or dev files only under the approved `SOVRA_DEV=1` debug
//! exception. Tokens, codes and passwords never appear in events or logs.

use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use sovra_core::auth::{
    AuthAccount, AuthCommand, AuthEvent, AuthField, AuthProvider, AuthRecords, AuthSession,
    GUEST_ACCOUNT_ID, OauthCallback, Signup, callback_page, normalize_email, parse_oauth_redirect,
    password_strength, signup_choice,
};
use sovra_core::google::GoogleConnector;
use sovra_core::server::ServerCommand;
use sovra_core::vault::AuthThrottle;
use sovra_core::{Event, MemoryStore};
use sovra_providers::{GoogleAuthFlow, GoogleIdentity, GoogleOAuthConfig, ModelRepository};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

/// How long the loopback listener waits for the person to finish in the browser.
const GOOGLE_FLOW_TIMEOUT: Duration = Duration::from_secs(300);
/// Budget for one loopback request; a real redirect is a few hundred bytes.
const MAX_REQUEST_BYTES: usize = 8 * 1024;
/// Credential-store id for the Google refresh token. It sits beside the model
/// keys, so the release-keychain and `SOVRA_DEV` dev-file rules apply as-is.
const REFRESH_TOKEN_ID: &str = "google-signin-refresh-token";

enum Input {
    PluginPath(Option<std::path::PathBuf>),
    AdvancedProgress {
        attempt: u64,
        progress: sovra_core::advanced_signin::SignInProgress,
    },
    AdvancedOutcome {
        attempt: u64,
        setup: sovra_core::advanced_signin::SignInSetup,
        outcome: Result<crate::advanced_signin::Outcome, String>,
    },
    /// The memory store, once the runtime has opened it.
    Store(Option<Arc<dyn MemoryStore>>),
    /// Re-reads accounts and session after the local encryption vault unlocks.
    Reload,
    Command(AuthCommand),
    Decision(sovra_core::decisions::DecisionCommand),
    Record(sovra_core::records::RecordCommand),
    /// What the Google browser hand-off produced.
    GoogleOutcome {
        /// Which browser hand-off this answers; an older one is ignored.
        attempt: u64,
        outcome: Box<Result<GoogleIdentity, String>>,
    },
}

const RECORDS_UNREADABLE: &str =
    "Your saved sign-in details could not be opened, so nothing was changed. Try again.";

/// Handle the runtime loop uses to hand work to the auth task.
pub(crate) struct AuthRuntime {
    server: crate::server::ServerRuntime,
    inbox: Sender<Input>,
    task: tokio::task::JoinHandle<()>,
}

impl AuthRuntime {
    #[cfg(test)]
    pub(crate) fn start(
        google: Option<GoogleOAuthConfig>,
        connector: Option<Arc<dyn GoogleConnector>>,
        repository: Option<ModelRepository>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        Self::start_with_gate(google, connector, repository, events, handle, None)
    }

    pub(crate) fn start_with_gate(
        google: Option<GoogleOAuthConfig>,
        connector: Option<Arc<dyn GoogleConnector>>,
        repository: Option<ModelRepository>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
        access_gate: Option<crate::vault::WorkspaceAccessGate>,
    ) -> Self {
        let server =
            crate::server::ServerRuntime::start(repository.clone(), events.clone(), handle);
        let server_handle = server.sender();
        let (inbox, rx) = async_channel::unbounded();
        let actor = Actor {
            handle: handle.clone(),
            server: server_handle,
            access_gate,
            plugin_path: None,
            active_setup: None,
            advanced_cancel: None,
            advanced_verification: None,
            advanced_tasks: Vec::new(),
            companion_lock: Arc::new(tokio::sync::Mutex::new(())),
            store: None,
            google,
            connector,
            repository,
            events,
            records: AuthRecords::default(),
            throttle: AuthThrottle::default(),
            pending_load: false,
            session_selected: false,
            loaded: true,
            browser_wait: None,
            browser_page: None,
            browser_open: None,
            attempt: 0,
            inbox: inbox.clone(),
        };
        let task = handle.spawn(actor.run(rx));
        Self {
            server,
            inbox,
            task,
        }
    }

    pub(crate) fn configure_plugin(&self, path: Option<std::path::PathBuf>) {
        let _ = self.inbox.try_send(Input::PluginPath(path));
    }

    /// The runtime opens its store after the event plumbing exists.
    pub(crate) fn attach_store(&self, store: Option<Arc<dyn MemoryStore>>) {
        let _ = self.inbox.try_send(Input::Store(store));
    }

    pub(crate) fn reloader(&self) -> Arc<dyn Fn() + Send + Sync> {
        let inbox = self.inbox.clone();
        Arc::new(move || {
            let _ = inbox.try_send(Input::Reload);
        })
    }

    pub(crate) fn handle(&self, command: AuthCommand) {
        if let AuthCommand::Server(command) = command {
            self.server.handle(command);
        } else {
            let _ = self.inbox.try_send(Input::Command(command));
        }
    }

    /// Serialize decisions with sign-in/out so a queued action cannot borrow another session.
    pub(crate) fn decisions(&self, command: sovra_core::decisions::DecisionCommand) {
        let _ = self.inbox.try_send(Input::Decision(command));
    }

    /// The other company records queue here too: the wall around a piece of work
    /// reads whoever is signed in when the command is reached, not when it was sent.
    pub(crate) fn company_records(&self, command: sovra_core::records::RecordCommand) {
        let _ = self.inbox.try_send(Input::Record(command));
    }

    pub(crate) async fn stop(&mut self) {
        self.server.stop().await;
        self.inbox.close();
        let _ = (&mut self.task).await;
    }
}

impl Drop for AuthRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Actor {
    server: crate::server::ServerHandle,
    access_gate: Option<crate::vault::WorkspaceAccessGate>,
    plugin_path: Option<std::path::PathBuf>,
    active_setup: Option<sovra_core::advanced_signin::SignInSetup>,
    advanced_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    advanced_verification: Option<Sender<String>>,
    advanced_tasks: Vec<tokio::task::JoinHandle<()>>,
    companion_lock: Arc<tokio::sync::Mutex<()>>,
    handle: tokio::runtime::Handle,
    store: Option<Arc<dyn MemoryStore>>,
    google: Option<GoogleOAuthConfig>,
    /// Connections' Google adapter. When present, it decides the client id.
    connector: Option<Arc<dyn GoogleConnector>>,
    repository: Option<ModelRepository>,
    events: Sender<Event>,
    records: AuthRecords,
    throttle: AuthThrottle,
    /// A `Load` arrived before the store did; answer once records exist.
    pending_load: bool,
    /// A storage retry may recover accounts, but must not undo a local identity choice.
    session_selected: bool,
    /// The saved records are in `records` (or there is no store). While false,
    /// nothing is saved: an unread list of accounts is not an empty one.
    loaded: bool,
    browser_page: Option<String>,
    browser_open: Option<tokio::task::JoinHandle<()>>,
    /// Counts browser hand-offs, so a late answer from a cancelled or replaced
    /// one cannot sign anyone in.
    attempt: u64,
    /// The task awaiting the loopback redirect; aborted on cancel/retry.
    browser_wait: Option<tokio::task::JoinHandle<()>>,
    inbox: Sender<Input>,
}

impl Drop for Actor {
    fn drop(&mut self) {
        self.stop_browser_wait();
        for task in &self.advanced_tasks {
            task.abort();
        }
    }
}

impl Actor {
    async fn run(mut self, rx: Receiver<Input>) {
        while let Ok(input) = rx.recv().await {
            match input {
                Input::PluginPath(path) => {
                    self.plugin_path = path;
                    self.load_advanced_setup();
                }
                Input::AdvancedProgress { attempt, progress } if attempt == self.attempt => {
                    self.emit(AuthEvent::AdvancedSignInProgress(progress)).await;
                }
                Input::AdvancedOutcome {
                    attempt,
                    setup,
                    outcome,
                } if attempt == self.attempt => {
                    self.advanced_cancel = None;
                    self.advanced_outcome(setup, outcome).await;
                }
                Input::Store(store) => {
                    self.store = store;
                    self.load().await;
                    if std::mem::take(&mut self.pending_load) {
                        self.emit_loaded().await;
                    }
                }
                Input::Reload => {
                    self.load().await;
                    self.emit_loaded().await;
                }
                Input::Command(command) => self.command(command).await,
                Input::Decision(command) => {
                    let event = crate::decisions::run(
                        command,
                        self.records.session.as_ref(),
                        self.store.as_deref(),
                    )
                    .await;
                    let _ = self.events.send(Event::Decisions(event)).await;
                }
                Input::Record(command) => {
                    let event = crate::records::run(
                        command,
                        self.records.session.as_ref(),
                        &self.records.accounts,
                        self.store.as_deref(),
                    )
                    .await;
                    let _ = self.events.send(Event::Records(event)).await;
                }
                Input::GoogleOutcome { attempt, outcome } if attempt == self.attempt => {
                    self.google_outcome(*outcome).await;
                }
                Input::AdvancedProgress { .. }
                | Input::AdvancedOutcome { .. }
                | Input::GoogleOutcome { .. } => {}
            }
        }
        self.stop_browser_wait();
        for task in self.advanced_tasks.drain(..) {
            let _ = task.await;
        }
    }

    async fn load(&mut self) {
        let Some(store) = &self.store else {
            self.loaded = true;
            // Nobody has an account where none can be kept.
            self.sync_access_gate();
            return;
        };
        match store.load_auth().await {
            Ok(saved) => {
                let current_session = self.records.session.take();
                self.records = saved.unwrap_or_default();
                // Public metadata is not proof that a server session is still valid.
                // Revalidation through the plugin is required before restoring it.
                if self
                    .records
                    .session
                    .as_ref()
                    .is_some_and(|session| session.provider == AuthProvider::Federated)
                {
                    self.records.session = None;
                }
                if self.session_selected {
                    self.records.session = current_session;
                }
                self.loaded = true;
                self.sync_access_gate();
            }
            Err(error) => {
                tracing::warn!(%error, "saved sign-in records unreadable");
                self.loaded = false;
            }
        }
    }

    fn sync_access_gate(&self) {
        let Some(gate) = &self.access_gate else {
            return;
        };
        let signed_out = self.records.session.is_none()
            && (!self.records.accounts.is_empty() || self.session_selected);
        gate.set_auth_signed_out(signed_out);
    }

    fn sign_out_server_if_switched(
        &self,
        previous_session: Option<&AuthSession>,
        next_account_id: &str,
    ) {
        if previous_session.is_some_and(|prev| prev.account_id != next_account_id) {
            self.server.handle(ServerCommand::SignOut);
        }
    }

    /// Tries the read again after a failure. Returns whether the saved
    /// accounts are known, so the caller may change and save them.
    async fn ensure_loaded(&mut self) -> bool {
        if !self.loaded {
            self.load().await;
        }
        self.loaded
    }

    async fn command(&mut self, command: AuthCommand) {
        let known = self.ensure_loaded().await;
        // These read or add to the saved accounts. Acting on an unread list
        // would turn people away or save a new list over the real one.
        let needs_accounts = match &command {
            AuthCommand::CreateAccount { .. }
            | AuthCommand::SignIn { .. }
            | AuthCommand::ContinueLocalProfile { .. }
            | AuthCommand::StartGoogleSignIn
            | AuthCommand::StartAdvancedSignIn(_)
            | AuthCommand::RestoreAdvancedSignIn(_)
            | AuthCommand::StartProjectSignIn { .. }
            | AuthCommand::ChangePassword { .. }
            | AuthCommand::SetPassword { .. }
            | AuthCommand::RenameAccount { .. }
            | AuthCommand::DeleteAccount { .. } => true,
            AuthCommand::ForgetAdvancedSignIn(_)
            | AuthCommand::VerifyAdvancedSignIn { .. }
            | AuthCommand::RecoverAdvancedSignIn { .. }
            | AuthCommand::CancelAdvancedSignIn
            | AuthCommand::Server(_)
            | AuthCommand::Load
            | AuthCommand::ContinueAsGuest
            | AuthCommand::OpenGoogleSignInPage
            | AuthCommand::CancelGoogleSignIn
            | AuthCommand::SignOut => false,
        };
        if needs_accounts && !known {
            return self
                .fail(AuthField::General, RECORDS_UNREADABLE.into())
                .await;
        }
        match command {
            AuthCommand::StartAdvancedSignIn(setup) => {
                self.start_advanced(setup, crate::advanced_signin::Operation::Login, None)
                    .await;
            }
            AuthCommand::ForgetAdvancedSignIn(setup) => {
                if self.active_setup.as_ref() == Some(&setup) {
                    let prev_setup = self.active_setup.take();
                    let prev_session = self.records.session.take();
                    let prev_selected = self.session_selected;
                    self.session_selected = true;
                    if !self.save().await {
                        self.active_setup = prev_setup;
                        self.records.session = prev_session;
                        self.session_selected = prev_selected;
                        self.loaded = false;
                        self.fail(
                            AuthField::General,
                            "Your saved sign-in could not be cleared on this computer. Try again."
                                .into(),
                        )
                        .await;
                        return;
                    }
                    self.server.handle(ServerCommand::SignOut);
                    self.sync_access_gate();
                }
                let _ = self.remove_advanced_credentials(setup, true).await;
            }
            AuthCommand::RestoreAdvancedSignIn(setup) => {
                self.start_advanced(setup, crate::advanced_signin::Operation::Status, None)
                    .await;
            }
            AuthCommand::StartProjectSignIn { setup, credentials } => {
                self.start_advanced(
                    setup,
                    crate::advanced_signin::Operation::Login,
                    Some(credentials),
                )
                .await;
            }
            AuthCommand::RecoverAdvancedSignIn { setup, email } => {
                self.start_advanced(
                    setup,
                    crate::advanced_signin::Operation::Recover,
                    Some(sovra_core::advanced_signin::SignInCredentials {
                        email,
                        password: String::new(),
                    }),
                )
                .await;
            }
            AuthCommand::VerifyAdvancedSignIn { code } => {
                if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                    self.fail(
                        AuthField::General,
                        "Enter the six-digit code from your authenticator app.".into(),
                    )
                    .await;
                } else if let Some(sender) = self.advanced_verification.take() {
                    let _ = sender.try_send(code);
                }
            }
            AuthCommand::CancelAdvancedSignIn => {
                self.stop_browser_wait();
                if let Some(session) = self.records.session.clone() {
                    self.emit(AuthEvent::SignedIn {
                        session,
                        new_account: false,
                    })
                    .await;
                } else {
                    self.emit(AuthEvent::SignedOut).await;
                }
            }
            AuthCommand::Server(_) => {}
            AuthCommand::Load => {
                if self.store.is_none() {
                    self.pending_load = true;
                }
                self.emit_loaded().await;
            }
            AuthCommand::CreateAccount {
                email,
                password,
                full_name,
            } => self.create_account(email, &password, full_name).await,
            AuthCommand::SignIn { email, password } => self.sign_in(email, &password).await,
            AuthCommand::ContinueLocalProfile { account_id } => {
                self.stop_browser_wait();
                let account = self
                    .records
                    .accounts
                    .iter()
                    .find(|account| account.id == account_id && account.local_profile().is_some())
                    .cloned();
                if let Some(account) = account {
                    self.emit(AuthEvent::Submitting).await;
                    self.finish_sign_in(&account, false, account.provider).await;
                } else {
                    self.fail(AuthField::General, "This account needs its original sign-in method. Use email and password or Google.".into()).await;
                }
            }
            AuthCommand::ContinueAsGuest => self.continue_as_guest().await,
            AuthCommand::StartGoogleSignIn => self.start_google().await,
            AuthCommand::OpenGoogleSignInPage => self.open_google_page(),
            AuthCommand::CancelGoogleSignIn => {
                self.stop_browser_wait();
                self.emit(AuthEvent::GoogleSignInCancelled).await;
            }
            AuthCommand::ChangePassword {
                current_password,
                new_password,
            } => self.change_password(current_password, new_password).await,
            AuthCommand::SetPassword {
                email,
                new_password,
            } => self.set_password(email, new_password).await,
            AuthCommand::RenameAccount { full_name } => self.rename_account(full_name).await,
            AuthCommand::DeleteAccount {
                account_id,
                password,
            } => self.delete_account(account_id, password).await,
            AuthCommand::SignOut => {
                self.stop_browser_wait();
                self.server.handle(ServerCommand::SignOut);
                let mut advanced_error = None;
                if let Some(setup) = self.active_setup.clone() {
                    if self.plugin_path.is_none() {
                        self.active_setup = None;
                        advanced_error = Some(
                            "Signed out locally, but the bundled sign-in plugin is unavailable so the connected sign-in could not be removed."
                                .to_owned(),
                        );
                    } else {
                        match self.remove_advanced_credentials(setup, false).await {
                            Ok(()) => self.active_setup = None,
                            Err(message) => advanced_error = Some(message),
                        }
                    }
                }
                self.session_selected = true;
                self.records.session = None;
                let saved = self.save().await;
                self.forget_refresh_token().await;
                self.sync_access_gate();
                self.emit(AuthEvent::SignedOut).await;
                if !saved {
                    self.fail(AuthField::General, "Signed out for this run, but the saved session could not be cleared. Try signing out again before quitting Sovra.".into()).await;
                } else if let Some(message) = advanced_error {
                    self.fail(AuthField::General, message).await;
                }
                self.emit_local_profiles().await;
            }
        }
    }

    async fn emit_loaded(&self) {
        let google_ready = self.resolve_google_config().await.is_some();
        self.emit(AuthEvent::Loaded {
            session: self.records.session.clone(),
            has_accounts: !self.records.accounts.is_empty(),
            google_ready,
        })
        .await;
        self.emit_local_profiles().await;
    }

    async fn emit_local_profiles(&self) {
        self.emit(AuthEvent::LocalProfiles(
            self.records
                .accounts
                .iter()
                .filter_map(AuthAccount::local_profile)
                .collect(),
        ))
        .await;
    }

    /// A new owned attempt invalidates every prior browser result.
    async fn start_advanced(
        &mut self,
        setup: sovra_core::advanced_signin::SignInSetup,
        operation: crate::advanced_signin::Operation,
        credentials: Option<sovra_core::advanced_signin::SignInCredentials>,
    ) {
        self.stop_browser_wait();
        if let Err(message) = setup.validate() {
            self.fail(AuthField::General, message.into()).await;
            return;
        }
        let Some(path) = self.plugin_path.clone() else {
            self.fail(AuthField::General, "The bundled sign-in plugin is missing. Reinstall Sovra, or continue on this computer.".into()).await;
            return;
        };
        self.advanced_tasks.retain(|task| !task.is_finished());
        if self.advanced_tasks.len() >= 8 {
            self.fail(
                AuthField::General,
                "Earlier sign-in attempts are still closing. Wait a few seconds and retry.".into(),
            )
            .await;
            return;
        }
        self.emit(AuthEvent::Submitting).await;
        let attempt = self.attempt;
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        self.advanced_cancel = Some(cancel);
        let (verification, codes) = async_channel::bounded(1);
        self.advanced_verification = Some(verification);
        let (progress, updates) = async_channel::bounded(8);
        let inbox = self.inbox.clone();
        let companion_lock = Arc::clone(&self.companion_lock);
        self.advanced_tasks.push(self.handle.spawn(async move {
            let operation = crate::advanced_signin::execute(
                &path,
                Some(&setup),
                operation,
                credentials.as_ref(),
                Some(codes),
                progress,
                cancelled,
                &companion_lock,
            );
            tokio::pin!(operation);
            let mut updates_open = true;
            let outcome = loop {
                tokio::select! {
                    result = &mut operation => break result,
                    update = updates.recv(), if updates_open => {
                        if let Ok(progress) = update {
                            let _ = inbox.try_send(Input::AdvancedProgress { attempt, progress });
                        } else { updates_open = false; }
                    }
                }
            };
            let _ = inbox.try_send(Input::AdvancedOutcome {
                attempt,
                setup: setup.clone(),
                outcome,
            });
        }));
    }

    async fn advanced_outcome(
        &mut self,
        setup: sovra_core::advanced_signin::SignInSetup,
        outcome: Result<crate::advanced_signin::Outcome, String>,
    ) {
        match outcome {
            Ok(crate::advanced_signin::Outcome::SignedIn(identity)) => {
                if identity.expires_at <= crate::now().0 / 1000 {
                    self.fail(
                        AuthField::General,
                        "The server session expired before sign-in completed. Try again.".into(),
                    )
                    .await;
                    return;
                }
                let normalized_email = identity
                    .email
                    .as_deref()
                    .map(|email| {
                        normalize_email(email).unwrap_or_else(|_| email.trim().to_lowercase())
                    })
                    .unwrap_or_default();
                let now = crate::now();
                let session = AuthSession {
                    account_id: identity.account_id.clone(),
                    email: normalized_email.clone(),
                    full_name: identity.display_name.clone(),
                    provider: AuthProvider::Federated,
                    signed_in_at: now,
                };
                let prev_accounts = self.records.accounts.clone();
                let prev_session = self.records.session.clone();
                let prev_setup = self.active_setup.clone();
                let prev_selected = self.session_selected;

                // Upsert the verified Federated user so they appear in Company Records `people()`.
                if let Some(existing) = self.records.accounts.iter_mut().find(|account| {
                    account.id == identity.account_id
                        || (!normalized_email.is_empty()
                            && account.email == normalized_email
                            && account.provider == AuthProvider::Federated)
                }) {
                    existing.id = identity.account_id;
                    existing.email = normalized_email;
                    existing.full_name = identity.display_name;
                    existing.provider = AuthProvider::Federated;
                    existing.password_phc = None;
                } else {
                    self.records.accounts.push(AuthAccount {
                        id: identity.account_id,
                        email: normalized_email,
                        full_name: identity.display_name,
                        provider: AuthProvider::Federated,
                        password_phc: None,
                        created_at: now,
                    });
                }

                self.session_selected = true;
                self.active_setup = Some(setup);
                self.records.session = Some(session.clone());
                if !self.save().await {
                    self.records.accounts = prev_accounts;
                    self.records.session = prev_session;
                    self.active_setup = prev_setup;
                    self.session_selected = prev_selected;
                    self.loaded = false;
                    self.fail(AuthField::General, "Your sign-in details could not be saved on this computer. Check that it has free space, then choose Use saved sign-in to try again.".into()).await;
                    return;
                }
                self.sign_out_server_if_switched(prev_session.as_ref(), &session.account_id);
                self.sync_access_gate();
                self.emit(AuthEvent::SignedIn {
                    session,
                    new_account: false,
                })
                .await;
            }
            Ok(crate::advanced_signin::Outcome::SignedOut(message)) => {
                self.emit(AuthEvent::AdvancedSignedOut { message }).await;
            }
            Ok(crate::advanced_signin::Outcome::RecoverySent(message)) => {
                self.emit(AuthEvent::AdvancedRecoverySent { message }).await;
            }
            Ok(crate::advanced_signin::Outcome::SavedSetup(_)) => {
                self.fail(
                    AuthField::General,
                    "The sign-in plugin returned an unexpected response.".into(),
                )
                .await;
            }
            Err(message) => self.fail(AuthField::General, message).await,
        }
    }

    // A queued restore must wait until the credential store confirms removal.
    async fn remove_advanced_credentials(
        &mut self,
        setup: sovra_core::advanced_signin::SignInSetup,
        emit_outcome: bool,
    ) -> Result<(), String> {
        self.stop_browser_wait();
        if let Err(message) = setup.validate() {
            let err = message.to_owned();
            if emit_outcome {
                self.fail(AuthField::General, err.clone()).await;
            }
            return Err(err);
        }
        let Some(path) = self.plugin_path.as_ref() else {
            let err = "The bundled sign-in plugin is missing. Reinstall Sovra to remove this saved sign-in.".to_owned();
            if emit_outcome {
                self.fail(AuthField::General, err.clone()).await;
            }
            return Err(err);
        };
        let outcome = crate::advanced_signin::without_input(
            path,
            Some(&setup),
            crate::advanced_signin::Operation::Logout,
            &self.companion_lock,
        )
        .await;
        if emit_outcome {
            let succeeded = matches!(outcome, Ok(crate::advanced_signin::Outcome::SignedOut(_)));
            let err = match &outcome {
                Err(message) => Some(message.clone()),
                Ok(crate::advanced_signin::Outcome::SignedOut(_)) => None,
                Ok(_) => Some("The sign-in plugin returned an unexpected response.".into()),
            };
            self.advanced_outcome(setup, outcome).await;
            if succeeded {
                Ok(())
            } else {
                Err(err.unwrap_or_else(|| "Could not remove the saved sign-in.".into()))
            }
        } else {
            match outcome {
                Ok(crate::advanced_signin::Outcome::SignedOut(_)) => Ok(()),
                Ok(_) => Err("The sign-in plugin returned an unexpected response.".into()),
                Err(message) => Err(message),
            }
        }
    }

    fn load_advanced_setup(&mut self) {
        let Some(path) = self.plugin_path.clone() else {
            return;
        };
        let events = self.events.clone();
        let companion_lock = Arc::clone(&self.companion_lock);
        self.advanced_tasks.push(self.handle.spawn(async move {
            let result = crate::advanced_signin::without_input(
                &path,
                None,
                crate::advanced_signin::Operation::Saved,
                &companion_lock,
            )
            .await;
            if let Ok(crate::advanced_signin::Outcome::SavedSetup(setup)) = result {
                let _ = events
                    .send(Event::Auth(AuthEvent::AdvancedSetup(setup)))
                    .await;
            }
        }));
    }

    async fn resolve_google_config(&self) -> Option<GoogleOAuthConfig> {
        if let Some(connector) = self.connector.clone() {
            let client = tokio::task::spawn_blocking(move || connector.desktop_client())
                .await
                .ok()
                .flatten()?;
            return Some(GoogleOAuthConfig {
                client_id: client.client_id,
                client_secret: client.client_secret,
            });
        }
        self.google
            .clone()
            .filter(|config| !config.client_id.trim().is_empty())
    }

    async fn create_account(&mut self, email: String, password: &str, full_name: String) {
        self.stop_browser_wait();
        self.emit(AuthEvent::Submitting).await;
        let choice = match signup_choice(&full_name, &email, password) {
            Ok(choice) => choice,
            Err((field, message)) => return self.fail(field, message).await,
        };
        let id = match new_account_id() {
            Ok(id) => id,
            Err(message) => return self.fail(AuthField::General, message).await,
        };
        let account = match choice {
            Signup::NameOnly { full_name } => AuthAccount {
                id,
                email: String::new(),
                full_name,
                provider: AuthProvider::Password,
                password_phc: None,
                created_at: crate::now(),
            },
            Signup::WithPassword {
                email,
                password,
                full_name,
            } => {
                if self.records.account_by_email(&email).is_some() {
                    return self
                        .fail(
                            AuthField::Email,
                            "There's already an account with this email. Sign in instead.".into(),
                        )
                        .await;
                }
                let hashed =
                    tokio::task::spawn_blocking(move || sovra_providers::hash_password(&password))
                        .await
                        .map_err(|_| sovra_providers::AuthError::Hashing)
                        .and_then(|result| result);
                let password_phc = match hashed {
                    Ok(phc) => phc,
                    Err(error) => return self.fail(AuthField::General, error.to_string()).await,
                };
                AuthAccount {
                    id,
                    email,
                    full_name,
                    provider: AuthProvider::Password,
                    password_phc: Some(password_phc),
                    created_at: crate::now(),
                }
            }
        };
        self.records.accounts.push(account.clone());
        let _ = self.finish_sign_in(&account, true, account.provider).await;
    }

    async fn sign_in(&mut self, email: String, password: &str) {
        self.stop_browser_wait();
        self.emit(AuthEvent::Submitting).await;
        let email = match normalize_email(&email) {
            Ok(email) => email,
            Err(message) => return self.fail(AuthField::Email, message).await,
        };
        if let Some(wait_ms) = self.throttle.retry_after_ms(crate::now().0) {
            return self
                .fail(AuthField::Password, AuthThrottle::wait_message(wait_ms))
                .await;
        }
        let Some(account) = self.records.account_by_email(&email).cloned() else {
            self.throttle.record_failure(crate::now().0);
            return self
                .fail(
                    AuthField::Email,
                    "No account with that email yet. Create one below.".into(),
                )
                .await;
        };
        let Some(phc) = account.password_phc.clone() else {
            let message = match account.provider {
                AuthProvider::Federated => "Use Advanced sign-in to reconnect this account.",
                AuthProvider::Google => "This account signs in with Google. Use the Google button.",
                AuthProvider::Password => {
                    "This account was created with a name only. It has no password to check."
                }
                AuthProvider::Guest => {
                    "A guest visit is not an account. Create an account or sign in to continue."
                }
            };
            return self.fail(AuthField::Password, message.into()).await;
        };
        let password = password.to_owned();
        let verified =
            tokio::task::spawn_blocking(move || sovra_providers::verify_password(&phc, &password))
                .await
                .unwrap_or(false);
        if !verified {
            self.throttle.record_failure(crate::now().0);
            return self
                .fail(
                    AuthField::Password,
                    "That password isn't right. Check it and try again.".into(),
                )
                .await;
        }
        self.throttle.record_success();
        let _ = self.finish_sign_in(&account, false, account.provider).await;
    }

    async fn change_password(&mut self, current_password: String, new_password: String) {
        let Some(session) = self.records.session.clone() else {
            return self
                .fail(
                    AuthField::General,
                    "Sign in with an email and password account to change your password.".into(),
                )
                .await;
        };
        let Some(idx) = self.records.accounts.iter().position(|account| {
            account.id == session.account_id
                && account.provider == AuthProvider::Password
                && account.password_phc.is_some()
        }) else {
            return self
                .fail(
                    AuthField::General,
                    "Only local password accounts can change their password here.".into(),
                )
                .await;
        };
        if let Some(wait_ms) = self.throttle.retry_after_ms(crate::now().0) {
            return self
                .fail(AuthField::Password, AuthThrottle::wait_message(wait_ms))
                .await;
        }
        let Some(phc) = self.records.accounts[idx].password_phc.clone() else {
            return;
        };
        let verified = tokio::task::spawn_blocking(move || {
            sovra_providers::verify_password(&phc, &current_password)
        })
        .await
        .unwrap_or(false);
        if !verified {
            self.throttle.record_failure(crate::now().0);
            return self
                .fail(
                    AuthField::Password,
                    "That current password isn't right. Check it and try again.".into(),
                )
                .await;
        }
        self.throttle.record_success();
        let strength = password_strength(&new_password);
        if !strength.accepted() {
            return self
                .fail(AuthField::Password, strength.label().into())
                .await;
        }
        let hashed =
            tokio::task::spawn_blocking(move || sovra_providers::hash_password(&new_password))
                .await
                .map_err(|_| sovra_providers::AuthError::Hashing)
                .and_then(|result| result);
        let new_phc = match hashed {
            Ok(phc) => phc,
            Err(error) => return self.fail(AuthField::General, error.to_string()).await,
        };
        let prev_phc = self.records.accounts[idx].password_phc.replace(new_phc);
        if !self.save().await {
            self.records.accounts[idx].password_phc = prev_phc;
            self.loaded = false;
            return self
                .fail(
                    AuthField::General,
                    "Your password could not be saved on this computer. Try again.".into(),
                )
                .await;
        }
        self.emit(AuthEvent::AccountUpdated {
            session: Some(session),
            message: "Password updated.".into(),
        })
        .await;
    }

    async fn set_password(&mut self, email: String, new_password: String) {
        let Some(mut session) = self.records.session.clone() else {
            return self
                .fail(
                    AuthField::General,
                    "Sign in to a local name-only profile first.".into(),
                )
                .await;
        };
        if session.is_guest() {
            return self
                .fail(
                    AuthField::General,
                    "A guest visit cannot set a password. Create an account instead.".into(),
                )
                .await;
        }
        let Some(idx) = self.records.accounts.iter().position(|account| {
            account.id == session.account_id
                && account.provider == AuthProvider::Password
                && account.password_phc.is_none()
        }) else {
            return self
                .fail(
                    AuthField::General,
                    "This account already uses a sign-in method.".into(),
                )
                .await;
        };
        let normalized = match normalize_email(&email) {
            Ok(email) => email,
            Err(message) => return self.fail(AuthField::Email, message).await,
        };
        if self
            .records
            .accounts
            .iter()
            .any(|account| account.id != session.account_id && account.email == normalized)
        {
            return self
                .fail(
                    AuthField::Email,
                    "There's already an account with this email.".into(),
                )
                .await;
        }
        let strength = password_strength(&new_password);
        if !strength.accepted() {
            return self
                .fail(AuthField::Password, strength.label().into())
                .await;
        }
        let hashed =
            tokio::task::spawn_blocking(move || sovra_providers::hash_password(&new_password))
                .await
                .map_err(|_| sovra_providers::AuthError::Hashing)
                .and_then(|result| result);
        let phc = match hashed {
            Ok(phc) => phc,
            Err(error) => return self.fail(AuthField::General, error.to_string()).await,
        };
        let prev_account = self.records.accounts[idx].clone();
        let prev_session = self.records.session.clone();
        self.records.accounts[idx].email.clone_from(&normalized);
        self.records.accounts[idx].password_phc = Some(phc);
        session.email = normalized;
        self.records.session = Some(session.clone());
        if !self.save().await {
            self.records.accounts[idx] = prev_account;
            self.records.session = prev_session;
            self.loaded = false;
            return self
                .fail(
                    AuthField::General,
                    "Your email and password could not be saved. Try again.".into(),
                )
                .await;
        }
        self.emit(AuthEvent::AccountUpdated {
            session: Some(session),
            message: "Email and password saved.".into(),
        })
        .await;
        self.emit_local_profiles().await;
    }

    async fn rename_account(&mut self, full_name: String) {
        let trimmed = full_name.trim().to_owned();
        if trimmed.is_empty() {
            return self
                .fail(AuthField::FullName, "Enter your name.".into())
                .await;
        }
        let Some(mut session) = self.records.session.clone() else {
            return self
                .fail(AuthField::General, "Sign in to rename your account.".into())
                .await;
        };
        if session.is_guest() {
            return self
                .fail(
                    AuthField::General,
                    "A guest visit does not have an account name.".into(),
                )
                .await;
        }
        let Some(idx) = self
            .records
            .accounts
            .iter()
            .position(|account| account.id == session.account_id)
        else {
            return self
                .fail(AuthField::General, "Account not found.".into())
                .await;
        };
        let prev_name = self.records.accounts[idx].full_name.clone();
        let prev_session = self.records.session.clone();
        self.records.accounts[idx].full_name.clone_from(&trimmed);
        session.full_name = trimmed;
        self.records.session = Some(session.clone());
        if !self.save().await {
            self.records.accounts[idx].full_name = prev_name;
            self.records.session = prev_session;
            self.loaded = false;
            return self
                .fail(
                    AuthField::General,
                    "Your new name could not be saved. Try again.".into(),
                )
                .await;
        }
        self.emit(AuthEvent::AccountUpdated {
            session: Some(session),
            message: "Account name updated.".into(),
        })
        .await;
        self.emit_local_profiles().await;
    }

    async fn delete_account(&mut self, account_id: String, password: Option<String>) {
        if account_id == GUEST_ACCOUNT_ID {
            return self
                .fail(
                    AuthField::General,
                    "A guest visit is not a saved account.".into(),
                )
                .await;
        }
        let Some(idx) = self
            .records
            .accounts
            .iter()
            .position(|account| account.id == account_id)
        else {
            return self
                .fail(
                    AuthField::General,
                    "That account could not be found.".into(),
                )
                .await;
        };
        let account = self.records.accounts[idx].clone();
        if let Some(phc) = account.password_phc.clone() {
            if let Some(wait_ms) = self.throttle.retry_after_ms(crate::now().0) {
                return self
                    .fail(AuthField::Password, AuthThrottle::wait_message(wait_ms))
                    .await;
            }
            let Some(password) = password.filter(|pw| !pw.is_empty()) else {
                self.throttle.record_failure(crate::now().0);
                return self
                    .fail(
                        AuthField::Password,
                        "Enter your password to delete this account.".into(),
                    )
                    .await;
            };
            let verified = tokio::task::spawn_blocking(move || {
                sovra_providers::verify_password(&phc, &password)
            })
            .await
            .unwrap_or(false);
            if !verified {
                self.throttle.record_failure(crate::now().0);
                return self
                    .fail(
                        AuthField::Password,
                        "That password isn't right. Check it and try again.".into(),
                    )
                    .await;
            }
            self.throttle.record_success();
        }
        let prev_accounts = self.records.accounts.clone();
        let prev_session = self.records.session.clone();
        let prev_selected = self.session_selected;
        let prev_setup = self.active_setup.clone();

        self.records.accounts.remove(idx);
        let deleting_active = self
            .records
            .session
            .as_ref()
            .is_some_and(|session| session.account_id == account_id);
        if deleting_active {
            self.records.session = None;
            self.session_selected = true;
            if account.provider == AuthProvider::Federated {
                self.active_setup = None;
            }
        }
        if !self.save().await {
            self.records.accounts = prev_accounts;
            self.records.session = prev_session;
            self.session_selected = prev_selected;
            self.active_setup = prev_setup;
            self.loaded = false;
            return self
                .fail(
                    AuthField::General,
                    "That account could not be removed. Try again.".into(),
                )
                .await;
        }
        if deleting_active {
            self.server.handle(ServerCommand::SignOut);
            if account.provider == AuthProvider::Google {
                self.forget_refresh_token().await;
            }
            if account.provider == AuthProvider::Federated
                && let Some(setup) = prev_setup
                && self.plugin_path.is_some()
            {
                let _ = self.remove_advanced_credentials(setup, false).await;
            }
            self.sync_access_gate();
            self.emit(AuthEvent::SignedOut).await;
        } else {
            self.sync_access_gate();
            self.emit(AuthEvent::AccountUpdated {
                session: self.records.session.clone(),
                message: "Account removed.".into(),
            })
            .await;
        }
        self.emit_local_profiles().await;
    }

    async fn start_google(&mut self) {
        let Some(config) = self.resolve_google_config().await else {
            return self
                .fail(
                    AuthField::General,
                    "Google needs a desktop client id before you can continue. Add one in \
                     Settings, under Connections. You can also use email and password."
                        .into(),
                )
                .await;
        };
        self.stop_browser_wait();
        let attempt = self.attempt;
        // RFC 8252 §7.3: an OS-assigned ephemeral port on the IPv4 loopback.
        // The redirect URI uses the literal `127.0.0.1`, so one listener is enough.
        let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
            Ok(listener) => listener,
            Err(error) => {
                tracing::warn!(%error, "loopback listener failed to bind");
                return self
                    .fail(
                        AuthField::General,
                        "Could not open a local port for Google Sign-In.".into(),
                    )
                    .await;
            }
        };
        let port = match listener.local_addr() {
            Ok(addr) => addr.port(),
            Err(_) => {
                return self
                    .fail(
                        AuthField::General,
                        "Could not open a local port for Google Sign-In.".into(),
                    )
                    .await;
            }
        };
        let flow = match GoogleAuthFlow::begin(config, port) {
            Ok(flow) => flow,
            Err(error) => return self.fail(AuthField::General, error.to_string()).await,
        };
        self.browser_page = Some(flow.auth_url().to_owned());
        self.emit(AuthEvent::GoogleSignInStarted {
            auth_url: flow.auth_url().to_owned(),
        })
        .await;
        let inbox = self.inbox.clone();
        self.browser_wait = Some(self.handle.spawn(async move {
            let outcome = await_google(listener, flow).await;
            let _ = inbox.try_send(Input::GoogleOutcome {
                attempt,
                outcome: Box::new(outcome),
            });
        }));
    }

    async fn google_outcome(&mut self, outcome: Result<GoogleIdentity, String>) {
        self.clear_google_page();
        self.browser_wait = None;
        let identity = match outcome {
            Ok(identity) => identity,
            Err(message) => return self.fail(AuthField::General, message).await,
        };
        if !self.ensure_loaded().await {
            return self
                .fail(AuthField::General, RECORDS_UNREADABLE.into())
                .await;
        }
        let email = normalize_email(&identity.email)
            .unwrap_or_else(|_| identity.email.trim().to_lowercase());
        let existing_idx = self
            .records
            .accounts
            .iter()
            .position(|account| account.email == email);
        let (account, new_account, prev_existing) = if let Some(idx) = existing_idx {
            let existing = &self.records.accounts[idx];
            // Never silently merge a Google identity into an existing local password account.
            if existing.provider == AuthProvider::Password && existing.password_phc.is_some() {
                return self
                    .fail(
                        AuthField::General,
                        "An account with that email already uses a local password. Sign in with your password instead.".into(),
                    )
                    .await;
            }
            let prev = existing.clone();
            let slot = &mut self.records.accounts[idx];
            slot.provider = AuthProvider::Google;
            if slot.full_name.trim().is_empty() && !identity.full_name.trim().is_empty() {
                slot.full_name.clone_from(&identity.full_name);
            }
            (slot.clone(), false, Some((idx, prev)))
        } else {
            let id = match new_account_id() {
                Ok(id) => id,
                Err(message) => return self.fail(AuthField::General, message).await,
            };
            let account = AuthAccount {
                id,
                email,
                full_name: identity.full_name.clone(),
                provider: AuthProvider::Google,
                password_phc: None,
                created_at: crate::now(),
            };
            self.records.accounts.push(account.clone());
            (account, true, None)
        };
        if self
            .finish_sign_in(&account, new_account, AuthProvider::Google)
            .await
        {
            self.store_refresh_token(identity.refresh_token).await;
        } else if let Some((idx, prev)) = prev_existing
            && let Some(slot) = self.records.accounts.get_mut(idx)
        {
            *slot = prev;
        }
    }

    /// Remembers a visit and leaves every saved account as it is.
    async fn continue_as_guest(&mut self) {
        self.stop_browser_wait();
        self.emit(AuthEvent::Submitting).await;
        let prev_session = self.records.session.clone();
        let session = AuthSession::guest(crate::now());
        self.active_setup = None;
        self.session_selected = true;
        self.records.session = Some(session.clone());
        self.save().await;
        self.sign_out_server_if_switched(prev_session.as_ref(), &session.account_id);
        self.sync_access_gate();
        self.emit(AuthEvent::SignedIn {
            session,
            new_account: false,
        })
        .await;
    }

    async fn finish_sign_in(
        &mut self,
        account: &AuthAccount,
        new_account: bool,
        provider: AuthProvider,
    ) -> bool {
        let session = AuthSession {
            account_id: account.id.clone(),
            email: account.email.clone(),
            full_name: account.full_name.clone(),
            provider,
            signed_in_at: crate::now(),
        };
        let prev_session_selected = self.session_selected;
        let prev_session = self.records.session.clone();
        let prev_setup = self.active_setup.clone();
        self.session_selected = true;
        self.active_setup = None;
        self.records.session = Some(session.clone());
        if !self.save().await {
            self.session_selected = prev_session_selected;
            self.records.session = prev_session;
            self.active_setup = prev_setup;
            if new_account {
                self.records.accounts.retain(|saved| saved.id != account.id);
            }
            self.loaded = false;
            self.fail(AuthField::General, "Your sign-in details could not be saved. Check that this computer has free space, then try again.".into()).await;
            return false;
        }
        self.sign_out_server_if_switched(prev_session.as_ref(), &session.account_id);
        self.sync_access_gate();
        self.emit(AuthEvent::SignedIn {
            session,
            new_account,
        })
        .await;
        true
    }

    async fn store_refresh_token(&self, token: Option<String>) {
        let (Some(repository), Some(token)) = (self.repository.clone(), token) else {
            return;
        };
        let result = tokio::task::spawn_blocking(move || {
            repository.set_credential(REFRESH_TOKEN_ID, &sovra_core::models::ModelSecret(token))
        })
        .await;
        if !matches!(result, Ok(Ok(()))) {
            tracing::warn!("could not store the Google refresh token in the credential store");
        }
    }

    async fn forget_refresh_token(&self) {
        let Some(repository) = self.repository.clone() else {
            return;
        };
        let result =
            tokio::task::spawn_blocking(move || repository.delete_credential(REFRESH_TOKEN_ID))
                .await;
        if !matches!(result, Ok(Ok(()))) {
            tracing::warn!("could not remove the Google refresh token from the credential store");
        }
    }

    fn open_google_page(&mut self) {
        let Some(url) = self.browser_page.clone() else {
            return;
        };
        crate::google_browser::open(url, &mut self.browser_open, &self.handle);
    }

    fn clear_google_page(&mut self) {
        self.browser_page = None;
        if let Some(task) = self.browser_open.take() {
            task.abort();
        }
    }

    fn stop_browser_wait(&mut self) {
        self.clear_google_page();
        self.advanced_verification = None;
        if let Some(cancel) = self.advanced_cancel.take() {
            let _ = cancel.send(());
        }
        // An answer already on its way from the stopped wait no longer counts.
        self.attempt += 1;
        if let Some(task) = self.browser_wait.take() {
            task.abort();
        }
    }

    async fn fail(&self, field: AuthField, message: String) {
        self.emit(AuthEvent::Failed { field, message }).await;
    }

    async fn emit(&self, event: AuthEvent) {
        let _ = self.events.send(Event::Auth(event)).await;
    }

    async fn save(&self) -> bool {
        if !self.loaded {
            // A guest visit or sign-out still works for this session, but it
            // must not replace accounts that were never read.
            tracing::warn!("sign-in records not saved: the saved ones were never read");
            return false;
        }
        let Some(store) = &self.store else {
            return false;
        };
        if let Err(error) = store.save_auth(&self.records).await {
            tracing::warn!(%error, "failed to persist sign-in records");
            return false;
        }
        true
    }
}

/// CSPRNG-backed account id: non-sequential, unique, and stable across restarts.
fn new_account_id() -> Result<String, String> {
    let secret = crate::private_storage::random_secret()?;
    Ok(format!("account-{}", &secret[..16]))
}

/// Waits for the browser redirect, answers it with a friendly page, then
/// redeems the code. Every error is a message safe to show in the form.
async fn await_google(
    listener: TcpListener,
    flow: GoogleAuthFlow,
) -> Result<GoogleIdentity, String> {
    let code = tokio::time::timeout(GOOGLE_FLOW_TIMEOUT, wait_for_callback(listener, &flow))
        .await
        .map_err(|_| {
            "Google Sign-In timed out. Click the Google button to try again.".to_owned()
        })??;
    flow.exchange(code).await.map_err(|error| error.to_string())
}

async fn write_http_response(stream: &mut TcpStream, response: &[u8]) {
    let _ = stream.write_all(response).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

async fn wait_for_callback(listener: TcpListener, flow: &GoogleAuthFlow) -> Result<String, String> {
    loop {
        let (mut stream, peer) = listener
            .accept()
            .await
            .map_err(|_| "The local sign-in listener stopped unexpectedly.".to_owned())?;
        // Only this computer may answer the redirect.
        if !peer.ip().is_loopback() {
            continue;
        }
        let mut buffer = Vec::with_capacity(1024);
        let mut chunk = [0_u8; 1024];
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let read_ok = loop {
            if buffer.windows(4).any(|w| w == b"\r\n\r\n") || buffer.len() >= MAX_REQUEST_BYTES {
                break true;
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break false;
            }
            let max_read = (MAX_REQUEST_BYTES - buffer.len()).min(chunk.len());
            match tokio::time::timeout(remaining, stream.read(&mut chunk[..max_read])).await {
                Ok(Ok(0)) => break !buffer.is_empty(),
                Ok(Ok(count)) => buffer.extend_from_slice(&chunk[..count]),
                Ok(Err(_)) | Err(_) => break false,
            }
        };
        if !read_ok {
            continue;
        }
        let request = String::from_utf8_lossy(&buffer);
        let line = request.lines().next().unwrap_or_default();
        match parse_oauth_redirect(line) {
            None => {
                // Favicons and probes: answer and keep waiting for the real redirect.
                write_http_response(
                    &mut stream,
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n",
                )
                .await;
            }
            Some(OauthCallback::Denied { reason, state }) => {
                write_http_response(&mut stream, callback_page(false).as_bytes()).await;
                if flow.state_matches(&state) {
                    return Err(denied_message(&reason));
                }
            }
            Some(OauthCallback::Granted { code, state }) => {
                if flow.state_matches(&state) {
                    write_http_response(&mut stream, callback_page(true).as_bytes()).await;
                    return Ok(code);
                }
                write_http_response(&mut stream, callback_page(false).as_bytes()).await;
                // Unrelated local probes must not cancel the real browser flow.
            }
        }
    }
}

fn denied_message(reason: &str) -> String {
    if reason == "access_denied" {
        "Sign-in was cancelled in the browser. Nothing was changed.".to_owned()
    } else {
        "Google could not finish the sign-in. Try again.".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn saved_credential_removal_finishes_before_the_next_auth_command() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("auth");
        std::fs::write(
            &executable,
            r#"#!/bin/sh
IFS= read -r request
case "$request" in
  *logout*) echo '{"version":1,"event":"signed_out","signed_out":true,"message":"Removed"}' ;;
  *) echo '{"version":1,"event":"saved_setup","setup":null}' ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (output, events) = async_channel::unbounded();
        let mut runtime =
            AuthRuntime::start(None, None, None, output, &tokio::runtime::Handle::current());
        runtime.configure_plugin(Some(executable));
        runtime.handle(AuthCommand::ForgetAdvancedSignIn(
            sovra_core::advanced_signin::SignInSetup {
                provider: sovra_core::advanced_signin::SignInProvider::Google,
                client_id: "registered-client".into(),
                ..Default::default()
            },
        ));
        runtime.handle(AuthCommand::CancelAdvancedSignIn);
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut removed = false;
            loop {
                match events.recv().await.unwrap() {
                    Event::Auth(AuthEvent::AdvancedSignedOut { .. }) => removed = true,
                    Event::Auth(AuthEvent::SignedOut) => {
                        assert!(removed, "cancel interrupted credential removal");
                        break;
                    }
                    Event::Auth(AuthEvent::Failed { message, .. }) => panic!("{message}"),
                    _ => {}
                }
            }
        })
        .await
        .expect("credential removal and cancellation finish");
        runtime.stop().await;
    }

    #[tokio::test]
    async fn advanced_signin_without_a_bundled_runtime_fails_without_a_session() {
        let (output, events) = async_channel::unbounded();
        let mut runtime =
            AuthRuntime::start(None, None, None, output, &tokio::runtime::Handle::current());
        runtime.handle(AuthCommand::StartAdvancedSignIn(
            sovra_core::advanced_signin::SignInSetup {
                provider: sovra_core::advanced_signin::SignInProvider::Google,
                client_id: "registered-client".into(),
                ..Default::default()
            },
        ));
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match events.recv().await.expect("event") {
                    // Switching sign-in methods also clears the previous server identity.
                    Event::Auth(AuthEvent::Server(_)) => {}
                    Event::Auth(AuthEvent::Failed { message, .. }) => {
                        assert!(message.contains("bundled sign-in plugin"));
                        break;
                    }
                    event => panic!("unexpected event before missing-plugin failure: {event:?}"),
                }
            }
        })
        .await
        .expect("bounded response");
        runtime.handle(AuthCommand::Load);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match events.recv().await.expect("event") {
                    Event::Auth(AuthEvent::Server(_)) => {}
                    Event::Auth(AuthEvent::Loaded { session, .. }) => {
                        assert!(session.is_none(), "a missing plugin must leave no session");
                        break;
                    }
                    event => panic!("unexpected event while checking session: {event:?}"),
                }
            }
        })
        .await
        .expect("bounded session check");
        runtime.stop().await;
    }

    #[tokio::test]
    async fn advanced_signin_requires_local_session_persistence() {
        let (output, events) = async_channel::unbounded();
        let mut runtime =
            AuthRuntime::start(None, None, None, output, &tokio::runtime::Handle::current());
        runtime.attach_store(None);
        runtime
            .inbox
            .send(Input::AdvancedOutcome {
                attempt: 0,
                setup: sovra_core::advanced_signin::SignInSetup::default(),
                outcome: Ok(crate::advanced_signin::Outcome::SignedIn(
                    sovra_core::advanced_signin::VerifiedSignIn {
                        account_id: "a".repeat(64),
                        issuer: "https://accounts.example.com".into(),
                        display_name: "Test account".into(),
                        email: None,
                        expires_at: crate::now().0 / 1000 + 300,
                    },
                )),
            })
            .await
            .expect("actor inbox");
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match events.recv().await.expect("event") {
                    Event::Auth(AuthEvent::SignedIn { .. }) => {
                        panic!("an unsaved session must not open the workspace")
                    }
                    Event::Auth(AuthEvent::Failed { message, .. }) => {
                        assert!(message.contains("could not be saved"));
                        break;
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("bounded sign-in failure");
        runtime.handle(AuthCommand::Load);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Event::Auth(AuthEvent::Loaded { session, .. }) =
                    events.recv().await.expect("event")
                {
                    assert!(
                        session.is_none(),
                        "failed persistence leaves no active identity"
                    );
                    break;
                }
            }
        })
        .await
        .expect("bounded state reload");
        runtime.stop().await;
    }

    #[tokio::test]
    async fn missing_storage_refuses_account_creation_but_allows_a_guest_visit() {
        let (output, events) = async_channel::unbounded();
        let mut runtime =
            AuthRuntime::start(None, None, None, output, &tokio::runtime::Handle::current());
        runtime.attach_store(None);
        runtime.handle(AuthCommand::CreateAccount {
            full_name: "Sam".into(),
            email: String::new(),
            password: String::new(),
        });
        loop {
            match events.recv().await.expect("event") {
                Event::Auth(AuthEvent::SignedIn { .. }) => {
                    panic!("an unsaved account must not succeed")
                }
                Event::Auth(AuthEvent::Failed { message, .. }) => {
                    assert!(message.contains("could not be saved"));
                    break;
                }
                _ => {}
            }
        }
        runtime.handle(AuthCommand::Load);
        loop {
            if let Event::Auth(AuthEvent::Loaded {
                session,
                has_accounts,
                ..
            }) = events.recv().await.expect("event")
            {
                assert!(session.is_none());
                assert!(
                    !has_accounts,
                    "an unsaved account must not appear in the account list"
                );
                break;
            }
        }
        runtime.handle(AuthCommand::ContinueAsGuest);
        loop {
            if let Event::Auth(AuthEvent::SignedIn { session, .. }) =
                events.recv().await.expect("event")
            {
                assert!(session.is_guest());
                break;
            }
        }
        runtime.stop().await;
    }

    #[tokio::test]
    async fn a_local_sign_in_choice_invalidates_the_previous_browser_answer() {
        let (events_tx, events) = async_channel::unbounded();
        let mut runtime = AuthRuntime::start(
            None,
            None,
            None,
            events_tx,
            &tokio::runtime::Handle::current(),
        );
        runtime.attach_store(None);
        runtime.handle(AuthCommand::ContinueAsGuest);
        runtime
            .inbox
            .try_send(Input::GoogleOutcome {
                attempt: 0,
                outcome: Box::new(Ok(GoogleIdentity {
                    email: "browser@example.com".into(),
                    full_name: "Browser Sam".into(),
                    refresh_token: None,
                })),
            })
            .expect("queued");
        runtime.handle(AuthCommand::Load);
        loop {
            if let Event::Auth(AuthEvent::Loaded { session, .. }) =
                events.recv().await.expect("event")
            {
                assert!(session.expect("local session").is_guest());
                break;
            }
        }
        runtime.stop().await;
    }

    /// Regression: a browser answer that was already queued when the person
    /// pressed Cancel still signed them in.
    #[tokio::test]
    async fn a_google_answer_from_a_cancelled_attempt_signs_nobody_in() {
        let (events_tx, events) = async_channel::unbounded();
        let runtime = AuthRuntime::start(
            None,
            None,
            None,
            events_tx,
            &tokio::runtime::Handle::current(),
        );
        runtime.attach_store(None);
        let answer = |attempt| Input::GoogleOutcome {
            attempt,
            outcome: Box::new(Ok(GoogleIdentity {
                email: "sam@example.com".into(),
                full_name: "Sam".into(),
                refresh_token: None,
            })),
        };
        // The wait that produced this answer was attempt 0; Cancel ends it.
        runtime.handle(AuthCommand::CancelGoogleSignIn);
        runtime.inbox.try_send(answer(0)).expect("queued");
        runtime.handle(AuthCommand::Load);
        loop {
            match events.recv().await.expect("event") {
                Event::Auth(AuthEvent::SignedIn { .. }) => {
                    panic!("a cancelled attempt must not sign in")
                }
                Event::Auth(AuthEvent::Loaded { session, .. }) => {
                    assert_eq!(session, None);
                    break;
                }
                _ => {}
            }
        }
        // The current answer is processed, but this fixture has no persistent store.
        runtime.inbox.try_send(answer(1)).expect("queued");
        loop {
            match events.recv().await.expect("event") {
                Event::Auth(AuthEvent::SignedIn { .. }) => panic!("no persistent store"),
                Event::Auth(AuthEvent::Failed { message, .. }) => {
                    assert!(message.contains("could not be saved"));
                    break;
                }
                _ => {}
            }
        }
    }

    struct InMemoryAuthStore(std::sync::Mutex<Option<AuthRecords>>);

    #[async_trait::async_trait]
    impl MemoryStore for InMemoryAuthStore {
        async fn health(&self) -> Result<(), sovra_core::MemoryError> {
            Ok(())
        }
        async fn memory_policy(&self) -> Result<sovra_core::MemoryPolicy, sovra_core::MemoryError> {
            Ok(sovra_core::MemoryPolicy {
                enabled: false,
                generation: 0,
            })
        }
        async fn set_memory_enabled(
            &self,
            _: bool,
        ) -> Result<sovra_core::MemoryPolicy, sovra_core::MemoryError> {
            self.memory_policy().await
        }
        async fn enqueue_memory(
            &self,
            _: sovra_core::MemoryInput,
        ) -> Result<sovra_core::EpisodeId, sovra_core::MemoryError> {
            Err(sovra_core::MemoryError::Backend("unused".into()))
        }
        async fn claim_memory(
            &self,
            _: sovra_core::Timestamp,
        ) -> Result<Option<sovra_core::MemoryClaim>, sovra_core::MemoryError> {
            Ok(None)
        }
        async fn save_memory_extraction(
            &self,
            _: &sovra_core::MemoryClaim,
            _: &sovra_core::MemoryExtractedChunk,
            _: sovra_core::Timestamp,
        ) -> Result<(), sovra_core::MemoryError> {
            Ok(())
        }
        async fn complete_memory(
            &self,
            _: &sovra_core::MemoryClaim,
            _: Vec<sovra_core::MemoryCandidate>,
            _: &str,
            _: sovra_core::Timestamp,
        ) -> Result<Vec<sovra_core::FactId>, sovra_core::MemoryError> {
            Ok(Vec::new())
        }
        async fn fail_memory(
            &self,
            _: &sovra_core::MemoryClaim,
            _: &str,
            _: sovra_core::Timestamp,
        ) -> Result<(), sovra_core::MemoryError> {
            Ok(())
        }
        async fn memory_job(
            &self,
            _: &sovra_core::EpisodeId,
        ) -> Result<sovra_core::MemoryJob, sovra_core::MemoryError> {
            Err(sovra_core::MemoryError::Backend("unused".into()))
        }
        async fn record_episode(
            &self,
            _: sovra_core::NewEpisode,
        ) -> Result<sovra_core::EpisodeId, sovra_core::MemoryError> {
            Err(sovra_core::MemoryError::Backend("unused".into()))
        }
        async fn episode(
            &self,
            _: &sovra_core::EpisodeId,
        ) -> Result<sovra_core::Episode, sovra_core::MemoryError> {
            Err(sovra_core::MemoryError::Backend("unused".into()))
        }
        async fn recent_episodes(
            &self,
            _: &str,
            _: usize,
        ) -> Result<Vec<sovra_core::Episode>, sovra_core::MemoryError> {
            Ok(Vec::new())
        }
        async fn save_fact(
            &self,
            _: sovra_core::NewFact,
        ) -> Result<sovra_core::FactId, sovra_core::MemoryError> {
            Err(sovra_core::MemoryError::Backend("unused".into()))
        }
        async fn invalidate_fact(
            &self,
            _: &sovra_core::FactId,
            _: sovra_core::Timestamp,
        ) -> Result<(), sovra_core::MemoryError> {
            Ok(())
        }
        async fn recall(
            &self,
            _: sovra_core::RecallQuery,
        ) -> Result<Vec<sovra_core::RecalledFact>, sovra_core::MemoryError> {
            Ok(Vec::new())
        }
        async fn load_auth(&self) -> Result<Option<AuthRecords>, sovra_core::MemoryError> {
            Ok(self.0.lock().unwrap().clone())
        }
        async fn save_auth(&self, records: &AuthRecords) -> Result<(), sovra_core::MemoryError> {
            *self.0.lock().unwrap() = Some(records.clone());
            Ok(())
        }
    }

    #[tokio::test]
    async fn google_sign_in_refuses_collision_with_local_password_account() {
        let initial = AuthRecords {
            accounts: vec![AuthAccount {
                id: "account-local-pw".into(),
                email: "sam@example.com".into(),
                full_name: "Sam".into(),
                provider: AuthProvider::Password,
                password_phc: Some("$argon2id$v=19$m=19456,t=2,p=1$fake$hash".into()),
                created_at: sovra_core::Timestamp(1),
            }],
            session: None,
        };
        let store = Arc::new(InMemoryAuthStore(std::sync::Mutex::new(Some(initial))));
        let (events_tx, events) = async_channel::unbounded();
        let mut runtime = AuthRuntime::start(
            None,
            None,
            None,
            events_tx,
            &tokio::runtime::Handle::current(),
        );
        runtime.attach_store(Some(store.clone()));
        runtime
            .inbox
            .send(Input::GoogleOutcome {
                attempt: 0,
                outcome: Box::new(Ok(GoogleIdentity {
                    email: "SAM@example.com".into(),
                    full_name: "Google Sam".into(),
                    refresh_token: Some("should-not-store".into()),
                })),
            })
            .await
            .unwrap();
        let (field, message) = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match events.recv().await.unwrap() {
                    Event::Auth(AuthEvent::SignedIn { .. }) => {
                        panic!("Google must not hijack an existing local password account")
                    }
                    Event::Auth(AuthEvent::Failed { field, message }) => return (field, message),
                    _ => {}
                }
            }
        })
        .await
        .expect("refusal event");
        assert_eq!(field, AuthField::General);
        assert_eq!(
            message,
            "An account with that email already uses a local password. Sign in with your password instead."
        );
        let saved = store.0.lock().unwrap().clone().unwrap();
        assert!(saved.session.is_none());
        assert_eq!(saved.accounts.len(), 1);
        assert_eq!(saved.accounts[0].provider, AuthProvider::Password);
        runtime.stop().await;
    }

    #[tokio::test]
    async fn loopback_callback_handles_split_tcp_packets_and_flushes_response() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let flow = GoogleAuthFlow::begin(
            GoogleOAuthConfig {
                client_id: "test-client-id".into(),
                client_secret: None,
            },
            addr.port(),
        )
        .unwrap();
        let url = url::Url::parse(flow.auth_url()).unwrap();
        let state = url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.into_owned())
            .unwrap();

        let wait_task = tokio::runtime::Handle::current()
            .spawn(async move { wait_for_callback(listener, &flow).await });

        let mut client = TcpStream::connect(addr).await.unwrap();
        for part in [
            "GET /cal".to_owned(),
            "lback?code=split-code-42&state=".to_owned(),
            state,
            " HTTP/1.1\r\nHost: 127.0.0.1\r\n".to_owned(),
            "User-Agent: TestBrowser\r\n\r\n".to_owned(),
        ] {
            client.write_all(part.as_bytes()).await.unwrap();
            client.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), client.read_to_end(&mut response))
            .await
            .expect("clean EOF after shutdown")
            .unwrap();
        let text = String::from_utf8_lossy(&response);
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.contains("You're signed in"), "{text}");

        let code = wait_task.await.unwrap().expect("callback code");
        assert_eq!(code, "split-code-42");
    }
}
