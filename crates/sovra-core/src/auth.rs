//! Sign-in accounts and sessions for the single-binary login system.
//!
//! Pure domain only: email/password validation, the RFC 8252 loopback callback
//! contract for Google Sign-In (parsing and constant-time checks, no sockets),
//! the `AuthCommand`/`AuthEvent` protocol and the reducer the UI folds.
//! Argon2id hashing and the Google token exchange live in `sovra-providers`;
//! the loopback listener and persistence live in `sovra-runtime`.

use serde::{Deserialize, Serialize};

use crate::memory::Timestamp;

/// New single-factor passwords use the NIST SP 800-63B-4 length minimum.
/// Existing passwords are verified unchanged; this is not a full NIST assurance claim.
pub const MIN_PASSWORD_CHARS: usize = 15;

/// How a person proves who they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthProvider {
    /// Email + password, hashed with Argon2id and checked locally.
    Password,
    /// Google Sign-In (OAuth 2.0 authorization code + PKCE, loopback redirect).
    Google,
    /// Identity verified by the bundled authentication plugin.
    Federated,
    /// A visit with no account. It is not a second person for a company decision.
    Guest,
}

/// Reserved session id for [`AuthProvider::Guest`]. Never issued to an account.
/// Decision acceptance and ending reject this id, so a guest cannot stand in
/// for someone else.
pub const GUEST_ACCOUNT_ID: &str = "guest";

impl AuthProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Password => "Email & password",
            Self::Google => "Google",
            Self::Federated => "Connected account",
            Self::Guest => "Guest",
        }
    }
}

/// The signed-in person, as shown in the UI. Never carries hashes or tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSession {
    pub account_id: String,
    pub email: String,
    pub full_name: String,
    pub provider: AuthProvider,
    pub signed_in_at: Timestamp,
}

impl AuthSession {
    /// A visit with no name, email, or password. Not stored as an account.
    pub fn guest(now: Timestamp) -> Self {
        Self {
            account_id: GUEST_ACCOUNT_ID.to_owned(),
            email: String::new(),
            full_name: "Guest".to_owned(),
            provider: AuthProvider::Guest,
            signed_in_at: now,
        }
    }

    /// True when this visit uses the reserved guest id.
    pub fn is_guest(&self) -> bool {
        self.account_id == GUEST_ACCOUNT_ID
    }

    /// Up to two initials for the avatar chip, from the first and last word.
    pub fn initials(&self) -> String {
        initials(&self.full_name, &self.email)
    }
}

/// A stored account. The Argon2id PHC string never leaves the runtime and store;
/// events toward the UI carry [`AuthSession`] instead.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthAccount {
    pub id: String,
    /// Normalized (trimmed, lowercased) — the unique key for sign-in.
    pub email: String,
    pub full_name: String,
    pub provider: AuthProvider,
    /// PHC-format Argon2id hash when the person set a password.
    /// `None` for a name-only account and for Google accounts.
    pub password_phc: Option<String>,
    pub created_at: Timestamp,
}

/// A name-only account that can be reopened on this computer without a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalProfile {
    pub account_id: String,
    pub full_name: String,
}

impl AuthAccount {
    pub fn local_profile(&self) -> Option<LocalProfile> {
        (self.provider == AuthProvider::Password
            && self.password_phc.is_none()
            && self.email.is_empty()
            && !self.id.is_empty()
            && !self.full_name.trim().is_empty())
        .then(|| LocalProfile {
            account_id: self.id.clone(),
            full_name: self.full_name.clone(),
        })
    }
}

impl std::fmt::Debug for AuthAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The PHC string is not reversible, but it still never belongs in logs.
        f.debug_struct("AuthAccount")
            .field("id", &self.id)
            .field("email", &self.email)
            .field("full_name", &self.full_name)
            .field("provider", &self.provider)
            .field(
                "password_phc",
                &self.password_phc.as_ref().map(|_| "⟨redacted⟩"),
            )
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Everything the store persists for sign-in: who exists, and who is signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AuthRecords {
    pub accounts: Vec<AuthAccount>,
    pub session: Option<AuthSession>,
}

