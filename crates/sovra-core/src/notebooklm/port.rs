//! The `NotebookLM` adapter port. `sovra-google` implements it; the runtime drives it.

use super::{
    DesktopClient, NotebookLmAccount, NotebookLmError, NotebookLmRequest, NotebookLmSettings,
};

pub use crate::oauth::{AuthorizationGrant, SignInCanceller};

/// One browser OAuth sign-in attempt with a single-use loopback listener.
pub trait NotebookLmSignIn: Send + std::fmt::Debug {
    fn url(&self) -> &str;
    fn canceller(&self) -> SignInCanceller;
    /// Blocking: waits for the browser redirect or cancellation.
    fn wait(self: Box<Self>) -> Result<AuthorizationGrant, NotebookLmError>;
}

#[async_trait::async_trait]
pub trait NotebookLmConnector: Send + Sync + std::fmt::Debug {
    /// Why `NotebookLM` cannot start sign-in yet, if it cannot. Blocking.
    fn unavailable_reason(&self) -> Option<String>;
    /// The desktop client in force (saved, else env, else baked). Blocking.
    fn desktop_client(&self) -> Option<DesktopClient>;
    /// Saves a desktop client on this computer without affecting consumer Gmail. Blocking.
    fn save_desktop_client(
        &self,
        client_id: &str,
        client_secret: Option<String>,
    ) -> Result<(), NotebookLmError>;
    /// Blocking: loads saved non-secret `NotebookLM` settings.
    fn restore_settings(&self) -> Result<Option<NotebookLmSettings>, NotebookLmError>;
    /// Blocking: stores non-secret `NotebookLM` settings separately from tokens.
    fn save_settings(&self, settings: &NotebookLmSettings) -> Result<(), NotebookLmError>;
    /// Blocking: restores saved `NotebookLM` account metadata from the keychain.
    fn restore(&self) -> Result<Option<NotebookLmAccount>, NotebookLmError>;
    /// Blocking: opens the local loopback listener and builds Google's consent URL.
    fn begin_sign_in(
        &self,
        settings: &NotebookLmSettings,
        login_hint: Option<&str>,
    ) -> Result<Box<dyn NotebookLmSignIn>, NotebookLmError>;
    /// Exchanges the OAuth grant for tokens and reads the signed-in user email/name.
    async fn complete_sign_in(
        &self,
        grant: AuthorizationGrant,
        settings: &NotebookLmSettings,
    ) -> Result<NotebookLmAccount, NotebookLmError>;
    /// Blocking: stores account metadata and tokens in the isolated `NotebookLM` vault entry.
    fn save(&self, account: &NotebookLmAccount) -> Result<(), NotebookLmError>;
    /// Best-effort token revocation on Google's revocation endpoint.
    async fn revoke(&self) -> Result<(), NotebookLmError>;
    /// Blocking: deletes the isolated `NotebookLM` token/account entry from the keychain.
    fn forget(&self) -> Result<(), NotebookLmError>;
    /// Executes one validated API call; responses include prompt-injection framing.
    async fn call(&self, request: NotebookLmRequest) -> Result<serde_json::Value, NotebookLmError>;
}
