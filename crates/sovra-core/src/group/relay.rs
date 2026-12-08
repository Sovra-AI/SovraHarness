//! "Use my own relay": the one network choice a group computer offers.
//!
//! Across the internet, group computers first meet through a relay, a server that
//! passes their already-encrypted traffic along and cannot read it. By default
//! that is n0's public relays. Anyone who runs their own (`packaging/relay`) can
//! point this computer at it instead. The choice is per computer and is kept
//! across restarts; computers on different relays still reach each other,
//! because every link and address names the relay its computer uses.
//!
//! Core only checks and words the choice; the mesh adapter applies it.

use serde::{Deserialize, Serialize};

/// Longest relay address accepted.
pub const MAX_RELAY_CHARS: usize = 256;

/// What this computer keeps about its group network, whichever groups it is in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupNetworkSettings {
    /// The relay to use instead of the default ones, as checked by [`check_relay`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
}

/// Why a typed relay address cannot be used, in words a person can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RelayProblem {
    #[error("That isn't a web address. A relay address looks like https://relay.example.com")]
    NotAnAddress,
    #[error("A relay address must start with https:// so the connection to it is private.")]
    NotPrivate,
    #[error(
        "Leave out the name and password: a relay address is just https:// and the server's name."
    )]
    HasPassword,
    #[error("That relay address is too long. Check it and paste it again.")]
    TooLong,
}

/// Checks what was typed in "Use my own relay". Empty means "use the default
/// relays" (`Ok(None)`); otherwise an `https://` address with a server name and
/// nothing secret in it, written the same way every time (`Ok(Some(..))`).
pub fn check_relay(text: &str) -> Result<Option<String>, RelayProblem> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > MAX_RELAY_CHARS {
        return Err(RelayProblem::TooLong);
    }
    // "relay.example.com" on its own is what people usually paste.
    let with_scheme = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let url = url::Url::parse(&with_scheme).map_err(|_| RelayProblem::NotAnAddress)?;
    if url.scheme() != "https" {
        return Err(RelayProblem::NotPrivate);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(RelayProblem::HasPassword);
    }
    let Some(host) = url.host_str().filter(|host| !host.is_empty()) else {
        return Err(RelayProblem::NotAnAddress);
    };
    if url.query().is_some() || url.fragment().is_some() {
        return Err(RelayProblem::NotAnAddress);
    }
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let path = url.path().trim_end_matches('/');
    Ok(Some(format!("https://{host}{port}{path}/")))
}

/// One line saying which relay this computer uses, for the Groups page.
pub fn relay_summary(relay: Option<&str>) -> String {
    relay.map_or_else(
        || "Using Sovra's standard relays (run by n0). Nothing to set up.".to_owned(),
        |relay| format!("Using your own relay: {relay}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_address_is_checked_and_written_one_way() {
        assert_eq!(check_relay("   "), Ok(None));
        assert_eq!(
            check_relay("relay.example.com"),
            Ok(Some("https://relay.example.com/".into()))
        );
        assert_eq!(
            check_relay(" HTTPS://Relay.Example.com:8443/ "),
            Ok(Some("https://relay.example.com:8443/".into()))
        );
        assert_eq!(
            check_relay("https://example.com/relay/"),
            Ok(Some("https://example.com/relay/".into()))
        );
        assert_eq!(
            check_relay("http://relay.example.com"),
            Err(RelayProblem::NotPrivate)
        );
        assert_eq!(
            check_relay("https://me:secret@relay.example.com"),
            Err(RelayProblem::HasPassword)
        );
        assert_eq!(
            check_relay("https://relay.example.com/?token=1"),
            Err(RelayProblem::NotAnAddress)
        );
        assert_eq!(check_relay("not a relay"), Err(RelayProblem::NotAnAddress));
        assert_eq!(
            check_relay(&format!("https://{}.com", "a".repeat(MAX_RELAY_CHARS))),
            Err(RelayProblem::TooLong)
        );
    }

    #[test]
    fn the_relay_line_says_what_is_in_use_in_plain_words() {
        assert!(relay_summary(None).contains("standard relays"));
        assert_eq!(
            relay_summary(Some("https://relay.example.com/")),
            "Using your own relay: https://relay.example.com/"
        );
    }

    #[test]
    fn settings_without_a_relay_save_as_an_empty_object() {
        let saved = serde_json::to_string(&GroupNetworkSettings::default()).expect("serialises");
        assert_eq!(saved, "{}");
        let back: GroupNetworkSettings = serde_json::from_str("{}").expect("parses");
        assert_eq!(back.relay, None);
    }
}
