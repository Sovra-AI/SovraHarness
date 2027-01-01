//! Versioned JSON wire data shared with the future phone app.

use serde::{Deserialize, Serialize};

use crate::{
    development::UiRequest,
    group::{DeviceId, PeerAddress},
};

use super::{InvitationSecret, PROTOCOL_VERSION};

// A 64 KiB workspace state is JSON inside its bridge message inside this envelope.
// Leave room for escaping; native UI requests retain their narrower own limits.
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
// Fits a QR byte payload at the encoder's default medium error correction.
const MAX_TICKET_BYTES: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteRequest {
    pub version: u16,
    pub operation: RemoteOperation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RemoteOperation {
    Pair {
        secret: InvitationSecret,
        name: String,
    },
    Hello {},
    /// Revoke only the authenticated peer. An explicit connection close acknowledges it.
    Disconnect {},
    Control {
        /// Random 32-byte values serialized as 64 hex digits, like endpoint IDs.
        generation: DeviceId,
        session: DeviceId,
        /// Monotonically increasing within the connection, starting at 1.
        sequence: u32,
        /// Returned by Inspect. Required for mutations, omitted for reads.
        revision: Option<String>,
        request: UiRequest,
    },
    /// A read of this computer's records (chats, messages, schedules, skills) that
    /// does not go through the window. Same session and sequence rules as Control.
    Data {
        generation: DeviceId,
        session: DeviceId,
        sequence: u32,
        query: super::DataQuery,
    },
    /// A paired phone's local sandbox, owned by this authenticated connection.
    Workspace {
        generation: DeviceId,
        session: DeviceId,
        sequence: u32,
        request: super::WorkspaceOperation,
    },
    /// Something for one coding agent, by its id in the `agents` read: an answer, a
    /// message, stop, open or a new one. Never replayed, like a control.
    Agent {
        generation: DeviceId,
        session: DeviceId,
        sequence: u32,
        request: super::AgentOperation,
    },
    /// Something to do with workflows, by the names in the workflow reads: try, run,
    /// stop, turn on or off, answer, approve a plan. Never replayed, like a control.
    Workflow {
        generation: DeviceId,
        session: DeviceId,
        sequence: u32,
        /// One press of the person's. The same one again is the same act, done once.
        press: super::Press,
        request: Box<super::WorkflowOperation>,
    },
    /// Controls for a deep-research run while its Plan Review card is open.
    /// Never replayed, like a control.
    Research {
        generation: DeviceId,
        session: DeviceId,
        sequence: u32,
        request: Box<ResearchOperation>,
    },
}

/// Feature flag advertised in `Ready::features` when the computer supports
/// interactive deep-research plan review controls from a paired phone.
pub const RESEARCH_FEATURE: &str = "research";

/// Phone-initiated action on a deep-research run in Plan Review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResearchOperation {
    Pause {
        session_id: String,
        run_id: String,
    },
    Start {
        session_id: String,
        run_id: String,
        config: crate::ResearchLaunchConfig,
    },
    Regenerate {
        session_id: String,
        run_id: String,
        config: crate::ResearchLaunchConfig,
    },
    Cancel {
        session_id: String,
        run_id: String,
    },
}

impl ResearchOperation {
    /// Rejects empty or oversized ids so malformed requests never reach the runtime.
    pub fn validate(&self) -> Result<(), WireError> {
        let (session_id, run_id) = match self {
            Self::Pause { session_id, run_id }
            | Self::Start {
                session_id, run_id, ..
            }
            | Self::Regenerate {
                session_id, run_id, ..
            }
            | Self::Cancel { session_id, run_id } => (session_id, run_id),
        };
        let valid_id = |id: &str| {
            !id.trim().is_empty() && id.len() <= 160 && !id.chars().any(char::is_control)
        };
        if !valid_id(session_id) || !valid_id(run_id) {
            return Err(WireError);
        }
        Ok(())
    }