impl AuthRecords {
    pub fn account_by_email(&self, normalized_email: &str) -> Option<&AuthAccount> {
        self.accounts.iter().find(|a| a.email == normalized_email)
    }
}

/// Trims, lowercases and sanity-checks an email address. Deliberately lenient
/// beyond the obvious mistakes: the address book is local, not a mail server.
pub fn normalize_email(input: &str) -> Result<String, String> {
    let email = input.trim().to_lowercase();
    if email.is_empty() {
        return Err("Enter your email address.".into());
    }
    let mut parts = email.split('@');
    let (local, domain) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let valid = parts.next().is_none()
        && !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !email.chars().any(char::is_whitespace);
    if valid {
        Ok(email)
    } else {
        Err("That doesn't look like an email address. Check for typos, like a missing @.".into())
    }
}

/// How strong a password is, shown live while typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PasswordStrength {
    TooShort,
    Weak,
    Good,
    Strong,
}

impl PasswordStrength {
    pub fn label(self) -> &'static str {
        match self {
            Self::TooShort => "Too short — use at least 15 characters",
            Self::Weak => "Weak — add more words or symbols",
            Self::Good => "Good password",
            Self::Strong => "Strong password",
        }
    }

    /// Whether account creation accepts this password.
    pub fn accepted(self) -> bool {
        self >= Self::Weak
    }
}

/// How a new account is created.
///
/// A typed name is required. Email and password are absent together (the
/// person starts with their name) or present together (the existing email
/// and password rules). A blank name is never replaced by the part of an
/// email before `@`.
#[derive(Clone, PartialEq, Eq)]
pub enum Signup {
    /// No email and no password. The stored name is the one the person typed.
    NameOnly { full_name: String },
    /// Email and password, both checked. `email` is already normalized.
    WithPassword {
        email: String,
        password: String,
        full_name: String,
    },
}

impl std::fmt::Debug for Signup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NameOnly { .. } => f.write_str("NameOnly { … }"),
            Self::WithPassword { .. } => f.write_str("WithPassword { … }"),
        }
    }
}

/// The one signup decision: name required; email and password are a pair.
pub fn signup_choice(
    full_name: &str,
    email: &str,
    password: &str,
) -> Result<Signup, (AuthField, String)> {
    let full_name = full_name.trim();
    if full_name.is_empty() {
        return Err((AuthField::FullName, "Enter your name.".into()));
    }
    let email_blank = email.trim().is_empty();
    let password_blank = password.is_empty();
    match (email_blank, password_blank) {
        (true, true) => Ok(Signup::NameOnly {
            full_name: full_name.to_owned(),
        }),
        (false, false) => {
            let email = normalize_email(email).map_err(|message| (AuthField::Email, message))?;
            let strength = password_strength(password);
            if !strength.accepted() {
                return Err((AuthField::Password, strength.label().into()));
            }
            Ok(Signup::WithPassword {
                email,
                password: password.to_owned(),
                full_name: full_name.to_owned(),
            })
        }
        (false, true) => Err((
            AuthField::Password,
            "Add a password with that email, or leave both blank.".into(),
        )),
        (true, false) => Err((
            AuthField::Email,
            "Add an email address with that password, or leave both blank.".into(),
        )),
    }
}

/// Length-first scoring (NIST SP 800-63B): long passphrases beat short noise,
/// while repetitive low-diversity strings still warn the person live.
pub fn password_strength(password: &str) -> PasswordStrength {
    let chars = password.chars().count();
    if chars < MIN_PASSWORD_CHARS {
        return PasswordStrength::TooShort;
    }
    let mut unique = std::collections::BTreeSet::new();
    for ch in password.chars() {
        unique.insert(ch);
    }
    if unique.len() < 5 {
        return PasswordStrength::Weak;
    }
    if chars >= 20 {
        PasswordStrength::Strong
    } else {
        PasswordStrength::Good
    }
}

/// Up to two initials from a name, falling back to the email's first letter.
pub fn initials(full_name: &str, email: &str) -> String {
    let mut words = full_name.split_whitespace();
    let first = words.next();
    let last = words.next_back();
    let letters: String = [first, last]
        .into_iter()
        .flatten()
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if letters.is_empty() {
        email
            .chars()
            .next()
            .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect())
    } else {
        letters
    }
}

