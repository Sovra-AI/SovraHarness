use super::*;

const PHONE: DeviceId = DeviceId([1; 32]);
const OTHER: DeviceId = DeviceId([2; 32]);
const GENERATION: [u8; 32] = [3; 32];
const SECRET: InvitationSecret = InvitationSecret([4; 32]);

fn enabled() -> RemoteAccess {
    let mut access = RemoteAccess::default();
    access.enable(GENERATION);
    access
}

fn paired() -> RemoteAccess {
    let mut access = enabled();
    access.invite(&SECRET, 100).unwrap();
    access.pair(1, PHONE, "My phone", &SECRET, 101).unwrap();
    access
}

#[test]
fn computer_labels_follow_ticket_limits_and_allow_reset() {
    assert_eq!(computer_label("  Home ").unwrap(), "Home");
    assert_eq!(computer_label("   ").unwrap(), "");
    assert!(computer_label("Home\n").is_err());
    assert!(computer_label(&"é".repeat(40)).is_ok());
    assert!(computer_label(&"é".repeat(41)).is_err());
}

#[test]
fn identity_generation_and_activation_are_independent_gates() {
    let mut access = paired();
    assert_eq!(access.authorize(1, PHONE, &GENERATION), Ok(()));
    assert_eq!(
        access.authorize(1, OTHER, &GENERATION),
        Err(AccessError::NotPaired)
    );
    assert_eq!(
        access.authorize(2, PHONE, &GENERATION),
        Err(AccessError::UnsupportedVersion)
    );
    assert_eq!(
        access.authorize(1, PHONE, &[8; 32]),
        Err(AccessError::StaleGeneration)
    );
    access.disable();
    assert_eq!(
        access.authorize(1, PHONE, &GENERATION),
        Err(AccessError::Disabled)
    );
    access.enable([8; 32]);
    assert_eq!(
        access.authorize(1, PHONE, &GENERATION),
        Err(AccessError::StaleGeneration)
    );
    assert_eq!(access.authorize(1, PHONE, &[8; 32]), Ok(()));
    access.forget(PHONE);
    assert_eq!(
        access.authorize(1, PHONE, &[8; 32]),
        Err(AccessError::NotPaired)
    );
    assert_eq!(access.phones(), []);
}

#[test]
fn cancelled_code_cannot_pair_a_phone() {
    let mut access = enabled();
    access.invite(&SECRET, 0).unwrap();
    access.cancel_invitation();
    assert_eq!(
        access.pair(1, PHONE, "Test", &SECRET, 1),
        Err(AccessError::InvalidInvitation)
    );
}

#[test]
fn invitation_is_single_use_and_expiry_boundary_is_exclusive() {
    let mut access = enabled();
    let expires = access.invite(&SECRET, 100).unwrap();
    assert_eq!(expires, 100 + PAIRING_LIFETIME_MS);
    assert_eq!(
        access.pair(1, PHONE, "Phone", &SECRET, expires),
        Err(AccessError::InvalidInvitation)
    );
    assert_eq!(access.phones(), []);
    access.invite(&SECRET, expires).unwrap();
    access
        .pair(1, PHONE, "Phone", &SECRET, expires + 1)
        .unwrap();
    assert_eq!(
        access.pair(1, OTHER, "Other", &SECRET, expires + 2),
        Err(AccessError::InvalidInvitation)
    );
    assert_eq!(access.phones().len(), 1);
}

#[test]
fn replacement_and_disable_invalidate_invitations_but_repeated_enable_does_not() {
    let mut access = enabled();
    access.invite(&SECRET, 0).unwrap();
    let replacement = InvitationSecret([5; 32]);
    access.invite(&replacement, 1).unwrap();
    access.enable([9; 32]);
    assert_eq!(access.generation(), Some(GENERATION));
    assert_eq!(
        access.pair(1, PHONE, "Phone", &SECRET, 2),
        Err(AccessError::InvalidInvitation)
    );
    access.pair(1, PHONE, "Phone", &replacement, 2).unwrap();
    access.invite(&SECRET, 3).unwrap();
    access.disable();
    assert_eq!(access.invite(&SECRET, 4), Err(AccessError::Disabled));
    assert_eq!(
        access.pair(1, OTHER, "Other", &SECRET, 4),
        Err(AccessError::Disabled)
    );
    access.enable([9; 32]);
    assert_eq!(
        access.pair(1, OTHER, "Other", &SECRET, 5),
        Err(AccessError::InvalidInvitation)
    );
}

