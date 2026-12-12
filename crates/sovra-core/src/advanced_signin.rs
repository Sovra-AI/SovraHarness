//! Public setup and progress for the independently packaged authentication plugin.
//!
//! Provider discovery, credentials and cryptographic verification belong to the
//! trusted plugin runtime. Only the explicitly redacted native credentials type
//! carries a password; public setup and identity types never contain session tokens.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInProvider {
    #[default]
    Supabase,
    SupabaseProject,
    Firebase,
    Google,
    Entra,
    Oidc,
}

impl SignInProvider {
    pub const ALL: [Self; 6] = [
        Self::SupabaseProject,
        Self::Firebase,
        Self::Supabase,
        Self::Google,
        Self::Entra,
        Self::Oidc,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Supabase => "Supabase OAuth server",
            Self::SupabaseProject => "Supabase project",
            Self::Firebase => "Google Firebase / Identity Platform",
            Self::Google => "Google or Google Workspace",
            Self::Entra => "Microsoft Azure / Entra",
            Self::Oidc => "Another sign-in server",
        }
    }

    pub fn setup_hint(self) -> &'static str {
        match self {
            Self::SupabaseProject => {
                "Copy your project URL and publishable key from your Supabase project’s Connect dialog. Sign in with an account registered in that project."
            }
            Self::Firebase => {
                "Copy the project ID and Web API Key from Firebase → Project settings. Your project must allow email and password sign-in. A tenant ID is optional."
            }
            Self::Supabase => {
                "Copy your project URL and public client ID from Authentication → OAuth Apps. Your project needs its OAuth server enabled."
            }
            Self::Google => {
                "Copy the client ID from Google Cloud → Google Auth Platform → Clients. Choose a Desktop app registration."
            }
            Self::Entra => {
                "Copy Application (client) ID and Directory (tenant) ID from Microsoft Entra → App registrations → Overview."
            }
            Self::Oidc => {
                "Enter the sign-in server address and public client ID supplied by your organisation."
            }
        }
    }

    pub fn is_project(self) -> bool {
        matches!(self, Self::SupabaseProject | Self::Firebase)
    }

    pub fn needs_address(self) -> bool {
        matches!(
            self,
            Self::Supabase | Self::SupabaseProject | Self::Firebase | Self::Oidc
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicrosoftCloud {
    #[default]
    Public,
    Government,
    China,
}

impl MicrosoftCloud {
    pub const ALL: [Self; 3] = [Self::Public, Self::Government, Self::China];

    pub fn label(self) -> &'static str {
        match self {
            Self::Public => "Microsoft public cloud",
            Self::Government => "US Government",
            Self::China => "China (21Vianet)",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignInSetup {
    #[serde(default = "native_profile_name")]
    pub name: String,
    pub provider: SignInProvider,
    pub client_id: String,
    pub address: String,
    pub tenant: String,
    pub cloud: MicrosoftCloud,
}

fn native_profile_name() -> String {
    "work".into()
}

impl Default for SignInSetup {
    fn default() -> Self {
        Self {
            name: native_profile_name(),
            provider: SignInProvider::default(),
            cloud: MicrosoftCloud::default(),
            client_id: String::new(),
            address: String::new(),
            tenant: String::new(),
        }
    }
}

impl std::fmt::Debug for SignInSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A person might paste a secret into a public field by mistake.
        f.debug_struct("SignInSetup")
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

impl SignInSetup {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self
            .name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase)
            || self.name.len() > 32
            || !self
                .name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err("The saved connection name is invalid. Enter a new connection.");
        }
        for value in [&self.client_id, &self.address, &self.tenant] {
            if value.len() > 2048 || value.chars().any(char::is_control) {
                return Err("A connection field is too long or contains unreadable characters.");
            }
        }
        let client = self.client_id.trim();
        if client.is_empty() {
            return Err(match self.provider {
                SignInProvider::SupabaseProject => "Enter the project's publishable key.",
                SignInProvider::Firebase => "Enter the Web API Key from Firebase Project settings.",
                SignInProvider::Supabase
                | SignInProvider::Google
                | SignInProvider::Entra
                | SignInProvider::Oidc => "Enter the application's public client ID.",
            });
        }
        if !self.provider.is_project()
            && ["sb_secret_", "sb_publishable_", "eyJ", "AIza", "-----BEGIN"]
                .iter()
                .any(|prefix| client.starts_with(prefix))
        {
            return Err("Use the public client ID, not an API key, token or private key.");
        }
        if client.starts_with("sb_secret_") || client.contains("-----BEGIN") {
            return Err("Use a public project key, never an administrator or private key.");
        }
        if self.provider.needs_address() && self.address.trim().is_empty() {
            return Err(match self.provider {
                SignInProvider::Firebase => "Enter the project ID from Firebase Project settings.",
                SignInProvider::Supabase | SignInProvider::SupabaseProject => {
                    "Enter your Supabase project URL."
                }
                SignInProvider::Oidc => "Enter your organisation's sign-in server address.",
                SignInProvider::Google | SignInProvider::Entra => "Enter the connection address.",
            });
        }
        if self.provider == SignInProvider::Entra && self.tenant.trim().is_empty() {
            return Err("Enter the Directory (tenant) ID from Microsoft Entra.");
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum SignInProgress {
    Checking,
    Browser { url: String },
    VerificationRequired,
}

impl std::fmt::Debug for SignInProgress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Checking => f.write_str("Checking"),
            Self::VerificationRequired => f.write_str("VerificationRequired"),
            Self::Browser { .. } => f.write_str("Browser { … }"),
        }
    }
}

/// Credentials travel only through the trusted native sign-in channel.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct SignInCredentials {
    pub email: String,
    pub password: String,
}