/// What the person's browser sent back to the loopback listener (RFC 8252 §7.3).
#[derive(Clone, PartialEq, Eq)]
pub enum OauthCallback {
    Granted { code: String, state: String },
    Denied { reason: String, state: String },
}

impl std::fmt::Debug for OauthCallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Granted { .. } => f.write_str("Granted { … }"),
            Self::Denied { .. } => f.write_str("Denied { … }"),
        }
    }
}

/// Parses the request line of the browser's `GET` against the loopback listener,
/// e.g. `GET /callback?code=4%2F0Af…&state=xyz HTTP/1.1`. Returns `None` for
/// anything that is not the expected callback (favicons, probes, other paths).
pub fn parse_oauth_redirect(request_line: &str) -> Option<OauthCallback> {
    let target = request_line.strip_prefix("GET ")?.split(' ').next()?;
    let query = target.strip_prefix("/callback?")?;
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let slot = match key {
            "code" => &mut code,
            "state" => &mut state,
            "error" => &mut error,
            _ => continue,
        };
        if slot.replace(percent_decode(value)).is_some() {
            return Some(OauthCallback::Denied {
                reason: "duplicate_parameter".to_owned(),
                state: String::new(),
            });
        }
    }
    if let Some(reason) = error {
        return Some(OauthCallback::Denied {
            reason,
            state: state.unwrap_or_default(),
        });
    }
    match (code, state) {
        (Some(code), Some(state)) if !code.is_empty() && !state.is_empty() => {
            Some(OauthCallback::Granted { code, state })
        }
        _ => Some(OauthCallback::Denied {
            reason: "invalid_response".to_owned(),
            state: String::new(),
        }),
    }
}

/// Percent-decodes a query value (`+` as space). Invalid escapes pass through.
pub fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = bytes.get(i + 1..i + 3).and_then(|h| {
                    std::str::from_utf8(h)
                        .ok()
                        .and_then(|h| u8::from_str_radix(h, 16).ok())
                });
                if let Some(byte) = hex {
                    out.push(byte);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Compares the returned `state` with the expected one without leaking length
/// or position through timing (RFC 8252 §8.9 CSRF protection).
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// A request from the UI about signing in. All fields arrive raw; the runtime
/// validates and never echoes passwords back.
#[derive(Clone, PartialEq, Eq)]
pub enum AuthCommand {
    StartAdvancedSignIn(crate::advanced_signin::SignInSetup),
    RestoreAdvancedSignIn(crate::advanced_signin::SignInSetup),
    ForgetAdvancedSignIn(crate::advanced_signin::SignInSetup),
    StartProjectSignIn {
        setup: crate::advanced_signin::SignInSetup,
        credentials: crate::advanced_signin::SignInCredentials,
    },
    RecoverAdvancedSignIn {
        setup: crate::advanced_signin::SignInSetup,
        email: String,
    },
    VerifyAdvancedSignIn {
        code: String,
    },
    CancelAdvancedSignIn,
    Server(crate::server::ServerCommand),
    /// Load persisted accounts and restore a saved session.
    Load,
    CreateAccount {
        email: String,
        password: String,
        full_name: String,
    },
    SignIn {
        email: String,
        password: String,
    },
    /// Reopen only a name-only account; never bypass password or Google sign-in.
    ContinueLocalProfile {
        account_id: String,
    },
    /// Open the workspace with no account. The visit is remembered until sign-out.
    ContinueAsGuest,
    /// Open the Google consent page in the browser and await the loopback redirect.
    StartGoogleSignIn,
    /// Ask the desktop to open the current attempt in the default browser.
    OpenGoogleSignInPage,
    /// Abandon a waiting Google flow (closes the loopback listener).
    CancelGoogleSignIn,
    /// Change the password of the currently signed-in local password account.
    ChangePassword {
        current_password: String,
        new_password: String,
    },
    /// Add an email and password to a name-only local account.
    SetPassword {
        email: String,
        new_password: String,
    },
    /// Rename the currently signed-in local account.
    RenameAccount {
        full_name: String,
    },
    /// Remove a saved local account (requires password when password-protected).
    DeleteAccount {
        account_id: String,
        password: Option<String>,
    },
    SignOut,
}

impl std::fmt::Debug for AuthCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StartProjectSignIn { .. } => f.write_str("StartProjectSignIn { … }"),
            Self::RecoverAdvancedSignIn { .. } => f.write_str("RecoverAdvancedSignIn { … }"),
            Self::VerifyAdvancedSignIn { .. } => f.write_str("VerifyAdvancedSignIn { … }"),
            Self::ForgetAdvancedSignIn(_) => f.write_str("ForgetAdvancedSignIn { … }"),
            Self::RestoreAdvancedSignIn(_) => f.write_str("RestoreAdvancedSignIn { … }"),
            Self::StartAdvancedSignIn(_) => f.write_str("StartAdvancedSignIn { … }"),
            Self::CancelAdvancedSignIn => f.write_str("CancelAdvancedSignIn"),
            Self::Server(command) => f.debug_tuple("Server").field(command).finish(),
            Self::CreateAccount { .. } => f.write_str("CreateAccount { … }"),
            Self::SignIn { .. } => f.write_str("SignIn { … }"),
            Self::Load => f.write_str("Load"),
            Self::ContinueLocalProfile { .. } => f.write_str("ContinueLocalProfile { … }"),
            Self::ContinueAsGuest => f.write_str("ContinueAsGuest"),
            Self::OpenGoogleSignInPage => f.write_str("OpenGoogleSignInPage"),
            Self::StartGoogleSignIn => f.write_str("StartGoogleSignIn"),
            Self::CancelGoogleSignIn => f.write_str("CancelGoogleSignIn"),
            Self::ChangePassword { .. } => f.write_str("ChangePassword { … }"),
            Self::SetPassword { .. } => f.write_str("SetPassword { … }"),
            Self::RenameAccount { .. } => f.write_str("RenameAccount { … }"),
            Self::DeleteAccount { .. } => f.write_str("DeleteAccount { … }"),
            Self::SignOut => f.write_str("SignOut"),
        }
    }
}