    /// Converts a validated phone operation into the canonical desktop command.
    #[must_use]
    pub fn into_command(self) -> crate::ResearchCommand {
        match self {
            Self::Pause { session_id, run_id } => {
                crate::ResearchCommand::PauseCountdown { session_id, run_id }
            }
            Self::Start {
                session_id,
                run_id,
                config,
            } => crate::ResearchCommand::StartNow {
                session_id,
                run_id,
                config,
            },
            Self::Regenerate {
                session_id,
                run_id,
                config,
            } => crate::ResearchCommand::RegeneratePlan {
                session_id,
                run_id,
                config,
            },
            Self::Cancel { session_id, run_id } => {
                crate::ResearchCommand::Cancel { session_id, run_id }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Disabled,
    UnsupportedVersion,
    NotPaired,
    InvalidInvitation,
    InvalidRequest,
    StaleSession,
    StaleObservation,
    Busy,
    StorageUnavailable,
    OutcomeUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum RemoteResponse {
    Paired {},
    Ready {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        computer_name: Option<String>,
        version: u16,
        generation: DeviceId,
        session: DeviceId,
        max_request_bytes: usize,
        max_response_bytes: usize,
        /// Where this computer can be reached right now: its key, the relay it is on and
        /// its direct addresses, in pairing-code order. A phone that saves these after
        /// every Hello follows the computer to a new network without any lookup service.
        address: PeerAddress,
        /// What this computer can be asked beyond the first version of the protocol,
        /// by name ([`super::WORKFLOWS_FEATURE`]). A phone passes over a name it does
        /// not know, and tells the person to update Sovra when one it needs is missing.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        features: Vec<String>,
    },
    Result {
        value: serde_json::Value,
    },
    Error {
        code: ErrorCode,
        message: String,
        /// More about the refusal, for phones that know to look. Left out when there
        /// is nothing more, so a refusal reads exactly as it always did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<ErrorDetail>,
    },
}

/// What a refusal adds to its code. Every field is optional and new ones may come:
/// a phone reads the ones it knows and ignores the rest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// The request needed Sovra's window and the window is closed. Access is still
    /// on and the agents still run: only the screen cannot be shown or pressed.
    /// [`ErrorCode::Disabled`] without this means access was revoked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_closed: bool,
}

impl ErrorDetail {
    pub const WINDOW_CLOSED: Self = Self {
        window_closed: true,
    };
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("This phone invitation is invalid or uses an unsupported version.")]
pub struct WireError;

/// QR payload. Debug redacts the secret through `InvitationSecret`; the encoded
/// link itself is a credential and must never enter logs or persisted history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingTicket {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub computer_name: String,
    pub version: u16,
    pub address: PeerAddress,
    pub secret: InvitationSecret,
}

/// How likely a phone is to reach this computer at `address`, best first. A pairing code
/// has room for only some addresses, so the ones left out are the least useful.
fn address_rank(address: &str) -> u8 {
    use std::net::IpAddr;
    let Ok(address) = address.parse::<std::net::SocketAddr>() else {
        return u8::MAX;
    };
    match address.ip() {
        IpAddr::V4(ip) if ip.is_loopback() || ip.is_unspecified() => 6,
        IpAddr::V4(ip) if ip.is_link_local() => 5,
        // 172.16.0.0/12 is where container bridges live by default; a home or office
        // network is nearly always 192.168.x.x or 10.x.x.x.
        IpAddr::V4(ip) if ip.is_private() && ip.octets()[0] == 172 => 4,
        IpAddr::V4(ip) if ip.is_private() => 0,
        IpAddr::V4(_) => 1,
        IpAddr::V6(ip) if ip.is_loopback() || ip.is_unspecified() => 6,
        IpAddr::V6(ip) if ip.segments()[0] & 0xffc0 == 0xfe80 => 5,
        IpAddr::V6(ip) if ip.segments()[0] & 0xfe00 == 0xfc00 => 3,
        IpAddr::V6(_) => 2,
    }
}

impl PairingTicket {
    /// The most network addresses a pairing code carries.
    pub const MAX_ADDRS: usize = 16;

    /// Keeps the addresses a phone is most likely to reach, at most [`Self::MAX_ADDRS`]:
    /// the home or office network first, then public addresses, then IPv6, with
    /// container bridges, link-local and loopback addresses the first to go. Whoever
    /// builds a ticket calls this; [`Self::decode`] stays strict about what arrives.
    pub fn fit_addresses(addrs: &mut Vec<String>) {
        let mut seen = std::collections::BTreeSet::new();
        addrs.retain(|address| seen.insert(address.clone()));
        // Stable: within one kind the endpoint's own order is kept.
        addrs.sort_by_key(|address| address_rank(address));
        addrs.truncate(Self::MAX_ADDRS);
    }

    pub fn encode(&self) -> Result<String, WireError> {
        self.validate()?;
        let payload = serde_json::to_string(self).map_err(|_| WireError)?;
        let mut link = url::Url::parse("sovra://remote-control").map_err(|_| WireError)?;
        link.query_pairs_mut().append_pair("ticket", &payload);
        let link: String = link.into();
        if link.len() > MAX_TICKET_BYTES {
            return Err(WireError);
        }
        Ok(link)
    }

    pub fn decode(link: &str) -> Result<Self, WireError> {
        if link.len() > MAX_TICKET_BYTES {
            return Err(WireError);
        }
        let url = url::Url::parse(link).map_err(|_| WireError)?;
        if url.scheme() != "sovra"
            || url.host_str() != Some("remote-control")
            || !url.path().is_empty()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return Err(WireError);
        }
        let mut pairs = url.query_pairs();
        let (key, payload) = pairs.next().ok_or(WireError)?;
        if key != "ticket" || pairs.next().is_some() {
            return Err(WireError);
        }
        let ticket: Self = serde_json::from_str(&payload).map_err(|_| WireError)?;
        ticket.validate()?;
        Ok(ticket)
    }

    fn validate(&self) -> Result<(), WireError> {
        if !self.computer_name.is_empty() {
            super::validate_name(&self.computer_name).map_err(|_| WireError)?;
        }
        if self.version != PROTOCOL_VERSION || self.address.addrs.len() > Self::MAX_ADDRS {
            return Err(WireError);
        }
        for address in &self.address.addrs {
            if address.parse::<std::net::SocketAddr>().is_err() {
                return Err(WireError);
            }
        }
        if let Some(relay) = &self.address.relay {
            if relay.len() > 2048 {
                return Err(WireError);
            }
            let relay = url::Url::parse(relay).map_err(|_| WireError)?;
            if relay.scheme() != "https"
                || relay.host_str().is_none()
                || !relay.username().is_empty()
                || relay.password().is_some()
                || relay.fragment().is_some()
                || relay.query().is_some()
            {
                return Err(WireError);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_mobile_fixtures_match_the_wire_schema() {
        for text in [
            include_str!("fixtures/hello-request.json"),
            include_str!("fixtures/disconnect-request.json"),
            include_str!("fixtures/pair-request.json"),
            include_str!("fixtures/inspect-request.json"),
            include_str!("fixtures/attach-photo-request.json"),
            include_str!("fixtures/send-chat-request.json"),
            include_str!("fixtures/send-code-request.json"),
            include_str!("fixtures/data-request.json"),
            include_str!("fixtures/attachment-request.json"),
            include_str!("fixtures/notifications-request.json"),
            include_str!("fixtures/workspace-request.json"),
            include_str!("fixtures/agents-request.json"),
            include_str!("fixtures/agent-answer-request.json"),
            include_str!("fixtures/agent-send-waiting-request.json"),
            include_str!("fixtures/agent-bring-in-request.json"),
            include_str!("fixtures/agent-fit-to-project-request.json"),
            include_str!("fixtures/agent-save-project-changes-request.json"),
            include_str!("fixtures/agent-start-request.json"),
            include_str!("fixtures/agent-open-project-request.json"),
            include_str!("fixtures/folders-request.json"),
            include_str!("fixtures/save-meeting-request.json"),
            include_str!("fixtures/groups-request.json"),
            include_str!("fixtures/library-request.json"),
            include_str!("fixtures/library-item-request.json"),
            include_str!("fixtures/library-link-request.json"),
            include_str!("fixtures/project-chats-request.json"),
            include_str!("fixtures/open-project-chat-request.json"),
            include_str!("fixtures/knowledge-home-request.json"),
            include_str!("fixtures/knowledge-list-request.json"),
            include_str!("fixtures/knowledge-list-people-request.json"),
            include_str!("fixtures/knowledge-item-request.json"),
            include_str!("fixtures/knowledge-search-request.json"),
            include_str!("fixtures/knowledge-change-remember-request.json"),
            include_str!("fixtures/knowledge-change-correct-request.json"),
            include_str!("fixtures/knowledge-change-remove-request.json"),
            include_str!("fixtures/knowledge-change-remembering-request.json"),
            include_str!("fixtures/knowledge-change-decide-request.json"),
            include_str!("fixtures/knowledge-change-read-again-request.json"),
            include_str!("fixtures/knowledge-change-stop-reading-request.json"),
        ] {
            let request: RemoteRequest = serde_json::from_str(text).unwrap();
            assert_eq!(request.version, PROTOCOL_VERSION);
            assert_eq!(
                serde_json::to_value(request).unwrap(),
                serde_json::from_str::<serde_json::Value>(text).unwrap()
            );
        }
        for text in [
            include_str!("fixtures/ready-response.json"),
            include_str!("fixtures/named-ready-response.json"),
            include_str!("fixtures/error-response.json"),
        ] {
            let response: RemoteResponse = serde_json::from_str(text).unwrap();
            assert_eq!(
                serde_json::to_value(response).unwrap(),
                serde_json::from_str::<serde_json::Value>(text).unwrap()
            );
        }
    }

    #[test]
    fn ticket_roundtrip_is_strict_and_debug_hides_secret() {
        let ticket = PairingTicket {
            computer_name: String::new(),
            version: 1,
            address: PeerAddress {
                device: DeviceId([1; 32]),
                relay: Some("https://relay.example/".into()),
                addrs: vec!["127.0.0.1:1234".into()],
            },
            secret: InvitationSecret([2; 32]),
        };
        let link = ticket.encode().unwrap();
        assert_eq!(PairingTicket::decode(&link).unwrap(), ticket);
        let mut named = ticket.clone();
        named.computer_name = "Work & travel".into();
        assert_eq!(
            PairingTicket::decode(&named.encode().unwrap()).unwrap(),
            named
        );
        assert_eq!(
            named.encode().unwrap(),
            include_str!("fixtures/named-pairing-link.txt").trim()
        );
        named.computer_name = "x".repeat(81);
        assert!(named.encode().is_err());
        assert!(!format!("{ticket:?}").contains(&DeviceId([2; 32]).to_hex()));
        for bad in [
            format!("{link}&extra=x"),
            format!("{link}#fragment"),
            link.replace("sovra:", "https:"),
            "x".repeat(MAX_TICKET_BYTES + 1),
        ] {
            assert!(PairingTicket::decode(&bad).is_err());
        }
        let mut bad = ticket;
        bad.version = 2;
        assert!(bad.encode().is_err());
        bad.version = 1;
        bad.address.relay = Some("http://relay.example".into());
        assert!(bad.encode().is_err());
        bad.address.relay = None;
        bad.address.addrs = vec!["not an address".into()];
        assert!(bad.encode().is_err());
    }

    #[test]
    fn a_computer_with_many_network_addresses_still_gets_a_pairing_code() {
        // Ten container bridges, a VPN, and several long IPv6 addresses per adapter.
        let mut addrs: Vec<String> = (0..12)
            .map(|n| format!("172.{}.0.1:54321", 17 + n))
            .collect();
        addrs.push("127.0.0.1:54321".into());
        addrs.push("169.254.10.20:54321".into());
        addrs.extend((0..8).map(|n| format!("[fe80::1234:5678:9abc:{n:04x}]:54321")));
        addrs.extend((0..8).map(|n| format!("[2001:0db8:85a3:1234:5678:8a2e:0370:{n:04x}]:54321")));
        addrs.extend((0..7).map(|n| format!("[fd12:3456:789a:1234:5678:8a2e:0370:{n:04x}]:54321")));
        addrs.push("203.0.113.9:54321".into());
        addrs.push("192.168.1.20:54321".into());
        addrs.push("192.168.1.20:54321".into());
        addrs.push("10.0.0.7:54321".into());
        assert!(addrs.len() >= 40);
        let ticket = |addrs: Vec<String>| PairingTicket {
            computer_name: String::new(),
            version: PROTOCOL_VERSION,
            address: PeerAddress {
                device: DeviceId([7; 32]),
                relay: Some("https://relay.example.com/".into()),
                addrs,
            },
            secret: InvitationSecret([9; 32]),
        };
        assert_eq!(
            ticket(addrs.clone()).encode(),
            Err(WireError),
            "unfitted, this many addresses are refused"
        );

        PairingTicket::fit_addresses(&mut addrs);
        assert_eq!(addrs.len(), PairingTicket::MAX_ADDRS);
        assert_eq!(
            &addrs[..3],
            ["192.168.1.20:54321", "10.0.0.7:54321", "203.0.113.9:54321"],
            "the home network and the public address come first, once each"
        );
        assert!(addrs[3..11].iter().all(|a| a.starts_with("[2001:")));
        assert!(
            !addrs.iter().any(|a| a.starts_with("172.")
                || a.starts_with("127.")
                || a.starts_with("169.254.")
                || a.starts_with("[fe80:")),
            "bridges, loopback and link-local are the first to go: {addrs:?}"
        );
        let link = ticket(addrs.clone()).encode().expect("fits a pairing code");
        assert!(link.len() <= MAX_TICKET_BYTES);
        assert_eq!(PairingTicket::decode(&link), Ok(ticket(addrs)));

        // A short list is left as it is, in its own order within each kind.
        let mut few = vec!["10.0.0.7:1".to_owned(), "192.168.1.20:1".to_owned()];
        PairingTicket::fit_addresses(&mut few);
        assert_eq!(few, ["10.0.0.7:1", "192.168.1.20:1"]);
    }

    #[test]
    fn request_schema_rejects_unknown_commands_and_identity_spoofing() {
        let hello = r#"{"version":1,"operation":{"op":"hello"}}"#;
        let request: RemoteRequest = serde_json::from_str(hello).unwrap();
        assert_eq!(serde_json::to_string(&request).unwrap(), hello);
        for bad in [
            r#"{"version":1,"operation":{"op":"enable"}}"#,
            r#"{"version":1,"operation":{"op":"disconnect","device_id":"spoof"}}"#,
            r#"{"version":1,"operation":{"op":"hello","device_id":"spoof"}}"#,
            r#"{"version":1,"operation":{"op":"hello"},"extra":true}"#,
        ] {
            assert!(serde_json::from_str::<RemoteRequest>(bad).is_err());
        }
        // New versions remain parseable so the runtime can return a typed error.
        assert_eq!(
            serde_json::from_str::<RemoteRequest>(&hello.replace(":1", ":2"))
                .unwrap()
                .version,
            2
        );
    }
}