impl SignInCredentials {
    pub fn validate_email(&self) -> Result<(), &'static str> {
        if !(3..=254).contains(&self.email.len())
            || !self.email.contains('@')
            || self
                .email
                .chars()
                .any(|value| value.is_whitespace() || value.is_control())
        {
            return Err("Enter your project account's email address.");
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        self.validate_email()?;
        if self.password.is_empty() || self.password.len() > 4096 {
            return Err("Enter your project account's password.");
        }
        Ok(())
    }
}

impl std::fmt::Debug for SignInCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignInCredentials { … }")
    }
}

/// Public identity from the bundled trusted runtime, never from workspace JavaScript.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VerifiedSignIn {
    pub account_id: String,
    pub issuer: String,
    pub display_name: String,
    pub email: Option<String>,
    pub expires_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_credentials_are_bounded_and_redacted() {
        let mut credentials = SignInCredentials {
            email: "sam@example.com".into(),
            password: "private-test-password".into(),
        };
        assert!(credentials.validate().is_ok());
        assert!(!format!("{credentials:?}").contains("private-test-password"));
        credentials.password.clear();
        assert!(credentials.validate().is_err());
    }

    #[test]
    fn public_setup_never_formats_pasted_credentials() {
        let setup = SignInSetup {
            client_id: "sb_secret_do-not-log".into(),
            ..Default::default()
        };
        assert!(setup.validate().is_err());
        assert!(!format!("{setup:?}").contains("do-not-log"));
    }

    #[test]
    fn every_provider_has_plain_setup_guidance() {
        for provider in SignInProvider::ALL {
            assert!(!provider.label().is_empty());
            assert!(
                provider.is_project()
                    || provider.setup_hint().contains("client ID")
                    || provider.setup_hint().contains("client) ID")
            );
        }
        for cloud in MicrosoftCloud::ALL {
            assert!(!cloud.label().is_empty());
        }
    }

    #[test]
    fn only_relevant_fields_are_required() {
        let mut setup = SignInSetup {
            provider: SignInProvider::Google,
            client_id: "registered".into(),
            ..Default::default()
        };
        assert!(setup.validate().is_ok());
        setup.provider = SignInProvider::Supabase;
        assert!(setup.validate().is_err());
        setup.address = "https://project.supabase.co".into();
        assert!(setup.validate().is_ok());
        setup.provider = SignInProvider::Entra;
        assert!(setup.validate().is_err());
        setup.tenant = "directory".into();
        assert!(setup.validate().is_ok());
    }
}