#[test]
fn failed_pairing_does_not_consume_invitation_or_change_allowlist() {
    let mut access = enabled();
    access.invite(&SECRET, 0).unwrap();
    assert_eq!(
        access.pair(2, PHONE, "Phone", &SECRET, 1),
        Err(AccessError::UnsupportedVersion)
    );
    assert_eq!(
        access.pair(1, PHONE, "Phone", &InvitationSecret([0; 32]), 1),
        Err(AccessError::InvalidInvitation)
    );
    for name in [" ".to_owned(), "bad\nname".into(), "é".repeat(41)] {
        assert_eq!(
            access.pair(1, PHONE, &name, &SECRET, 1),
            Err(AccessError::InvalidName)
        );
    }
    assert_eq!(access.phones(), []);
    access.pair(1, PHONE, &"é".repeat(40), &SECRET, 1).unwrap();
    access.invite(&SECRET, 2).unwrap();
    access.pair(1, OTHER, "Other", &SECRET, 3).unwrap();
}

#[test]
fn paired_phone_rescanning_a_valid_code_consumes_it_without_a_duplicate() {
    let mut access = enabled();
    access.invite(&SECRET, 0).unwrap();
    access.pair(1, PHONE, "Phone", &SECRET, 1).unwrap();
    access.invite(&SECRET, 2).unwrap();
    // A phone that forgot this computer locally scans a fresh code: the code closes,
    // so control is not paused until it expires, and the allowlist is unchanged.
    access.pair(1, PHONE, "Renamed", &SECRET, 3).unwrap();
    assert_eq!(access.phones().len(), 1);
    assert_eq!(access.phones()[0].name, "Phone");
    assert_eq!(
        access.pair(1, OTHER, "Other", &SECRET, 4),
        Err(AccessError::InvalidInvitation)
    );
}

