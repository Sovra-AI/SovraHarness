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
    OauthCallback, Signup, callback_page, normalize_email, parse_oauth_redirect, signup_choice,
};
use sovra_core::google::GoogleConnector;
use sovra_core::{Event, MemoryStore};
use sovra_providers::{GoogleAuthFlow, GoogleIdentity, GoogleOAuthConfig, ModelRepository};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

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
    pub(crate) fn start(
        google: Option<GoogleOAuthConfig>,
        connector: Option<Arc<dyn GoogleConnector>>,
        repository: Option<ModelRepository>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let server =
            crate::server::ServerRuntime::start(repository.clone(), events.clone(), handle);
        let (inbox, rx) = async_channel::unbounded();
        let actor = Actor {
            handle: handle.clone(),
            plugin_path: None,
            active_setup: None,
            advanced_cancel: None,
            advanced_verification: None,
            advanced_tasks: Vec::new(),
            store: None,
            google,
            connector,
            repository,
            events,
            records: AuthRecords::default(),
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

    pub(crate) fn handle(&self, command: AuthCommand) {
        if let AuthCommand::Server(command) = command {
            self.server.handle(command);
        } else {
            // A central-server credential must not carry over to another local
            // person on a shared desktop, even though the identities are separate.
            if matches!(
                command,
                AuthCommand::SignOut
                    | AuthCommand::CreateAccount { .. }
                    | AuthCommand::SignIn { .. }
                    | AuthCommand::ContinueLocalProfile { .. }
                    | AuthCommand::ContinueAsGuest
                    | AuthCommand::StartGoogleSignIn
                    | AuthCommand::StartAdvancedSignIn(_)
                    | AuthCommand::RestoreAdvancedSignIn(_)
                    | AuthCommand::StartProjectSignIn { .. }
            ) {
                self.server
                    .handle(sovra_core::server::ServerCommand::SignOut);
            }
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
    plugin_path: Option<std::path::PathBuf>,
    active_setup: Option<sovra_core::advanced_signin::SignInSetup>,
    advanced_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    advanced_verification: Option<Sender<String>>,
    advanced_tasks: Vec<tokio::task::JoinHandle<()>>,
    handle: tokio::runtime::Handle,
    store: Option<Arc<dyn MemoryStore>>,
    google: Option<GoogleOAuthConfig>,
    /// Connections' Google adapter. When present, it decides the client id.
    connector: Option<Arc<dyn GoogleConnector>>,
    repository: Option<ModelRepository>,
    events: Sender<Event>,
    records: AuthRecords,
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
            }
            Err(error) => {
                tracing::warn!(%error, "saved sign-in records unreadable");
                self.loaded = false;
            }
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
            | AuthCommand::StartGoogleSignIn => true,
            AuthCommand::StartAdvancedSignIn(_)
            | AuthCommand::RestoreAdvancedSignIn(_)
            | AuthCommand::ForgetAdvancedSignIn(_)
            | AuthCommand::StartProjectSignIn { .. }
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
                    self.active_setup = None;
                    self.records.session = None;
                    self.session_selected = true;
                    self.save().await;
                }
                self.remove_advanced_credentials(setup).await;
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
            AuthCommand::SignOut => {
                self.stop_browser_wait();
                let connected = self.active_setup.take();
                self.session_selected = true;
                self.records.session = None;
                let saved = self.save().await;
                self.forget_refresh_token().await;
                self.emit(AuthEvent::SignedOut).await;
                if let Some(setup) = connected {
                    self.remove_advanced_credentials(setup).await;
                }
                if !saved {
                    self.fail(AuthField::General, "Signed out for this run, but the saved session could not be cleared. Try signing out again before quitting Sovra.".into()).await;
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
        self.advanced_tasks.push(self.handle.spawn(async move {
            let operation = crate::advanced_signin::execute(
                &path,
                Some(&setup),
                operation,
                credentials.as_ref(),
                Some(codes),
                progress,
                cancelled,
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
                let session = AuthSession {
                    account_id: identity.account_id,
                    email: identity.email.unwrap_or_default(),
                    full_name: identity.display_name,
                    provider: AuthProvider::Federated,
                    signed_in_at: crate::now(),
                };
                self.session_selected = true;
                self.active_setup = Some(setup);
                self.records.session = Some(session.clone());
                if !self.save().await {
                    self.active_setup = None;
                    self.records.session = None;
                    self.loaded = false;
                    self.fail(AuthField::General, "Your sign-in details could not be saved on this computer. Check that it has free space, then choose Use saved sign-in to try again.".into()).await;
                    return;
                }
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
    ) {
        self.stop_browser_wait();
        if let Err(message) = setup.validate() {
            self.fail(AuthField::General, message.into()).await;
            return;
        }
        let Some(path) = self.plugin_path.as_ref() else {
            self.fail(AuthField::General, "The bundled sign-in plugin is missing. Reinstall Sovra to remove this saved sign-in.".into()).await;
            return;
        };
        let outcome = crate::advanced_signin::without_input(
            path,
            Some(&setup),
            crate::advanced_signin::Operation::Logout,
        )
        .await;
        self.advanced_outcome(setup, outcome).await;
    }

    fn load_advanced_setup(&mut self) {
        let Some(path) = self.plugin_path.clone() else {
            return;
        };
        let events = self.events.clone();
        self.advanced_tasks.push(self.handle.spawn(async move {
            let result = crate::advanced_signin::without_input(
                &path,
                None,
                crate::advanced_signin::Operation::Saved,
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
        let account = match choice {
            Signup::NameOnly { full_name } => AuthAccount {
                id: account_id(&self.records),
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
                    id: account_id(&self.records),
                    email,
                    full_name,
                    provider: AuthProvider::Password,
                    password_phc: Some(password_phc),
                    created_at: crate::now(),
                }
            }
        };
        self.records.accounts.push(account.clone());
        self.finish_sign_in(&account, true, account.provider).await;
    }

    async fn sign_in(&mut self, email: String, password: &str) {
        self.stop_browser_wait();
        self.emit(AuthEvent::Submitting).await;
        let email = match normalize_email(&email) {
            Ok(email) => email,
            Err(message) => return self.fail(AuthField::Email, message).await,
        };
        let Some(account) = self.records.account_by_email(&email).cloned() else {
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
            return self
                .fail(
                    AuthField::Password,
                    "That password isn't right. Check it and try again.".into(),
                )
                .await;
        }
        self.finish_sign_in(&account, false, account.provider).await;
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
        let new_account = self.records.account_by_email(&identity.email).is_none();
        let account = if new_account {
            let account = AuthAccount {
                id: account_id(&self.records),
                email: identity.email.clone(),
                full_name: identity.full_name.clone(),
                provider: AuthProvider::Google,
                password_phc: None,
                created_at: crate::now(),
            };
            self.records.accounts.push(account.clone());
            account
        } else {
            // The email matched an existing account and Google verified it,
            // so this is the same person; keep their account as it is.
            self.records
                .account_by_email(&identity.email)
                .cloned()
                .expect("account_by_email checked above")
        };
        self.store_refresh_token(identity.refresh_token).await;
        self.finish_sign_in(&account, new_account, AuthProvider::Google)
            .await;
    }

    /// Remembers a visit and leaves every saved account as it is.
    async fn continue_as_guest(&mut self) {
        self.stop_browser_wait();
        self.emit(AuthEvent::Submitting).await;
        let session = AuthSession::guest(crate::now());
        self.session_selected = true;
        self.records.session = Some(session.clone());
        self.save().await;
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
    ) {
        let session = AuthSession {
            account_id: account.id.clone(),
            email: account.email.clone(),
            full_name: account.full_name.clone(),
            provider,
            signed_in_at: crate::now(),
        };
        self.session_selected = true;
        self.records.session = Some(session.clone());
        if !self.save().await {
            self.records.session = None;
            if new_account {
                self.records.accounts.retain(|saved| saved.id != account.id);
            }
            self.loaded = false;
            self.fail(AuthField::General, "Your sign-in details could not be saved. Check that this computer has free space, then try again.".into()).await;
            return;
        }
        self.emit(AuthEvent::SignedIn {
            session,
            new_account,
        })
        .await;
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

/// `account-<n>-<millis>`: readable, unique, and stable across restarts.
fn account_id(records: &AuthRecords) -> String {
    format!("account-{}-{}", records.accounts.len() + 1, crate::now().0)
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
        let mut buffer = vec![0_u8; MAX_REQUEST_BYTES];
        let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buffer)).await;
        let Ok(Ok(length)) = read else { continue };
        let request = String::from_utf8_lossy(&buffer[..length]);
        let line = request.lines().next().unwrap_or_default();
        match parse_oauth_redirect(line) {
            None => {
                // Favicons and probes: answer and keep waiting for the real redirect.
                let _ = stream
                    .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")
                    .await;
            }
            Some(OauthCallback::Denied { reason, state }) => {
                let _ = stream.write_all(callback_page(false).as_bytes()).await;
                if flow.state_matches(&state) {
                    return Err(denied_message(&reason));
                }
            }
            Some(OauthCallback::Granted { code, state }) => {
                if flow.state_matches(&state) {
                    let _ = stream.write_all(callback_page(true).as_bytes()).await;
                    return Ok(code);
                }
                let _ = stream.write_all(callback_page(false).as_bytes()).await;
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
}
