//! Isolated Google `NotebookLM` adapter supporting both the Personal Gemini Notebook API
//! (`notebook.googleapis.com/v1`, Public Preview) and Enterprise `NotebookLM`
//! (`discoveryengine.googleapis.com/v1alpha`).
//!
//! Uses separate vault entries from consumer Google (Gmail/Calendar/Drive) so neither
//! sign-in's scopes, project settings, nor revocation affects the other. Reuses the
//! shared loopback/PKCE and OAuth token helpers in [`crate::loopback`] and [`crate::oauth`].

mod api;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use sovra_core::google::{GoogleError, GoogleService, GoogleSignIn};
use sovra_core::notebooklm::{
    AuthorizationGrant, NotebookLmAccount, NotebookLmConnector, NotebookLmError,
    NotebookLmLocation, NotebookLmMode, NotebookLmRequest, NotebookLmSettings, NotebookLmSignIn,
    PERSONAL_SCOPE_RO, PERSONAL_SCOPE_RW, SignInCanceller, project_number_from_client_id,
};

use crate::{ClientConfig, ClientSources, SecretVault};

/// The keychain entry name for the signed-in `NotebookLM` account and refresh token.
pub const NOTEBOOKLM_VAULT_KEY: &str = "connection.notebooklm";

/// The keychain entry name for non-secret `NotebookLM` settings (mode, project, location, flags).
pub const NOTEBOOKLM_SETTINGS_VAULT_KEY: &str = "connection.notebooklm.settings";

/// The keychain entry name for the `NotebookLM` desktop OAuth client. Separate from
/// [`NOTEBOOKLM_VAULT_KEY`] and from consumer Google's `connection.google.client`.
pub const NOTEBOOKLM_CLIENT_VAULT_KEY: &str = "connection.notebooklm.client";

/// What the vault holds for the `NotebookLM` sign-in: refresh token, granted scope, and account.
#[derive(Serialize, Deserialize)]
struct SavedSession {
    refresh_token: String,
    scope: String,
    account: NotebookLmAccount,
}

/// Read-only view of consumer Google's vault entry (`connection.google`) so
/// `NotebookLM` can work immediately when the user already connected Google with
/// the `notebook` scope — without asking them to sign in twice.
#[derive(Deserialize)]
struct GoogleSavedSession {
    refresh_token: String,
    scope: String,
    account: sovra_core::google::GoogleAccount,
}

/// The desktop client saved specifically for `NotebookLM`.
#[derive(Serialize, Deserialize)]
struct SavedDesktopClient {
    client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_secret: Option<String>,
}

/// In-memory sign-in. Access tokens are never persisted.
#[derive(Clone, Default)]
struct Session {
    refresh_token: String,
    scope: String,
    account: NotebookLmAccount,
    access: Option<crate::oauth::AccessToken>,
}

#[derive(Debug)]
struct PendingNotebookLmSignIn(crate::loopback::PendingSignIn);

impl NotebookLmSignIn for PendingNotebookLmSignIn {
    fn url(&self) -> &str {
        GoogleSignIn::url(&self.0)
    }

    fn canceller(&self) -> SignInCanceller {
        GoogleSignIn::canceller(&self.0)
    }

    fn wait(self: Box<Self>) -> Result<AuthorizationGrant, NotebookLmError> {
        Box::new(self.0).wait().map_err(map_google_error)
    }
}

/// Official Google `NotebookLM` adapter implementing [`NotebookLmConnector`].
pub struct NotebookLmAdapter {
    environment: Option<ClientConfig>,
    baked: Option<ClientConfig>,
    vault: Arc<dyn SecretVault>,
    http: reqwest::Client,
    session: Mutex<Option<Session>>,
    /// Serializes concurrent token refreshes so callers share one request to Google.
    refreshing: futures::lock::Mutex<()>,
    #[cfg(test)]
    base_urls: Option<api::BaseUrlsOverride>,
}

impl std::fmt::Debug for NotebookLmAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotebookLmAdapter")
            .field("environment", &self.environment)
            .field("baked", &self.baked)
            .finish_non_exhaustive()
    }
}