#[test]
fn restored_phones_start_disabled_and_corrupt_records_fail_closed() {
    let original = paired();
    let json = serde_json::to_string(original.phones()).unwrap();
    let restored = RemoteAccess::restore(serde_json::from_str(&json).unwrap(), false).unwrap();
    assert_eq!(restored.generation(), None);
    assert_eq!(restored.phones(), original.phones());
    assert_eq!(
        restored.authorize(1, PHONE, &GENERATION),
        Err(AccessError::Disabled)
    );
    let phone = original.phones()[0].clone();
    assert_eq!(
        RemoteAccess::restore(vec![phone.clone(), phone], false).unwrap_err(),
        AccessError::DuplicatePhone
    );
    assert_eq!(
        RemoteAccess::restore(
            vec![PairedPhone {
                device: PHONE,
                name: String::new()
            }],
            false
        )
        .unwrap_err(),
        AccessError::InvalidName
    );
    assert!(serde_json::from_str::<PairedPhone>(r#"{"device":"bad","name":"Phone"}"#).is_err());
}

#[test]
fn capacity_overflow_and_diagnostics_are_bounded() {
    let phones: Vec<_> = (0..8)
        .map(|id| PairedPhone {
            device: DeviceId([id; 32]),
            name: "Phone".into(),
        })
        .collect();
    let mut access = RemoteAccess::restore(phones.clone(), false).unwrap();
    access.enable(GENERATION);
    assert_eq!(access.invite(&SECRET, 0), Err(AccessError::PhoneLimit));
    let mut too_many = phones;
    too_many.push(PairedPhone {
        device: DeviceId([9; 32]),
        name: "Phone".into(),
    });
    assert_eq!(
        RemoteAccess::restore(too_many, false).unwrap_err(),
        AccessError::PhoneLimit
    );
    access.forget(PHONE);
    assert_eq!(
        access.invite(&SECRET, u64::MAX),
        Err(AccessError::InvalidInvitation)
    );
    assert_eq!(format!("{SECRET:?}"), "InvitationSecret([redacted])");
    assert!(!format!("{access:?}").contains("digest"));
}

#[test]
fn uncommitted_candidate_does_not_grant_access() {
    let mut live = enabled();
    live.invite(&SECRET, 0).unwrap();
    let mut candidate = live.clone();
    candidate.pair(1, PHONE, "Phone", &SECRET, 1).unwrap();
    assert_eq!(
        live.authorize(1, PHONE, &GENERATION),
        Err(AccessError::NotPaired)
    );
    assert_eq!(candidate.authorize(1, PHONE, &GENERATION), Ok(()));
    // A storage failure discards the candidate; retrying remains possible.
    live.pair(1, OTHER, "Other", &SECRET, 2).unwrap();
    assert_eq!(
        live.authorize(1, PHONE, &GENERATION),
        Err(AccessError::NotPaired)
    );
}

#[test]
fn pairing_keeps_access_on_across_restarts_until_an_explicit_stop() {
    let mut access = enabled();
    assert!(!access.keep_on());
    assert!(!access.starts_at_launch());
    access.invite(&SECRET, 100).unwrap();
    access.pair(1, PHONE, "My phone", &SECRET, 101).unwrap();
    assert!(access.keep_on());
    assert!(
        access.starts_at_launch(),
        "a paired computer listens from launch"
    );
    // A failure (the runtime disables after one) is not a Stop: the computer comes back.
    access.disable();
    assert!(access.starts_at_launch());
    let restored = RemoteAccess::restore(access.phones().to_vec(), access.keep_on()).unwrap();
    assert!(restored.starts_at_launch());
    assert_eq!(
        restored.generation(),
        None,
        "listening is the runtime's step, with a fresh generation"
    );
    let mut stopped = restored.clone();
    stopped.set_keep_on(false);
    assert!(!stopped.starts_at_launch());
    // Keep-on with no phone has nobody to let in: it would only show a pairing code
    // to an empty room.
    let mut empty = RemoteAccess::default();
    empty.set_keep_on(true);
    assert!(!empty.starts_at_launch());
    let mut forgotten = restored;
    forgotten.forget(PHONE);
    assert!(!forgotten.starts_at_launch());
    assert!(!forgotten.keep_on());
}

#[test]
fn a_closed_window_is_flagged_and_other_refusals_read_as_before() {
    let plain = RemoteResponse::Error {
        code: ErrorCode::Disabled,
        message: "Phone access was revoked or the request expired.".into(),
        detail: None,
    };
    assert_eq!(
        serde_json::to_value(&plain).unwrap(),
        serde_json::json!({
            "status": "error",
            "code": "disabled",
            "message": "Phone access was revoked or the request expired.",
        }),
        "a refusal with nothing to add has no new field"
    );
    let closed = RemoteResponse::Error {
        code: ErrorCode::Disabled,
        message: WINDOW_CLOSED_WORDS.into(),
        detail: Some(ErrorDetail::WINDOW_CLOSED),
    };
    let sent = serde_json::to_value(&closed).unwrap();
    assert_eq!(sent["code"], "disabled", "older phones still know the code");
    assert_eq!(sent["detail"], serde_json::json!({ "window_closed": true }));
    assert_eq!(
        serde_json::from_value::<RemoteResponse>(sent).unwrap(),
        closed
    );
    let published: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/error-window-closed-response.json")).unwrap();
    assert_eq!(
        serde_json::to_value(&closed).unwrap(),
        published,
        "the phone apps test their readers against this file"
    );
    // What a computer without the flag sends still reads.
    let old = serde_json::json!({ "status": "error", "code": "disabled", "message": "x" });
    assert!(matches!(
        serde_json::from_value::<RemoteResponse>(old).unwrap(),
        RemoteResponse::Error { detail: None, .. }
    ));
}

#[test]
fn relay_health_defaults_match_online_status() {
    #[derive(Debug)]
    struct StubEndpoint(Option<bool>);

    #[async_trait::async_trait]
    impl RemoteEndpoint for StubEndpoint {
        fn address(&self) -> crate::group::PeerAddress {
            crate::group::PeerAddress {
                device: DeviceId([0; 32]),
                relay: None,
                addrs: Vec::new(),
            }
        }
        fn online(&self) -> Option<bool> {
            self.0
        }
        async fn accept(&self) -> Result<Box<dyn RemoteHandshake>, crate::group::TransportError> {
            Err(crate::group::TransportError::Closed)
        }
        async fn connect(
            &self,
            _: &crate::group::PeerAddress,
        ) -> Result<std::sync::Arc<dyn RemoteConnection>, crate::group::TransportError> {
            Err(crate::group::TransportError::Closed)
        }
        async fn close(&self) {}
    }

    assert_eq!(StubEndpoint(None).relay_health(), None);
    assert_eq!(
        StubEndpoint(Some(false)).relay_health(),
        Some(RelayHealth {
            total: 1,
            connected: 0,
            primary_connected: false,
        })
    );
    assert_eq!(
        StubEndpoint(Some(true)).relay_health(),
        Some(RelayHealth {
            total: 1,
            connected: 1,
            primary_connected: true,
        })
    );
    assert_eq!(StubEndpoint(Some(true)).network_fingerprint(), None);
}