/// Where a sign-in problem belongs, so the form can point at the right field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthField {
    Email,
    Password,
    FullName,
    General,
}

/// A notification from the runtime about sign-in state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthEvent {
    AdvancedSignInProgress(crate::advanced_signin::SignInProgress),
    AdvancedSetup(Option<crate::advanced_signin::SignInSetup>),
    AdvancedRecoverySent {
        message: String,
    },
    AdvancedSignedOut {
        message: String,
    },
    Server(crate::server::ServerState),
    /// Public names and IDs only, restricted to accounts created without credentials.
    LocalProfiles(Vec<LocalProfile>),
    /// Startup answer to [`AuthCommand::Load`].
    Loaded {
        session: Option<AuthSession>,
        has_accounts: bool,
        /// Whether Google Sign-In is configured (a client ID exists).
        google_ready: bool,
    },
    /// Work started; the form shows progress and disables double submits.
    Submitting,
    SignedIn {
        session: AuthSession,
        new_account: bool,
    },
    /// The consent page is ready; the UI opens `auth_url` in the browser and
    /// waits for the loopback redirect.
    GoogleSignInStarted {
        auth_url: String,
    },
    GoogleSignInCancelled,
    /// Confirmation of a local account setting update (rename, password change, removal).
    AccountUpdated {
        session: Option<AuthSession>,
        message: String,
    },
    SignedOut,
    Failed {
        field: AuthField,
        message: String,
    },
}

/// Where the sign-in flow stands, folded by [`AuthState::apply`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AuthPhase {
    /// Nothing reported yet (startup, or tests without an auth runtime).
    #[default]
    Unknown,
    SignedOut,
    Submitting,
    /// Browser open, loopback listener waiting for Google's redirect. The URL
    /// stays available so people can copy it if the browser failed to open.
    WaitingForGoogle {
        auth_url: String,
    },
    SignedIn(AuthSession),
}