impl NotebookLmAdapter {
    pub fn new(
        sources: ClientSources,
        vault: Arc<dyn SecretVault>,
    ) -> Result<Self, NotebookLmError> {
        let http = reqwest::Client::builder()
            .timeout(crate::http::REQUEST_TIMEOUT)
            .read_timeout(crate::http::REQUEST_TIMEOUT)
            .connect_timeout(std::time::Duration::from_secs(10))
            .user_agent(concat!("Sovra/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| {
                NotebookLmError::Failed(
                    "Sovra couldn't prepare its connection to NotebookLM.".into(),
                )
            })?;
        Ok(Self {
            environment: sources.environment,
            baked: sources.baked,
            vault,
            http,
            session: Mutex::new(None),
            refreshing: futures::lock::Mutex::new(()),
            #[cfg(test)]
            base_urls: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_base_urls(mut self, base_urls: api::BaseUrlsOverride) -> Self {
        self.base_urls = Some(base_urls);
        self
    }

    fn saved_client(&self) -> Option<sovra_core::google::DesktopClient> {
        self.read_client_key(NOTEBOOKLM_CLIENT_VAULT_KEY)
            .or_else(|| self.read_client_key(crate::CLIENT_VAULT_KEY))
    }

    fn read_client_key(&self, key: &str) -> Option<sovra_core::google::DesktopClient> {
        let json = match self.vault.get(key) {
            Ok(Some(json)) => json,
            Ok(None) => return None,
            Err(_) => {
                tracing::warn!("could not read saved Google client id for NotebookLM");
                return None;
            }
        };
        if let Ok(saved) = serde_json::from_str::<SavedDesktopClient>(&json) {
            sovra_core::google::normalize_desktop_client(sovra_core::google::DesktopClient {
                client_id: saved.client_id,
                client_secret: saved.client_secret,
            })
        } else {
            // The body can hold the secret, so the warning stays generic.
            tracing::warn!("saved Google client id for NotebookLM was unreadable");
            None
        }
    }

    fn derived_project_id(&self) -> Option<String> {
        self.desktop_client()
            .and_then(|client| project_number_from_client_id(&client.client_id))
    }

    fn restore_from_google(&self) -> Option<Session> {
        let json = self.vault.get(crate::VAULT_KEY).ok().flatten()?;
        let saved: GoogleSavedSession = serde_json::from_str(&json).ok()?;
        let scopes: std::collections::BTreeSet<&str> = saved.scope.split_whitespace().collect();
        let has_scope = scopes.contains(PERSONAL_SCOPE_RW) || scopes.contains(PERSONAL_SCOPE_RO);
        if !has_scope || !saved.account.is_active(GoogleService::NotebookLm) {
            return None;
        }
        let saved_settings = self.restore_settings().ok().flatten().unwrap_or_default();
        let project_id = if saved_settings.project_id.trim().is_empty() {
            self.derived_project_id()?
        } else {
            saved_settings.project_id.trim().to_owned()
        };
        let read_only = !scopes.contains(PERSONAL_SCOPE_RW) || saved_settings.read_only;
        let account = NotebookLmAccount {
            email: saved.account.email,
            name: saved.account.name,
            mode: NotebookLmMode::Personal,
            project_id,
            location: NotebookLmLocation::Global,
            read_only,
            include_drive: false,
            paused: saved_settings.paused,
            via_google: true,
        };
        Some(Session {
            refresh_token: saved.refresh_token,
            scope: saved.scope,
            account,
            access: None,
        })
    }

    fn client_config(&self) -> Result<ClientConfig, NotebookLmError> {
        self.desktop_client()
            .map(|client| ClientConfig {
                client_id: client.client_id,
                client_secret: client.client_secret,
            })
            .ok_or_else(|| {
                NotebookLmError::Failed(sovra_core::notebooklm::DESKTOP_CLIENT_NEEDED.into())
            })
    }

    fn session(&self) -> std::sync::MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn access_token(&self) -> Result<String, NotebookLmError> {
        if let Some(secret) = self.fresh_access()? {
            return Ok(secret);
        }
        let _one_at_a_time = self.refreshing.lock().await;
        if let Some(secret) = self.fresh_access()? {
            return Ok(secret);
        }
        let current = self.session().clone().ok_or_else(signed_out)?;
        let config = self.client_config()?;
        let refreshed = crate::oauth::refresh(&self.http, &config, &current.refresh_token)
            .await
            .map_err(map_google_error)?;
        let secret = refreshed.secret.clone();
        keep_refreshed(&mut self.session(), &current.refresh_token, refreshed);
        Ok(secret)
    }

    fn fresh_access(&self) -> Result<Option<String>, NotebookLmError> {
        let session = self.session();
        let session = session.as_ref().ok_or_else(signed_out)?;
        Ok(session
            .access
            .as_ref()
            .filter(|token| token.is_fresh())
            .map(|token| token.secret.clone()))
    }

    fn expire_access(&self) {
        if let Some(session) = self.session().as_mut() {
            session.access = None;
        }
    }
}

/// Keeps a refreshed access token only if the same `NotebookLM` sign-in is still active.
fn keep_refreshed(
    session: &mut Option<Session>,
    refreshed_for: &str,
    token: crate::oauth::AccessToken,
) {
    if let Some(session) = session.as_mut()
        && session.refresh_token == refreshed_for
    {
        session.access = Some(token);
    }
}

fn as_desktop(config: &ClientConfig) -> Option<sovra_core::google::DesktopClient> {
    sovra_core::google::normalize_desktop_client(sovra_core::google::DesktopClient {
        client_id: config.client_id.clone(),
        client_secret: config.client_secret.clone(),
    })
}

fn signed_out() -> NotebookLmError {
    NotebookLmError::SignInNeeded("Connect NotebookLM on the Connections page first.".into())
}

fn vault_error(_: String) -> NotebookLmError {
    NotebookLmError::Failed("Sovra couldn't reach your computer's password store.".into())
}

fn map_google_error(error: GoogleError) -> NotebookLmError {
    match error {
        GoogleError::SignInNeeded(msg) => NotebookLmError::SignInNeeded(msg),
        GoogleError::Cancelled => NotebookLmError::Cancelled,
        GoogleError::NotAllowed(msg) => NotebookLmError::NotAllowed(msg),
        GoogleError::Failed(msg) => NotebookLmError::Failed(msg),
    }
}

#[async_trait::async_trait]
impl NotebookLmConnector for NotebookLmAdapter {
    fn unavailable_reason(&self) -> Option<String> {
        self.desktop_client()
            .is_none()
            .then(|| sovra_core::notebooklm::DESKTOP_CLIENT_NEEDED.into())
    }

    fn desktop_client(&self) -> Option<sovra_core::google::DesktopClient> {
        sovra_core::google::client_in_force(
            self.saved_client(),
            self.environment.as_ref().and_then(as_desktop),
            self.baked.as_ref().and_then(as_desktop),
        )
    }

    fn save_desktop_client(
        &self,
        client_id: &str,
        client_secret: Option<String>,
    ) -> Result<(), NotebookLmError> {
        let Some(client) =
            sovra_core::google::normalize_desktop_client(sovra_core::google::DesktopClient {
                client_id: client_id.to_owned(),
                client_secret,
            })
        else {
            return Err(NotebookLmError::InvalidInput(
                "Enter the desktop client id from your Google Cloud project.".into(),
            ));
        };
        let json = serde_json::to_string(&SavedDesktopClient {
            client_id: client.client_id,
            client_secret: client.client_secret,
        })
        .map_err(|_| {
            NotebookLmError::Failed("Sovra couldn't save the NotebookLM client id.".into())
        })?;
        self.vault
            .set(NOTEBOOKLM_CLIENT_VAULT_KEY, &json)
            .map_err(vault_error)
    }

    fn restore_settings(&self) -> Result<Option<NotebookLmSettings>, NotebookLmError> {
        let Some(json) = self
            .vault
            .get(NOTEBOOKLM_SETTINGS_VAULT_KEY)
            .map_err(vault_error)?
        else {
            if let Some(project_id) = self.derived_project_id() {
                return Ok(Some(NotebookLmSettings {
                    project_id,
                    ..NotebookLmSettings::default()
                }));
            }
            return Ok(None);
        };
        let Ok(mut settings) = serde_json::from_str::<NotebookLmSettings>(&json) else {
            tracing::warn!("saved NotebookLM settings were unreadable; using defaults");
            return Ok(None);
        };
        settings = settings.trimmed();
        if settings.project_id.is_empty()
            && let Some(project_id) = self.derived_project_id()
        {
            settings.project_id = project_id;
        }
        Ok(Some(settings))
    }

    fn save_settings(&self, settings: &NotebookLmSettings) -> Result<(), NotebookLmError> {
        let trimmed = settings.clone().trimmed();
        trimmed.validate()?;
        let json = serde_json::to_string(&trimmed).map_err(|_| {
            NotebookLmError::Failed("Sovra couldn't save your NotebookLM settings.".into())
        })?;
        self.vault
            .set(NOTEBOOKLM_SETTINGS_VAULT_KEY, &json)
            .map_err(vault_error)
    }

    fn restore(&self) -> Result<Option<NotebookLmAccount>, NotebookLmError> {
        if let Some(json) = self.vault.get(NOTEBOOKLM_VAULT_KEY).map_err(vault_error)? {
            if let Ok(saved) = serde_json::from_str::<SavedSession>(&json) {
                let mut account = saved.account.clone();
                account.via_google = false;
                *self.session() = Some(Session {
                    refresh_token: saved.refresh_token,
                    scope: saved.scope,
                    account: account.clone(),
                    access: None,
                });
                return Ok(Some(account));
            }
            tracing::warn!("saved NotebookLM sign-in was unreadable; signing out");
        }
        if let Some(google_session) = self.restore_from_google() {
            let account = google_session.account.clone();
            *self.session() = Some(google_session);
            return Ok(Some(account));
        }
        *self.session() = None;
        Ok(None)
    }

    fn begin_sign_in(
        &self,
        settings: &NotebookLmSettings,
        login_hint: Option<&str>,
    ) -> Result<Box<dyn NotebookLmSignIn>, NotebookLmError> {
        if let Some(reason) = self.unavailable_reason() {
            return Err(NotebookLmError::Failed(reason));
        }
        let trimmed = settings.clone().trimmed();
        sovra_core::notebooklm::validate_project_id(&trimmed.project_id)?;
        let scopes = sovra_core::notebooklm::scopes_for(&trimmed);
        let config = self.client_config()?;
        let pending = crate::loopback::PendingSignIn::open(&config.client_id, &scopes, login_hint)
            .map_err(map_google_error)?;
        Ok(Box::new(PendingNotebookLmSignIn(pending)))
    }

    async fn complete_sign_in(
        &self,
        grant: AuthorizationGrant,
        settings: &NotebookLmSettings,
    ) -> Result<NotebookLmAccount, NotebookLmError> {
        let trimmed = settings.clone().trimmed();
        sovra_core::notebooklm::validate_project_id(&trimmed.project_id)?;
        let config = self.client_config()?;
        let tokens = crate::oauth::exchange(&self.http, &config, &grant)
            .await
            .map_err(map_google_error)?;
        let profile = crate::oauth::profile(&self.http, &tokens.access.secret)
            .await
            .map_err(map_google_error)?;
        let previous = self.session().clone();
        let refresh_token = tokens
            .refresh_token
            .or_else(|| previous.map(|p| p.refresh_token))
            .ok_or_else(|| {
                NotebookLmError::Failed(
                    "Google didn't let Sovra stay signed in to NotebookLM. Please try again."
                        .into(),
                )
            })?;
        let granted: std::collections::BTreeSet<&str> = tokens.scope.split_whitespace().collect();
        let has_required_scope = match trimmed.mode {
            NotebookLmMode::Personal => {
                if trimmed.read_only {
                    granted.contains(PERSONAL_SCOPE_RW) || granted.contains(PERSONAL_SCOPE_RO)
                } else {
                    granted.contains(PERSONAL_SCOPE_RW)
                }
            }
            NotebookLmMode::Enterprise => {
                granted.contains(sovra_core::notebooklm::ENTERPRISE_SCOPE)
            }
        };
        if !has_required_scope {
            return Err(NotebookLmError::NotAllowed(
                "Google didn't grant NotebookLM permission on the sign-in screen. Press Sign in again and tick the NotebookLM permission box.".into(),
            ));
        }
        let account = NotebookLmAccount {
            email: profile.email,
            name: profile.name,
            mode: trimmed.mode,
            project_id: trimmed.project_id,
            location: trimmed.location,
            read_only: trimmed.read_only,
            include_drive: trimmed.include_drive,
            paused: trimmed.paused,
            via_google: false,
        };
        *self.session() = Some(Session {
            refresh_token,
            scope: tokens.scope,
            account: account.clone(),
            access: Some(tokens.access),
        });
        Ok(account)
    }

    fn save(&self, account: &NotebookLmAccount) -> Result<(), NotebookLmError> {
        let session = {
            let mut guard = self.session();
            let current = guard.as_mut().ok_or_else(signed_out)?;
            current.account = account.clone();
            current.clone()
        };
        if session.account.via_google {
            // Reused Google sign-in lives under `connection.google`; non-secret flags
            // (such as `paused`) are stored in `connection.notebooklm.settings`.
            return Ok(());
        }
        let saved = SavedSession {
            refresh_token: session.refresh_token,
            scope: session.scope,
            account: account.clone(),
        };
        let json = serde_json::to_string(&saved).map_err(|_| {
            NotebookLmError::Failed("Sovra couldn't save your NotebookLM sign-in.".into())
        })?;
        self.vault
            .set(NOTEBOOKLM_VAULT_KEY, &json)
            .map_err(vault_error)
    }

    async fn revoke(&self) -> Result<(), NotebookLmError> {
        let Some(session) = self.session().clone() else {
            return Ok(());
        };
        if session.account.via_google {
            // Never revoke consumer Google's token when disconnecting NotebookLM.
            return Ok(());
        }
        crate::oauth::revoke(&self.http, &session.refresh_token)
            .await
            .map_err(map_google_error)
    }

    fn forget(&self) -> Result<(), NotebookLmError> {
        let was_via_google = self
            .session()
            .as_ref()
            .is_some_and(|session| session.account.via_google);
        *self.session() = None;
        if was_via_google {
            return Ok(());
        }
        // Account entry only. Settings and desktop client remain for the next sign-in.
        self.vault.delete(NOTEBOOKLM_VAULT_KEY).map_err(vault_error)
    }

    async fn call(&self, request: NotebookLmRequest) -> Result<serde_json::Value, NotebookLmError> {
        let account = self
            .session()
            .as_ref()
            .ok_or_else(signed_out)?
            .account
            .clone();

        if account.read_only && !request.is_read_only() {
            return Err(NotebookLmError::NotAllowed(
                "NotebookLM is connected in read-only mode. Turn off read-only in Connections and sign in again to make changes.".into(),
            ));
        }

        sovra_core::notebooklm::validate_project_id(&account.project_id)?;
        request.validate(account.mode)?;

        #[cfg(test)]
        let base_urls = self.base_urls.as_ref();
        #[cfg(not(test))]
        let base_urls = None;

        let token = self.access_token().await?;
        match api::call(&self.http, &token, &account, &request, base_urls).await {
            Err(api::ApiError::Unauthorized) => {
                self.expire_access();
                let token = self.access_token().await?;
                api::call(&self.http, &token, &account, &request, base_urls)
                    .await
                    .map_err(api::ApiError::into_notebooklm)
            }
            other => other.map_err(api::ApiError::into_notebooklm),
        }
    }
}
