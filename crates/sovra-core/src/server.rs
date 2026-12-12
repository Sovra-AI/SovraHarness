//! Optional alpha server sign-in and explicit aggregate stats sharing.
//!
//! A server credential is independent of local identity. Installing a plugin can
//! suggest an address, but only a person's sign-in and send actions authorize IO.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::models::ModelSecret;

/// Canonical server root. Credentials, query parameters and fragments never belong
/// in a saved destination. Relative protocol paths stay below this exact root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerAddress(String);

impl ServerAddress {
    pub fn parse(input: &str) -> Result<Self, String> {
        if input.len() > 2048 {
            return Err("The server address is too long.".into());
        }
        let address =
            crate::mcp::check_service_address(input).map_err(|error| error.text().to_owned())?;
        let mut url =
            Url::parse(&address.url).map_err(|_| "Enter a secure server address.".to_owned())?;
        if url.query().is_some() {
            return Err("Use the server address without a query or access key.".into());
        }
        let path = format!("{}/", url.path().trim_end_matches('/'));
        url.set_path(&path);
        Ok(Self(url.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn session_url(&self) -> String {
        format!("{}v1/session", self.0)
    }

    pub fn stats_url(&self) -> String {
        format!("{}v1/stats", self.0)
    }
}

impl TryFrom<String> for ServerAddress {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ServerAddress> for String {
    fn from(value: ServerAddress) -> Self {
        value.0
    }
}

/// Plugin-defined aggregate counters. The host validates names and bounds before
/// sharing; the enterprise plugin owns collection, rather than core tracking
/// people automatically. No chat text, arbitrary JSON or identifying labels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerStats {
    pub counters: std::collections::BTreeMap<String, u64>,
}

impl ServerStats {
    pub fn validate(&self) -> Result<(), String> {
        if self.counters.is_empty() || self.counters.len() > 32 {
            return Err("Choose between 1 and 32 aggregate counters to share.".into());
        }
        if self.counters.keys().any(|name| {
            name.is_empty()
                || name.len() > 64
                || !name.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'_' | b'.')
                })
        }) {
            return Err("Stats must use short counter names, without personal information.".into());
        }
        Ok(())
    }
}

/// Safe metadata returned by a successful credential check. Never local identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerIdentity {
    pub display_name: String,
}

impl ServerIdentity {
    pub fn validate(&self) -> Result<(), String> {
        if self.display_name.trim().is_empty()
            || self.display_name.len() > 120
            || self.display_name.chars().any(char::is_control)
        {
            return Err("The server returned an unreadable account name.".into());
        }
        Ok(())
    }
}

/// The access key uses the existing redacted secret wrapper. It is never saved
/// with ordinary settings and never sent to a different server after editing.
#[derive(Clone, PartialEq, Eq)]
pub enum ServerCommand {
    /// Prepare a local preview only. A plugin cannot authorize transmission.
    PrepareStats {
        address: Option<ServerAddress>,
        source: String,
        stats: ServerStats,
    },
    Load,
    SignIn {
        address: String,
        access_key: ModelSecret,
    },
    Cancel,
    SignOut,
    /// Explicitly approves this exact snapshot for this exact destination.
    SendStats {
        address: ServerAddress,
        stats: ServerStats,
    },
}

impl std::fmt::Debug for ServerCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignIn { .. } => f.write_str("SignIn { … }"),
            Self::Load => f.write_str("Load"),
            Self::Cancel => f.write_str("Cancel"),
            Self::SignOut => f.write_str("SignOut"),
            Self::PrepareStats { .. } => f.write_str("PrepareStats { … }"),
            Self::SendStats { .. } => f.write_str("SendStats { … }"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerState {
    pub source: Option<String>,
    pub address: Option<ServerAddress>,
    pub identity: Option<ServerIdentity>,
    pub stats: ServerStats,
    pub busy: bool,
    pub message: Option<String>,
}

impl ServerState {
    /// A plugin suggestion alone never creates a signed-in session.
    pub fn may_send(&self, address: &ServerAddress) -> bool {
        !self.busy && self.identity.is_some() && self.address.as_ref() == Some(address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_reject_secrets_and_remote_cleartext() {
        for value in [
            "http://example.com",
            "https://user:secret@example.com",
            "https://example.com/?key=secret",
            "https://example.com/#secret",
            "file:///tmp/server",
            "https://example.com/?",
            "",
        ] {
            assert!(ServerAddress::parse(value).is_err(), "{value}");
        }
        let address = ServerAddress::parse(" https://example.com/team ").expect("secure");
        assert_eq!(address.session_url(), "https://example.com/team/v1/session");
        assert_eq!(address.stats_url(), "https://example.com/team/v1/stats");
        assert!(ServerAddress::parse("http://127.0.0.1:43210").is_ok());
        assert!(serde_json::from_str::<ServerAddress>(r#""http://example.com""#).is_err());
    }

    #[test]
    fn a_suggestion_or_another_destination_has_no_sharing_permission() {
        let address = ServerAddress::parse("https://example.com").expect("secure");
        let mut state = ServerState {
            address: Some(address.clone()),
            ..ServerState::default()
        };
        assert!(!state.may_send(&address));
        state.identity = Some(ServerIdentity {
            display_name: "Sam".into(),
        });
        assert!(state.may_send(&address));
        assert!(
            !state.may_send(&ServerAddress::parse("https://another.example.com").expect("secure"))
        );
        state.busy = true;
        assert!(!state.may_send(&address));
    }

    #[test]
    fn stats_are_bounded_named_counters_without_freeform_values() {
        let stats = ServerStats {
            counters: [("tasks_completed".into(), 2)].into(),
        };
        assert!(stats.validate().is_ok());
        assert!(ServerStats::default().validate().is_err());
        let personal_label = ServerStats {
            counters: [("sam@example.com".into(), 2)].into(),
        };
        assert!(personal_label.validate().is_err());
        assert!(
            serde_json::from_str::<ServerStats>(r#"{"counters":{"prompt":"secret"}}"#).is_err()
        );
        let oversized = ServerStats {
            counters: (0..33).map(|n| (format!("metric_{n}"), 0)).collect(),
        };
        assert!(oversized.validate().is_err());
    }

    #[test]
    fn sign_in_debug_redacts_access_key_and_identity_is_bounded() {
        let command = ServerCommand::SignIn {
            address: "https://example.com".into(),
            access_key: ModelSecret("top-secret-value".into()),
        };
        assert!(!format!("{command:?}").contains("top-secret-value"));
        for display_name in [String::new(), "a".repeat(121), "Sam\nAdmin".into()] {
            assert!(ServerIdentity { display_name }.validate().is_err());
        }
        assert!(
            ServerIdentity {
                display_name: "Sam".into()
            }
            .validate()
            .is_ok()
        );
    }
}