/// Sign-in state as the UI sees it. Pure; fold events with [`AuthState::apply`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthState {
    pub notice: Option<String>,
    pub advanced_progress: Option<crate::advanced_signin::SignInProgress>,
    pub server: crate::server::ServerState,
    pub phase: AuthPhase,
    pub error: Option<(AuthField, String)>,
    pub has_accounts: bool,
    pub google_ready: bool,
    /// True when a saved Advanced Sign-In setup exists (so the Login screen can surface it after restart).
    pub has_saved_advanced_setup: bool,
    pub local_profiles: Vec<LocalProfile>,
}

impl AuthState {
    /// First-run signup and an explicitly requested additional account share one form.
    pub fn creating_account(&self, requested: bool) -> bool {
        !matches!(self.phase, AuthPhase::Unknown) && (requested || !self.has_accounts)
    }

    pub fn apply(&mut self, event: &AuthEvent) {
        match event {
            AuthEvent::AdvancedSetup(setup) => {
                self.has_saved_advanced_setup = setup.is_some();
            }
            AuthEvent::AdvancedRecoverySent { message }
            | AuthEvent::AdvancedSignedOut { message } => {
                self.phase = AuthPhase::SignedOut;
                self.error = None;
                self.advanced_progress = None;
                self.notice = Some(message.clone());
            }
            AuthEvent::AdvancedSignInProgress(progress) => {
                self.advanced_progress = Some(progress.clone());
                self.error = None;
                self.phase = AuthPhase::Submitting;
            }
            AuthEvent::Server(state) => self.server.clone_from(state),
            AuthEvent::LocalProfiles(profiles) => self.local_profiles.clone_from(profiles),
            AuthEvent::Loaded {
                session,
                has_accounts,
                google_ready,
            } => {
                self.has_accounts = *has_accounts;
                self.google_ready = *google_ready;
                self.error = None;
                self.notice = None;
                self.advanced_progress = None;
                self.phase = match session {
                    Some(session) => AuthPhase::SignedIn(session.clone()),
                    None => AuthPhase::SignedOut,
                };
            }
            AuthEvent::Submitting => {
                self.notice = None;
                self.advanced_progress = None;
                self.error = None;
                self.phase = AuthPhase::Submitting;
            }
            AuthEvent::SignedIn {
                session,
                new_account,
            } => {
                // A guest visit does not create an account. An existing account
                // list stays as the last Loaded event reported it.
                if *new_account || !session.is_guest() {
                    self.has_accounts = true;
                }
                self.error = None;
                self.notice = None;
                self.advanced_progress = None;
                self.phase = AuthPhase::SignedIn(session.clone());
            }
            AuthEvent::AccountUpdated { session, message } => {
                self.error = None;
                self.notice = Some(message.clone());
                if let Some(updated) = session {
                    self.phase = AuthPhase::SignedIn(updated.clone());
                }
            }
            AuthEvent::GoogleSignInStarted { auth_url } => {
                self.error = None;
                self.phase = AuthPhase::WaitingForGoogle {
                    auth_url: auth_url.clone(),
                };
            }
            AuthEvent::GoogleSignInCancelled => {
                if matches!(self.phase, AuthPhase::WaitingForGoogle { .. }) {
                    self.phase = AuthPhase::SignedOut;
                }
            }
            AuthEvent::SignedOut => {
                self.notice = None;
                self.advanced_progress = None;
                self.error = None;
                self.phase = AuthPhase::SignedOut;
            }
            AuthEvent::Failed { field, message } => {
                self.advanced_progress = None;
                if !matches!(self.phase, AuthPhase::SignedIn(_)) {
                    self.phase = AuthPhase::SignedOut;
                }
                self.error = Some((*field, message.clone()));
            }
        }
    }

    pub fn session(&self) -> Option<&AuthSession> {
        match &self.phase {
            AuthPhase::SignedIn(session) => Some(session),
            AuthPhase::Unknown
            | AuthPhase::SignedOut
            | AuthPhase::Submitting
            | AuthPhase::WaitingForGoogle { .. } => None,
        }
    }

    pub fn is_signed_in(&self) -> bool {
        self.session().is_some()
    }

    /// True while a submit or the Google hand-off is in flight.
    pub fn busy(&self) -> bool {
        matches!(
            self.phase,
            AuthPhase::Submitting | AuthPhase::WaitingForGoogle { .. }
        )
    }
}

/// The page the browser shows after the loopback redirect, so people know to
/// come back to the app. Plain inline HTML: no assets, no scripts.
pub fn callback_page(success: bool) -> String {
    let (title, detail) = if success {
        (
            "You're signed in",
            "Sovra is ready. You can close this tab and return to the app.",
        )
    } else {
        (
            "Sign-in didn't finish",
            "You can close this tab and try again from the Sovra app.",
        )
    };
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title} · Sovra</title></head>\
         <body style=\"font-family:system-ui,sans-serif;display:flex;align-items:center;\
         justify-content:center;height:100vh;margin:0;background:#101014;color:#f4f4f6\">\
         <div style=\"text-align:center;max-width:26rem;padding:2rem\">\
         <h1 style=\"font-size:1.4rem;margin-bottom:.5rem\">{title}</h1>\
         <p style=\"opacity:.75;line-height:1.5\">{detail}</p></div></body></html>"
    );
    format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Referrer-Policy: no-referrer\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_do_not_debug_passwords() {
        let secret = "never-print-this-password";
        let signup = signup_choice("Sam", "sam@example.com", secret).expect("valid signup");
        assert!(!format!("{signup:?}").contains(secret));
        for command in [
            AuthCommand::SignIn {
                email: "sam@example.com".into(),
                password: secret.into(),
            },
            AuthCommand::CreateAccount {
                email: "sam@example.com".into(),
                password: secret.into(),
                full_name: "Sam".into(),
            },
        ] {
            assert!(!format!("{command:?}").contains(secret));
        }
    }

    #[test]
    fn a_guest_visit_is_not_an_account() {
        let session = AuthSession::guest(Timestamp(4));
        assert!(session.is_guest());
        assert_eq!(session.provider, AuthProvider::Guest);
        assert_eq!(session.account_id, GUEST_ACCOUNT_ID);
        assert_eq!(session.email, "");
        assert_eq!(session.full_name, "Guest");
        let stored = serde_json::to_string(&session).expect("guest session serializes");
        assert!(stored.contains("\"guest\""));
        let restored: AuthSession = serde_json::from_str(&stored).expect("guest session loads");
        assert_eq!(restored, session);

        let mut state = AuthState::default();
        state.apply(&AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: false,
        });
        state.apply(&AuthEvent::SignedIn {
            session: session.clone(),
            new_account: false,
        });
        assert!(state.is_signed_in());
        assert!(!state.has_accounts);
        state.apply(&AuthEvent::SignedOut);
        assert_eq!(state.phase, AuthPhase::SignedOut);
        assert!(state.creating_account(false));

        state.apply(&AuthEvent::Loaded {
            session: None,
            has_accounts: true,
            google_ready: false,
        });
        state.apply(&AuthEvent::SignedIn {
            session,
            new_account: false,
        });
        assert!(state.has_accounts);
    }

    #[test]
    fn signup_is_available_after_the_first_account_without_changing_saved_account_state() {
        let mut state = AuthState::default();
        assert!(!state.creating_account(true));
        state.apply(&AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: false,
        });
        assert!(state.creating_account(false));
        state.apply(&AuthEvent::Loaded {
            session: None,
            has_accounts: true,
            google_ready: false,
        });
        assert!(!state.creating_account(false));
        assert!(state.creating_account(true));
        assert!(state.has_accounts);
    }

    #[test]
    fn local_profiles_never_include_accounts_with_credentials() {
        let mut account = AuthAccount {
            id: "local".into(),
            email: String::new(),
            full_name: "Sam".into(),
            provider: AuthProvider::Password,
            password_phc: None,
            created_at: Timestamp(1),
        };
        let profile = account.local_profile().expect("name-only account");
        let mut state = AuthState::default();
        state.apply(&AuthEvent::LocalProfiles(vec![profile.clone()]));
        assert_eq!(state.local_profiles, vec![profile]);
        assert_eq!(state.phase, AuthPhase::Unknown);
        account.password_phc = Some("hash".into());
        assert!(account.local_profile().is_none());
        account.password_phc = None;
        account.email = "sam@example.com".into();
        assert!(account.local_profile().is_none());
        account.email.clear();
        account.provider = AuthProvider::Google;
        assert!(account.local_profile().is_none());
        state.apply(&AuthEvent::LocalProfiles(Vec::new()));
        assert_eq!(state.local_profiles, Vec::new());
    }

    #[test]
    fn emails_normalize_and_reject_typos() {
        assert_eq!(
            normalize_email("  Barney@Sovra.AI "),
            Ok("barney@sovra.ai".to_owned())
        );
        for bad in [
            "",
            "barney",
            "barney@",
            "@sovra.ai",
            "a@b",
            "a b@c.d",
            "a@@b.c",
        ] {
            assert!(normalize_email(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn signup_requires_a_typed_name_and_keeps_email_and_password_a_pair() {
        assert_eq!(
            signup_choice("  Sam Rivera  ", "", ""),
            Ok(Signup::NameOnly {
                full_name: "Sam Rivera".into(),
            })
        );
        assert!(matches!(
            signup_choice("   ", "sam@example.com", "a longer passphrase"),
            Err((AuthField::FullName, _))
        ));
        assert!(matches!(
            signup_choice("Sam Rivera", "sam@example.com", ""),
            Err((AuthField::Password, _))
        ));
        assert!(matches!(
            signup_choice("Sam Rivera", "", "a longer passphrase"),
            Err((AuthField::Email, _))
        ));
        assert!(matches!(
            signup_choice("Sam Rivera", "sam@example.com", "short"),
            Err((AuthField::Password, _))
        ));
        assert_eq!(
            signup_choice("Sam Rivera", "  Sam@Example.com ", "a longer passphrase"),
            Ok(Signup::WithPassword {
                email: "sam@example.com".into(),
                password: "a longer passphrase".into(),
                full_name: "Sam Rivera".into(),
            })
        );
    }

    #[test]
    fn password_strength_prefers_length() {
        assert_eq!(password_strength("short"), PasswordStrength::TooShort);
        assert!(!password_strength("aaaaaaaa").accepted());
        assert_eq!(
            password_strength("Str0ng-pass!"),
            PasswordStrength::TooShort
        );
        assert_eq!(password_strength("a longer phrase"), PasswordStrength::Good);
        assert!(password_strength("a longer phrase").accepted());
        assert!(password_strength(&"é".repeat(15)).accepted());
        assert!(!password_strength(&"é".repeat(14)).accepted());
        assert_eq!(
            password_strength("correct horse battery staple"),
            PasswordStrength::Strong
        );
        assert_eq!(password_strength("aaaaaaaaaaaaaaa"), PasswordStrength::Weak);
        assert!(password_strength("aaaaaaaaaaaaaaa").accepted());
    }

    #[test]
    fn oauth_redirect_rejects_duplicate_parameters_and_sets_security_headers() {
        assert_eq!(
            parse_oauth_redirect("GET /callback?code=a&code=b&state=s HTTP/1.1"),
            Some(OauthCallback::Denied {
                reason: "duplicate_parameter".to_owned(),
                state: String::new(),
            })
        );
        assert_eq!(
            parse_oauth_redirect("GET /callback?code=a&state=s1&state=s2 HTTP/1.1"),
            Some(OauthCallback::Denied {
                reason: "duplicate_parameter".to_owned(),
                state: String::new(),
            })
        );
        let page = callback_page(true);
        assert!(page.contains("Content-Length:"));
        assert!(page.contains("Cache-Control: no-store"));
        assert!(page.contains("Content-Security-Policy:"));
        assert!(page.contains("Referrer-Policy: no-referrer"));
    }

    #[test]
    fn auth_state_clears_notice_and_advanced_progress_on_sign_in_and_load() {
        let mut state = AuthState::default();
        state.apply(&AuthEvent::AdvancedRecoverySent {
            message: "Recovery sent".into(),
        });
        assert!(state.notice.is_some());
        state.apply(&AuthEvent::SignedIn {
            session: session(),
            new_account: false,
        });
        assert_eq!(state.notice, None);
        assert_eq!(state.advanced_progress, None);
    }

    #[test]
    fn initials_use_first_and_last_word_or_email() {
        assert_eq!(initials("Barney the Jedi", "x@y.z"), "BJ");
        assert_eq!(initials("Barney", "x@y.z"), "B");
        assert_eq!(initials("", "barney@sovra.ai"), "B");
        assert_eq!(initials("", ""), "?");
    }

    #[test]
    fn oauth_redirect_parses_grants_denials_and_noise() {
        assert_eq!(
            parse_oauth_redirect("GET /callback?state=abc&code=4%2F0AfX HTTP/1.1"),
            Some(OauthCallback::Granted {
                code: "4/0AfX".to_owned(),
                state: "abc".to_owned(),
            })
        );
        assert_eq!(
            parse_oauth_redirect("GET /callback?error=access_denied&state=abc HTTP/1.1"),
            Some(OauthCallback::Denied {
                reason: "access_denied".to_owned(),
                state: "abc".to_owned(),
            })
        );
        assert_eq!(
            parse_oauth_redirect("GET /callback?code=&state= HTTP/1.1"),
            Some(OauthCallback::Denied {
                reason: "invalid_response".to_owned(),
                state: String::new(),
            })
        );
        assert_eq!(parse_oauth_redirect("GET /favicon.ico HTTP/1.1"), None);
        assert_eq!(parse_oauth_redirect("POST /callback?code=x HTTP/1.1"), None);
    }

    #[test]
    fn percent_decoding_handles_escapes_plus_and_junk() {
        assert_eq!(percent_decode("a%2Fb+c%20d"), "a/b c d");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn state_comparison_is_exact() {
        assert!(constant_time_str_eq("abc123", "abc123"));
        assert!(!constant_time_str_eq("abc123", "abc124"));
        assert!(!constant_time_str_eq("abc", "abc123"));
        assert!(!constant_time_str_eq("", "a"));
        assert!(constant_time_str_eq("", ""));
    }

    fn session() -> AuthSession {
        AuthSession {
            account_id: "acct-1".into(),
            email: "barney@sovra.ai".into(),
            full_name: "Barney the Jedi".into(),
            provider: AuthProvider::Password,
            signed_in_at: Timestamp(1),
        }
    }

    #[test]
    fn reducer_walks_the_whole_flow() {
        let mut state = AuthState::default();
        assert_eq!(state.phase, AuthPhase::Unknown);

        state.apply(&AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: true,
        });
        assert_eq!(state.phase, AuthPhase::SignedOut);
        assert!(state.google_ready && !state.has_accounts);

        state.apply(&AuthEvent::Submitting);
        assert!(state.busy());
        state.apply(&AuthEvent::Failed {
            field: AuthField::Password,
            message: "Wrong password.".into(),
        });
        assert_eq!(state.phase, AuthPhase::SignedOut);
        assert_eq!(
            state.error,
            Some((AuthField::Password, "Wrong password.".to_owned()))
        );

        state.apply(&AuthEvent::GoogleSignInStarted {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth?x=1".into(),
        });
        assert!(state.busy() && state.error.is_none());
        assert!(
            matches!(&state.phase, AuthPhase::WaitingForGoogle { auth_url } if auth_url.contains("accounts.google.com"))
        );
        state.apply(&AuthEvent::GoogleSignInCancelled);
        assert_eq!(state.phase, AuthPhase::SignedOut);

        state.apply(&AuthEvent::SignedIn {
            session: session(),
            new_account: true,
        });
        assert!(state.is_signed_in() && state.has_accounts);

        state.apply(&AuthEvent::SignedOut);
        assert_eq!(state.phase, AuthPhase::SignedOut);
    }

    #[test]
    fn loaded_session_restores_sign_in_and_debug_redacts_hashes() {
        let mut state = AuthState::default();
        state.apply(&AuthEvent::Loaded {
            session: Some(session()),
            has_accounts: true,
            google_ready: false,
        });
        assert!(state.is_signed_in());

        let account = AuthAccount {
            id: "acct-1".into(),
            email: "barney@sovra.ai".into(),
            full_name: "Barney".into(),
            provider: AuthProvider::Password,
            password_phc: Some("$argon2id$v=19$secret".into()),
            created_at: Timestamp(1),
        };
        let debug = format!("{account:?}");
        assert!(
            !debug.contains("argon2id"),
            "password hash leaked into Debug"
        );
    }
}
