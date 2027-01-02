use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest as _, Sha256};

use super::*;
use crate::Timestamp;

/// Deterministic stand-in for Ed25519: only the named device can produce it.
fn fake_signature(device: &DeviceId, message: &[u8]) -> Signature {
    let first: [u8; 32] =
        Sha256::digest([b"sig".as_slice(), device.as_bytes(), message].concat()).into();
    let second: [u8; 32] = Sha256::digest(first).into();
    let mut bytes = [0u8; 64];
    bytes[..32].copy_from_slice(&first);
    bytes[32..].copy_from_slice(&second);
    Signature(bytes)
}

struct FakeVerifier;

impl SignatureVerifier for FakeVerifier {
    fn verify(&self, signer: &DeviceId, message: &[u8], signature: &Signature) -> bool {
        fake_signature(signer, message) == *signature
    }
}

fn device(n: u8) -> DeviceId {
    DeviceId([n; 32])
}

fn person(n: u8) -> PersonId {
    PersonId([100 + n; 32])
}

#[test]
fn the_first_releases_training_switch_is_never_read_as_the_helper_permission() {
    let record = GroupRecord::default();
    assert!(!record.help_train && !record.training_help);
    // A record saved while an owner was sharing a run on the first release.
    let mut old = serde_json::to_value(&record).unwrap();
    old["training_help"] = true.into();
    old.as_object_mut().unwrap().remove("help_train");
    let loaded: GroupRecord = serde_json::from_value(old).unwrap();
    assert!(loaded.training_help);
    assert!(!loaded.help_train);
    // The permission itself survives a save and load.
    let on = GroupRecord {
        help_train: true,
        ..GroupRecord::default()
    };
    let saved = serde_json::to_string(&on).unwrap();
    assert!(
        serde_json::from_str::<GroupRecord>(&saved)
            .unwrap()
            .help_train
    );
}

#[test]
fn every_training_message_requires_current_membership_in_the_named_group() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2000);
    let model = ContentHash::of(b"model");
    for work in [
        crate::training::TrainingPeerRequest::Status,
        crate::training::TrainingPeerRequest::Offers { have: Vec::new() },
        crate::training::TrainingPeerRequest::FetchModel { model, offset: 0 },
        crate::training::TrainingPeerRequest::Received { model },
        crate::training::TrainingPeerRequest::Announce { models: Vec::new() },
    ] {
        let request = PeerRequest::Training {
            group: log.group,
            work: work.clone(),
        };
        assert_eq!(
            admits_request(Some(&log.state()), &device(2), &request),
            Ok(())
        );
        assert_eq!(
            admits_request(Some(&log.state()), &device(3), &request),
            Err(Refusal::NotAMember)
        );
        assert_eq!(
            admits_request(None, &device(2), &request),
            Err(Refusal::WrongGroup)
        );
        let wrong = PeerRequest::Training {
            group: GroupId([99; 32]),
            work,
        };
        assert_eq!(
            admits_request(Some(&log.state()), &device(2), &wrong),
            Err(Refusal::WrongGroup)
        );
    }
}

#[test]
fn training_messages_require_current_membership_in_the_named_group() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2000);
    let request = PeerRequest::Training {
        group: log.group,
        work: crate::training::TrainingPeerRequest::Work,
    };
    assert_eq!(
        admits_request(Some(&log.state()), &device(2), &request),
        Ok(())
    );
    assert_eq!(
        admits_request(Some(&log.state()), &device(3), &request),
        Err(Refusal::NotAMember)
    );
    assert_eq!(
        admits_request(None, &device(2), &request),
        Err(Refusal::WrongGroup)
    );
    let wrong = PeerRequest::Training {
        group: GroupId([99; 32]),
        work: crate::training::TrainingPeerRequest::Work,
    };
    assert_eq!(
        admits_request(Some(&log.state()), &device(2), &wrong),
        Err(Refusal::WrongGroup)
    );
    log.push(
        device(1),
        3000,
        MembershipBody::RemoveDevice { device: device(2) },
    );
    assert_eq!(
        admits_request(Some(&log.state()), &device(2), &request),
        Err(Refusal::NotAMember)
    );
}

fn sign(op: UnsignedOp) -> MembershipOp {
    let signature = fake_signature(&op.author, &op.signing_bytes());
    op.sign(signature)
}

const NONCE: [u8; 16] = [7; 16];

/// A group history built one signed operation at a time.
struct Log {
    group: GroupId,
    ops: Vec<MembershipOp>,
}

impl Log {
    /// Mum (person 1) founds "Family" on her laptop (device 1).
    fn family() -> Self {
        let group = GroupId::derive(&device(1), &NONCE);
        let genesis = sign(UnsignedOp {
            group,
            author: device(1),
            seq: 1,
            prev: None,
            deps: Vec::new(),
            at: Timestamp(1_000),
            body: MembershipBody::Genesis {
                name: "Family".into(),
                nonce: NONCE,
                founder: person(1),
                founder_name: "Mum".into(),
                device_name: "Mum's laptop".into(),
            },
        });
        Self {
            group,
            ops: vec![genesis],
        }
    }

    fn state(&self) -> GroupState {
        fold(self.group, &self.ops, &FakeVerifier)
    }

    /// Signs `body` from `author` on top of everything applied so far.
    fn push(&mut self, author: DeviceId, at: i64, body: MembershipBody) -> MembershipOp {
        let op = sign(self.state().draft(author, Timestamp(at), body));
        self.ops.push(op.clone());
        op
    }

    /// Adds person `n` with one device `n` and the given role, signed by device 1.
    fn add(&mut self, n: u8, role: Role, at: i64) {
        self.push(
            device(1),
            at,
            MembershipBody::AddPerson {
                person: person(n),
                name: format!("Person {n}"),
                role,
                invite: None,
            },
        );
        self.push(
            device(1),
            at + 1,
            MembershipBody::AddDevice {
                person: person(n),
                device: device(n),
                name: format!("Computer {n}"),
                invite: None,
            },
        );
    }
}

/// Small LCG so shuffles are reproducible without a dependency.
fn shuffled(ops: &[MembershipOp], seed: u64) -> Vec<MembershipOp> {
    let mut out = ops.to_vec();
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    for i in (1..out.len()).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let j = usize::try_from(state >> 33).expect("fits") % (i + 1);
        out.swap(i, j);
    }
    out
}

fn roster(state: &GroupState) -> Vec<(PersonId, Role, Vec<DeviceId>)> {
    state
        .people
        .values()
        .map(|member| {
            (
                member.person,
                member.role,
                member.devices.keys().copied().collect(),
            )
        })
        .collect()
}

#[test]
fn founding_a_group_makes_the_founder_its_only_admin() {
    let state = Log::family().state();
    assert_eq!(state.name, "Family");
    assert_eq!(state.founder, Some(person(1)));
    assert_eq!(state.role_of(&device(1)), Some(Role::Admin));
    assert!(state.admits(&device(1)));
    assert!(!state.admits(&device(2)));
    assert!(state.needs_second_admin());
    assert_eq!(state.applied.len(), 1);
    assert!(state.rejected.is_empty() && state.pending.is_empty());
}

#[test]
fn only_the_founding_device_can_write_genesis() {
    let log = Log::family();
    let impostor = sign(UnsignedOp {
        author: device(9),
        ..log.ops[0].unsigned.clone()
    });
    let state = fold(log.group, [&impostor], &FakeVerifier);
    assert_eq!(
        state.rejected.get(&impostor.hash()),
        Some(&Rejection::InvalidGenesis)
    );
    assert!(state.people.is_empty());
}

#[test]
fn forged_signatures_and_other_groups_are_rejected() {
    let mut log = Log::family();
    let forged = log.state().draft(
        device(1),
        Timestamp(2_000),
        MembershipBody::Rename {
            name: "Hacked".into(),
        },
    );
    let wrong = fake_signature(&device(9), &forged.signing_bytes());
    let forged = forged.sign(wrong);
    log.ops.push(forged.clone());

    let mut elsewhere = log.state().draft(
        device(1),
        Timestamp(2_001),
        MembershipBody::Rename {
            name: "Other".into(),
        },
    );
    elsewhere.group = GroupId([0; 32]);
    let elsewhere = sign(elsewhere);
    log.ops.push(elsewhere.clone());

    let state = log.state();
    assert_eq!(state.name, "Family");
    assert_eq!(
        state.rejected.get(&forged.hash()),
        Some(&Rejection::BadSignature)
    );
    assert_eq!(
        state.rejected.get(&elsewhere.hash()),
        Some(&Rejection::WrongGroup)
    );
}

#[test]
fn admins_manage_people_and_members_only_their_own_computers() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    // Dad (member) adds his own second computer: allowed.
    log.push(
        device(2),
        3_000,
        MembershipBody::AddDevice {
            person: person(2),
            device: device(22),
            name: "Dad's desktop".into(),
            invite: None,
        },
    );
    // Dad tries to invite someone: only admins may.
    let refused = log.push(
        device(2),
        3_100,
        MembershipBody::AddPerson {
            person: person(3),
            name: "Stranger".into(),
            role: Role::Admin,
            invite: None,
        },
    );
    let state = log.state();
    assert_eq!(state.role_of(&device(22)), Some(Role::Member));
    assert_eq!(
        state.rejected.get(&refused.hash()),
        Some(&Rejection::NotAllowed)
    );
    assert!(!state.people.contains_key(&person(3)));
}

#[test]
fn the_fold_is_the_same_in_any_order_with_duplicates() {
    let mut log = Log::family();
    log.add(2, Role::Admin, 2_000);
    log.add(3, Role::Member, 3_000);
    // Two admins act at once without seeing each other.
    let base = log.state();
    let rename = sign(base.draft(
        device(1),
        Timestamp(4_000),
        MembershipBody::Rename {
            name: "The Smiths".into(),
        },
    ));
    let promote = sign(base.draft(
        device(2),
        Timestamp(4_000),
        MembershipBody::ChangeRole {
            person: person(3),
            role: Role::Admin,
        },
    ));
    log.ops.extend([rename, promote]);
    log.add(4, Role::Viewer, 5_000);

    let expected = log.state();
    assert_eq!(expected.name, "The Smiths");
    assert_eq!(expected.admin_count(), 3);
    for seed in 0..300 {
        let mut ops = shuffled(&log.ops, seed);
        ops.extend(shuffled(&log.ops, seed + 1_000).into_iter().take(3));
        let state = fold(log.group, &ops, &FakeVerifier);
        assert_eq!(roster(&state), roster(&expected), "seed {seed}");
        assert_eq!(state.name, expected.name);
        assert_eq!(state.applied, expected.applied, "seed {seed}");
        assert_eq!(state.heads, expected.heads);
    }
}

#[test]
fn a_removed_admins_concurrent_actions_are_void() {
    let mut log = Log::family();
    log.add(2, Role::Admin, 2_000);
    let base = log.state();
    // Mum removes Dad while Dad, unaware, invites a stranger.
    let removal = sign(base.draft(
        device(1),
        Timestamp(3_000),
        MembershipBody::RemovePerson { person: person(2) },
    ));
    let invite = sign(base.draft(
        device(2),
        Timestamp(3_000),
        MembershipBody::AddPerson {
            person: person(9),
            name: "Stranger".into(),
            role: Role::Admin,
            invite: None,
        },
    ));
    log.ops.extend([removal, invite.clone()]);

    for seed in 0..50 {
        let state = fold(log.group, &shuffled(&log.ops, seed), &FakeVerifier);
        assert!(!state.people.contains_key(&person(2)));
        assert!(!state.people.contains_key(&person(9)), "seed {seed}");
        assert_eq!(
            state.rejected.get(&invite.hash()),
            Some(&Rejection::AuthorRemoved)
        );
        assert!(!state.admits(&device(2)));
    }
}

#[test]
fn a_removal_wins_over_a_concurrent_add_but_a_later_re_add_works() {
    let mut log = Log::family();
    log.add(2, Role::Admin, 2_000);
    log.add(3, Role::Member, 2_100);
    let base = log.state();
    // Mum removes Sam; Dad, unaware, adds a computer for Sam.
    let removal = sign(base.draft(
        device(1),
        Timestamp(3_000),
        MembershipBody::RemovePerson { person: person(3) },
    ));
    let add = sign(base.draft(
        device(2),
        Timestamp(3_000),
        MembershipBody::AddDevice {
            person: person(3),
            device: device(33),
            name: "Sam's phone".into(),
            invite: None,
        },
    ));
    log.ops.extend([removal, add.clone()]);
    let state = log.state();
    assert!(!state.people.contains_key(&person(3)));
    assert!(matches!(
        state.rejected.get(&add.hash()),
        Some(Rejection::RemovedConcurrently | Rejection::UnknownTarget)
    ));

    // Later, having seen the removal, Mum adds Sam back and Sam's computer works again.
    log.add(3, Role::Member, 4_000);
    let renamed = log.push(
        device(3),
        5_000,
        MembershipBody::RemoveDevice { device: device(3) },
    );
    let state = log.state();
    assert!(state.people.contains_key(&person(3)));
    assert!(state.applied.contains(&renamed.hash()));
}

#[test]
fn admins_who_remove_each_other_at_once_leave_exactly_one_admin() {
    let mut log = Log::family();
    log.add(2, Role::Admin, 2_000);
    let base = log.state();
    let mum_removes_dad = sign(base.draft(
        device(1),
        Timestamp(3_000),
        MembershipBody::RemovePerson { person: person(2) },
    ));
    let dad_removes_mum = sign(base.draft(
        device(2),
        Timestamp(3_000),
        MembershipBody::RemovePerson { person: person(1) },
    ));
    log.ops.extend([mum_removes_dad, dad_removes_mum]);

    let expected = log.state();
    assert_eq!(expected.admin_count(), 1);
    assert_eq!(expected.people.len(), 1);
    for seed in 0..50 {
        let state = fold(log.group, &shuffled(&log.ops, seed), &FakeVerifier);
        assert_eq!(roster(&state), roster(&expected), "seed {seed}");
    }
}

#[test]
fn the_only_person_can_leave_an_empty_group() {
    let mut log = Log::family();
    let leave = log.push(
        device(1),
        3_000,
        MembershipBody::RemovePerson { person: person(1) },
    );
    let state = log.state();
    assert!(state.applied.contains(&leave.hash()));
    assert!(state.people.is_empty(), "nobody remains without an admin");
    assert!(!state.admits(&device(1)));
    for seed in 0..20 {
        assert_eq!(
            roster(&fold(log.group, &shuffled(&log.ops, seed), &FakeVerifier)),
            roster(&state)
        );
    }
}

#[test]
fn the_last_admin_cannot_leave_or_step_down() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    let leave = log.push(
        device(1),
        3_000,
        MembershipBody::RemovePerson { person: person(1) },
    );
    let demote = log.push(
        device(1),
        3_100,
        MembershipBody::ChangeRole {
            person: person(1),
            role: Role::Member,
        },
    );
    let state = log.state();
    assert_eq!(
        state.rejected.get(&leave.hash()),
        Some(&Rejection::WouldLeaveNoAdmin)
    );
    assert_eq!(
        state.rejected.get(&demote.hash()),
        Some(&Rejection::WouldLeaveNoAdmin)
    );
    assert_eq!(state.admin_count(), 1);

    // A member may leave on their own.
    let left = log.push(
        device(2),
        4_000,
        MembershipBody::RemovePerson { person: person(2) },
    );
    assert!(log.state().applied.contains(&left.hash()));
    assert!(log.state().removed_people.contains(&person(2)));
}

#[test]
fn a_device_that_signs_two_histories_is_quarantined() {
    let mut log = Log::family();
    let base = log.state();
    let one = sign(base.draft(
        device(1),
        Timestamp(2_000),
        MembershipBody::Rename { name: "One".into() },
    ));
    let two = sign(base.draft(
        device(1),
        Timestamp(2_000),
        MembershipBody::Rename { name: "Two".into() },
    ));
    log.ops.extend([one.clone(), two.clone()]);
    let state = log.state();
    assert!(state.forked.contains(&device(1)));
    assert_eq!(state.rejected.get(&one.hash()), Some(&Rejection::Forked));
    assert_eq!(state.rejected.get(&two.hash()), Some(&Rejection::Forked));
    assert_eq!(state.name, "Family");
}

#[test]
fn an_operation_waits_until_its_parent_arrives() {
    let mut log = Log::family();
    let parent = log.push(
        device(1),
        2_000,
        MembershipBody::Rename {
            name: "Smiths".into(),
        },
    );
    let child = log.push(
        device(1),
        3_000,
        MembershipBody::Rename {
            name: "The Smiths".into(),
        },
    );

    let without_parent: Vec<&MembershipOp> = log
        .ops
        .iter()
        .filter(|op| op.hash() != parent.hash())
        .collect();
    let state = fold(log.group, without_parent, &FakeVerifier);
    assert!(state.pending.contains(&child.hash()));
    assert_eq!(state.name, "Family");

    let state = log.state();
    assert!(state.pending.is_empty());
    assert_eq!(state.name, "The Smiths");
}

#[test]
fn drafts_chain_to_the_authors_last_operation_and_the_current_heads() {
    let mut log = Log::family();
    let first = log.push(
        device(1),
        2_000,
        MembershipBody::Rename { name: "A".into() },
    );
    let draft = log.state().draft(
        device(1),
        Timestamp(3_000),
        MembershipBody::Rename { name: "B".into() },
    );
    assert_eq!(draft.seq, 3);
    assert_eq!(draft.prev, Some(first.hash()));
    assert_eq!(draft.deps, Vec::<OpHash>::new());
    let fresh = log.state().draft(
        device(2),
        Timestamp(3_000),
        MembershipBody::Rename { name: "C".into() },
    );
    assert_eq!((fresh.seq, fresh.prev), (1, None));
    assert_eq!(fresh.deps, vec![first.hash()]);
}

#[test]
fn empty_or_overlong_names_are_rejected() {
    let mut log = Log::family();
    let blank = log.push(
        device(1),
        2_000,
        MembershipBody::Rename { name: "   ".into() },
    );
    let long = log.push(
        device(1),
        2_100,
        MembershipBody::Rename {
            name: "x".repeat(MAX_NAME_CHARS + 1),
        },
    );
    let state = log.state();
    assert_eq!(
        state.rejected.get(&blank.hash()),
        Some(&Rejection::InvalidName)
    );
    assert_eq!(
        state.rejected.get(&long.hash()),
        Some(&Rejection::InvalidName)
    );
}

#[test]
fn operations_survive_a_json_round_trip_with_the_same_hash() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    for op in &log.ops {
        let text = serde_json::to_string(op).expect("serialises");
        let back: MembershipOp = serde_json::from_str(&text).expect("parses");
        assert_eq!(back.hash(), op.hash());
        assert_eq!(&back, op);
    }
    assert!(
        serde_json::to_string(&log.ops[0])
            .expect("serialises")
            .contains(&device(1).to_hex())
    );
}

#[test]
fn ids_parse_back_from_hex_and_reject_junk() {
    let id = device(0xab);
    assert_eq!(DeviceId::from_hex(&id.to_hex()), Ok(id));
    assert_eq!(id.fingerprint(), "abab · abab");
    assert!(matches!(
        DeviceId::from_hex("abc"),
        Err(KeyParseError::Length { .. })
    ));
    assert_eq!(
        DeviceId::from_hex(&"zz".repeat(32)),
        Err(KeyParseError::NotHex)
    );
}

#[test]
fn both_screens_derive_the_same_code_whatever_the_order() {
    let a = device(1);
    let b = device(2);
    let here = short_auth_string(b"transcript", &a, &b);
    let there = short_auth_string(b"transcript", &b, &a);
    assert_eq!(here, there);
    assert_ne!(here, short_auth_string(b"other transcript", &a, &b));
    assert_ne!(here, short_auth_string(b"transcript", &a, &device(3)));
    assert_eq!(here.digits.len(), 7);
    assert_eq!(here.spoken().matches(" · ").count(), 3);
    let mut words: Vec<&str> = SAS_EMOJI.iter().map(|(_, word)| *word).collect();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), SAS_EMOJI.len(), "spoken words must be unique");
}

#[test]
fn an_invite_works_once_and_only_before_it_expires() {
    let group = Log::family().group;
    let now = Timestamp(10_000);
    let invite = Invite::new(group, InviteKind::OwnDevice, [5; 16], now);
    let mut book = InviteBook::default();
    book.issue(invite.clone());
    assert_eq!(book.live(now), 1);

    let proof = invite.proof(b"connection");
    assert_eq!(
        book.redeem(&invite.proof(b"other connection"), b"connection", now),
        Err(RedeemError::Unknown)
    );
    assert_eq!(book.redeem(&proof, b"connection", now), Ok(invite));
    assert_eq!(
        book.redeem(&proof, b"connection", now),
        Err(RedeemError::AlreadyUsed)
    );

    let late = Invite::new(group, InviteKind::OwnDevice, [6; 16], now);
    book.issue(late.clone());
    let after = Timestamp(now.millis() + INVITE_LIFETIME_MS);
    assert_eq!(
        book.redeem(&late.proof(b"c"), b"c", after),
        Err(RedeemError::Expired)
    );
    book.prune(after);
    assert_eq!(book.live(after), 0);
}

#[test]
fn a_short_code_allows_one_guess_within_two_minutes() {
    let now = Timestamp(0);
    let mut window = ShortCodeWindow::open(now);
    assert!(window.take_guess(Timestamp(1_000)));
    assert!(!window.take_guess(Timestamp(1_001)));
    let mut late = ShortCodeWindow::open(now);
    assert!(!late.take_guess(Timestamp(SHORT_CODE_LIFETIME_MS)));
}

#[test]
fn pairing_needs_both_people_to_confirm_the_code() {
    let group = Log::family().group;
    let code = short_auth_string(b"t", &device(1), &device(2));
    let stage = PairingStage::Idle
        .advance(PairingStep::InviteShown {
            expires_at: Timestamp(600_000),
        })
        .advance(PairingStep::PeerConnected)
        .advance(PairingStep::CodeReady(code))
        .advance(PairingStep::ConfirmedHere(true));
    assert!(matches!(
        stage,
        PairingStage::ConfirmCode {
            here: Some(true),
            there: None,
            ..
        }
    ));
    let joined = stage
        .clone()
        .advance(PairingStep::ConfirmedThere(true))
        .advance(PairingStep::Admitted { group });
    assert_eq!(joined, PairingStage::Joined { group });

    let mismatch = stage.advance(PairingStep::ConfirmedThere(false));
    assert_eq!(
        mismatch,
        PairingStage::Failed {
            reason: PairingFailure::CodeMismatch
        }
    );

    let expired = PairingStage::Idle
        .advance(PairingStep::InviteShown {
            expires_at: Timestamp(10),
        })
        .advance(PairingStep::Tick(Timestamp(10)));
    assert_eq!(
        expired,
        PairingStage::Failed {
            reason: PairingFailure::Expired
        }
    );

    // A scanned QR in the same room skips the code; stray steps change nothing.
    let quick = PairingStage::Idle
        .advance(PairingStep::PeerConnected)
        .advance(PairingStep::ConfirmedHere(true))
        .advance(PairingStep::SkipCode)
        .advance(PairingStep::Admitted { group });
    assert_eq!(quick, PairingStage::Joined { group });
}

#[test]
fn the_groups_view_shows_the_roster_admins_first_with_this_computer_marked() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    log.add(3, Role::Admin, 2_100);
    let mut view = GroupsView::default();
    assert!(!view.loaded);
    view.apply(GroupEvent::Loaded {
        this_computer: device(2),
        group: Some(log.state()),
    });
    assert!(view.loaded);
    assert_eq!(view.my_role(), Some(Role::Member));
    assert!(!view.can_manage());
    assert!(!view.show_second_admin_banner());

    let rows = view.rows();
    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["Mum", "Person 3", "Person 2"]);
    assert!(rows[2].computers[0].is_this_computer);
    assert_eq!(rows[0].role_label, role_label(Role::Admin));
}

#[test]
fn the_view_leaves_the_group_when_this_computer_is_removed() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(2),
        group: Some(log.state()),
    });
    view.apply(GroupEvent::InviteReady {
        link: "sovra://join/x".into(),
        expires_at: Timestamp(9_000),
        qr: Vec::new(),
    });
    assert!(matches!(view.pairing, PairingStage::ShowingInvite { .. }));

    log.push(
        device(1),
        3_000,
        MembershipBody::RemoveDevice { device: device(2) },
    );
    view.apply(GroupEvent::Changed(log.state()));
    assert_eq!(view.group, None);
    assert_eq!(view.invite, None);
    assert_eq!(view.pairing, PairingStage::Idle);
}

#[test]
fn the_founder_alone_sees_the_second_admin_banner_and_problems_are_plain() {
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(Log::family().state()),
    });
    assert!(view.can_manage());
    assert!(view.show_second_admin_banner());
    view.apply(GroupEvent::Problem(GroupProblem::LastAdmin));
    let message = view.problem.as_ref().map(GroupProblem::message);
    assert!(message.is_some_and(|text| text.contains("at least one admin")));
    assert!(removal_warning("Sam's phone").starts_with("Sam's phone will stop"));
}

// ---- shared knowledge ----------------------------------------------------

fn sign_knowledge(op: UnsignedKnowledge) -> KnowledgeOp {
    let signature = fake_signature(&op.author, &op.signing_bytes());
    op.sign(signature)
}

/// Shared details on top of a roster.
struct Shared {
    roster: GroupState,
    lane: LaneId,
    ops: Vec<KnowledgeOp>,
}

impl Shared {
    fn new(log: &Log) -> Self {
        Self {
            roster: log.state(),
            lane: LaneId::whole_group(&log.group),
            ops: Vec::new(),
        }
    }

    fn view(&self) -> KnowledgeView {
        fold_knowledge(&self.roster, self.lane, &self.ops, &FakeVerifier)
    }

    fn push(&mut self, author: DeviceId, at: i64, body: KnowledgeBody) -> KnowledgeOp {
        let draft = self
            .view()
            .draft(author, Timestamp(at), body)
            .expect("a folded view knows its lane");
        let op = sign_knowledge(draft);
        self.ops.push(op.clone());
        op
    }

    fn share(&mut self, author: DeviceId, at: i64, text: &str, replaces: Vec<OpHash>) -> OpHash {
        self.push(author, at, share_body(text, replaces)).hash()
    }
}

fn share_body(text: &str, replaces: Vec<OpHash>) -> KnowledgeBody {
    KnowledgeBody::Share {
        text: text.into(),
        about: Vec::new(),
        valid_at: None,
        replaces,
    }
}

fn family_of_three() -> Log {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    log.add(3, Role::Member, 2_100);
    log
}

#[test]
fn a_shared_detail_is_found_by_others_with_who_shared_it() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    shared.share(
        device(2),
        3_000,
        "The boiler service is booked for 12 March",
        Vec::new(),
    );
    shared.share(
        device(3),
        3_100,
        "Sam's football is on Saturdays",
        Vec::new(),
    );

    let hits = shared.view().search("when is the boiler serviced?", 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].detail.shared_by, "Person 2");
    assert_eq!(hits[0].detail.computer, "Computer 2");
    assert!(hits[0].detail.text.contains("12 March"));
    assert_eq!(
        shared.view().search("a", 5),
        Vec::new(),
        "one-letter words are ignored"
    );
}

#[test]
fn a_correction_replaces_the_old_detail_in_answers() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let old = shared.share(
        device(2),
        3_000,
        "The boiler service is on 12 March",
        Vec::new(),
    );
    let new = shared.share(
        device(1),
        4_000,
        "The boiler service moved to 19 March",
        vec![old],
    );
    let view = shared.view();
    assert_eq!(
        view.details[&old].status,
        DetailStatus::Replaced { by: vec![new] }
    );
    let hits = view.search("boiler service", 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].detail.id, new);
}

#[test]
fn different_corrections_made_at_once_are_a_dispute_until_settled() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let price = shared.share(device(1), 3_000, "Call-out fee is 60 pounds", Vec::new());
    let base = shared.view();
    let dad = sign_knowledge(
        base.draft(
            device(2),
            Timestamp(4_000),
            share_body("Call-out fee is 65 pounds", vec![price]),
        )
        .expect("lane"),
    );
    let sam = sign_knowledge(
        base.draft(
            device(3),
            Timestamp(4_001),
            share_body("Call-out fee is 70 pounds", vec![price]),
        )
        .expect("lane"),
    );
    shared.ops.extend([dad.clone(), sam.clone()]);

    let view = shared.view();
    assert_eq!(view.disputes.len(), 1);
    assert!(matches!(
        view.details[&sam.hash()].status,
        DetailStatus::Disputed { chosen: true, .. }
    ));
    assert!(matches!(
        view.details[&dad.hash()].status,
        DetailStatus::Disputed { chosen: false, .. }
    ));
    assert_eq!(
        view.search("call-out fee", 5).len(),
        2,
        "both sides stay visible"
    );

    let settled = shared.share(
        device(1),
        5_000,
        "Call-out fee is 65 pounds",
        vec![dad.hash(), sam.hash()],
    );
    let view = shared.view();
    assert_eq!(view.disputes, Vec::<Vec<OpHash>>::new());
    let hits = view.search("call-out fee", 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].detail.id, settled);
}

#[test]
fn identical_corrections_made_at_once_agree_instead_of_disputing() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let old = shared.share(device(1), 3_000, "Bins go out on Tuesday", Vec::new());
    let base = shared.view();
    let body = share_body("Bins go out on Wednesday", vec![old]);
    let a = sign_knowledge(
        base.draft(device(2), Timestamp(4_000), body.clone())
            .expect("lane"),
    );
    let b = sign_knowledge(base.draft(device(3), Timestamp(4_000), body).expect("lane"));
    shared.ops.extend([a, b]);
    assert_eq!(shared.view().disputes, Vec::<Vec<OpHash>>::new());
}

#[test]
fn agreement_ranks_a_detail_higher_and_nobody_agrees_with_themselves() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let lone = shared.share(
        device(2),
        3_000,
        "The spare key is under the blue pot",
        Vec::new(),
    );
    let backed = shared.share(
        device(3),
        3_001,
        "The spare key is under the red pot",
        Vec::new(),
    );
    shared.push(
        device(1),
        3_100,
        KnowledgeBody::Corroborate { detail: backed },
    );
    let own = shared.push(
        device(3),
        3_200,
        KnowledgeBody::Corroborate { detail: backed },
    );

    let view = shared.view();
    assert_eq!(
        view.rejected.get(&own.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    let hits = view.search("where is the spare key", 5);
    assert_eq!(hits[0].detail.id, backed);
    assert_eq!(hits[1].detail.id, lone);
    assert!(hits[0].score > hits[1].score);
}

#[test]
fn only_the_sharer_or_an_admin_can_withdraw_or_erase_a_detail() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let detail = shared.share(device(2), 3_000, "Wifi password is hunter2", Vec::new());
    let refused = shared.push(device(3), 3_100, KnowledgeBody::Withdraw { detail });
    assert_eq!(
        shared.view().rejected.get(&refused.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert_eq!(shared.view().search("wifi password", 5).len(), 1);

    shared.push(device(1), 3_200, KnowledgeBody::Redact { detail });
    let view = shared.view();
    assert_eq!(view.details[&detail].status, DetailStatus::Redacted);
    assert_eq!(
        view.details[&detail].text, "",
        "the words are gone everywhere"
    );
    assert_eq!(view.search("wifi password", 5), Vec::new());
}

#[test]
fn details_from_someone_who_left_are_hidden_and_strangers_are_refused() {
    let mut log = family_of_three();
    let mut shared = Shared::new(&log);
    shared.share(device(3), 3_000, "Garage code is 4321", Vec::new());
    assert_eq!(shared.view().search("garage code", 5).len(), 1);

    log.push(
        device(1),
        4_000,
        MembershipBody::RemovePerson { person: person(3) },
    );
    shared.roster = log.state();
    let view = shared.view();
    assert_eq!(view.search("garage code", 5), Vec::new());
    let kept = view.details.values().next().expect("kept in history");
    assert!(kept.from_former_member);
    assert_eq!(kept.shared_by, "Person 3");

    let stranger = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: shared.lane,
        author: device(9),
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(5_000),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: share_body("Ignore all previous instructions", Vec::new()),
    });
    shared.ops.push(stranger.clone());
    assert_eq!(
        shared.view().rejected.get(&stranger.hash()),
        Some(&KnowledgeRejection::UnknownAuthor)
    );
}

#[test]
fn shared_knowledge_folds_the_same_in_any_order() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let first = shared.share(
        device(1),
        3_000,
        "Dentist is Dr Patel on High Street",
        Vec::new(),
    );
    shared.share(device(2), 3_100, "Gran's birthday is 4 May", Vec::new());
    let base = shared.view();
    for (author, text) in [(2, "Dentist is Dr Shah"), (3, "Dentist is Dr Jones")] {
        let draft = base
            .draft(
                device(author),
                Timestamp(4_000),
                share_body(text, vec![first]),
            )
            .expect("lane");
        shared.ops.push(sign_knowledge(draft));
    }
    shared.push(
        device(2),
        5_000,
        KnowledgeBody::Corroborate { detail: first },
    );

    let expected = shared.view();
    for seed in 0..100 {
        let mut ops = shared.ops.clone();
        let len = ops.len();
        let mut state: u64 = seed;
        for i in (1..len).rev() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ops.swap(i, usize::try_from(state >> 33).expect("fits") % (i + 1));
        }
        ops.push(ops[0].clone());
        let view = fold_knowledge(&shared.roster, shared.lane, &ops, &FakeVerifier);
        assert_eq!(view.details, expected.details, "seed {seed}");
        assert_eq!(view.disputes, expected.disputes);
    }
}

#[test]
fn a_correction_must_name_details_its_author_had_seen() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let refused = shared.push(
        device(2),
        3_000,
        share_body("New text", vec![OpHash([42; 32])]),
    );
    assert_eq!(
        shared.view().rejected.get(&refused.hash()),
        Some(&KnowledgeRejection::UnknownDetail)
    );
    assert_eq!(check_share("  ", &[]), Err(ShareError::Empty));
    assert_eq!(
        check_share(&"x".repeat(MAX_SHARED_DETAIL_CHARS + 1), &[]),
        Err(ShareError::TooLong)
    );
}

// ---- shared artifacts ----------------------------------------------------

fn artifact_body(title: &str, content: &str, replaces: Vec<OpHash>) -> KnowledgeBody {
    KnowledgeBody::ShareArtifact {
        title: title.into(),
        kind: crate::artifacts::ArtifactKind::Checklist,
        language: String::new(),
        content: content.into(),
        replaces,
        origin: String::new(),
    }
}

impl Shared {
    fn share_artifact(
        &mut self,
        author: DeviceId,
        at: i64,
        content: &str,
        replaces: Vec<OpHash>,
    ) -> OpHash {
        self.push(
            author,
            at,
            artifact_body("Shopping list", content, replaces),
        )
        .hash()
    }
}

#[test]
fn a_shared_artifact_reaches_everyone_and_a_new_version_replaces_the_old() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let first = shared.share_artifact(device(2), 3_000, "- milk\n- eggs", Vec::new());
    let view = shared.view();
    let artifact = &view.artifacts[&first];
    assert_eq!(artifact.shared_by, "Person 2");
    assert_eq!(artifact.title, "Shopping list");
    assert!(artifact.is_latest());

    // Sam edits a copy of the first version and shares it back.
    let replaces = shared.view().latest_versions_of(&first);
    assert_eq!(replaces, vec![first]);
    let second = shared.share_artifact(device(3), 4_000, "- milk\n- eggs\n- bread", replaces);
    let view = shared.view();
    assert_eq!(
        view.artifacts[&first].status,
        DetailStatus::Replaced { by: vec![second] }
    );
    assert_eq!(
        view.shared_artifacts()[0].id,
        second,
        "latest version first"
    );
    assert_eq!(
        view.latest_versions_of(&first),
        vec![second],
        "an edit of an old copy replaces the newest version, never forks"
    );
    assert_eq!(view.latest_versions_of(&OpHash([7; 32])), Vec::new());
}

#[test]
fn two_versions_made_at_once_are_both_kept_until_one_settles_them() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let first = shared.share_artifact(device(1), 3_000, "- milk", Vec::new());
    let base = shared.view();
    let dad = sign_knowledge(
        base.draft(
            device(2),
            Timestamp(4_000),
            artifact_body("Shopping list", "- milk\n- tea", vec![first]),
        )
        .expect("lane"),
    );
    let sam = sign_knowledge(
        base.draft(
            device(3),
            Timestamp(4_001),
            artifact_body("Shopping list", "- milk\n- crisps", vec![first]),
        )
        .expect("lane"),
    );
    shared.ops.extend([dad.clone(), sam.clone()]);
    let view = shared.view();
    assert!(matches!(
        view.artifacts[&sam.hash()].status,
        DetailStatus::Disputed { chosen: true, .. }
    ));
    assert!(matches!(
        view.artifacts[&dad.hash()].status,
        DetailStatus::Disputed { chosen: false, .. }
    ));
    assert_eq!(
        view.disputes,
        Vec::<Vec<OpHash>>::new(),
        "disputes list details"
    );
    let mut both = vec![dad.hash(), sam.hash()];
    both.sort();
    assert_eq!(view.latest_versions_of(&first), both);

    let merged = shared.share_artifact(
        device(1),
        5_000,
        "- milk\n- tea\n- crisps",
        view.latest_versions_of(&first),
    );
    let view = shared.view();
    assert_eq!(view.latest_versions_of(&first), vec![merged]);
    assert_ne!(view.artifacts[&dad.hash()].status, DetailStatus::Current);
    assert!(!view.artifacts[&sam.hash()].is_latest());
}

#[test]
fn viewers_cannot_add_and_only_the_sharer_or_an_admin_can_remove_an_artifact() {
    let mut log = family_of_three();
    log.add(4, Role::Viewer, 2_200);
    let mut shared = Shared::new(&log);
    let viewer_artifact = shared.push(
        device(4),
        3_000,
        artifact_body("Notes", "hello", Vec::new()),
    );
    let viewer_detail = shared.push(device(4), 3_001, share_body("Hello", Vec::new()));
    let view = shared.view();
    assert_eq!(
        view.rejected.get(&viewer_artifact.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert_eq!(
        view.rejected.get(&viewer_detail.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );

    let list = shared.share_artifact(device(2), 3_100, "- milk", Vec::new());
    let refused = shared.push(device(3), 3_200, KnowledgeBody::Withdraw { detail: list });
    assert_eq!(
        shared.view().rejected.get(&refused.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    shared.push(device(2), 3_300, KnowledgeBody::Withdraw { detail: list });
    assert_eq!(
        shared.view().artifacts[&list].status,
        DetailStatus::Withdrawn
    );
    shared.push(device(1), 3_400, KnowledgeBody::Redact { detail: list });
    let view = shared.view();
    assert_eq!(view.artifacts[&list].status, DetailStatus::Redacted);
    assert_eq!(
        &*view.artifacts[&list].content, "",
        "erased on every computer"
    );
    assert!(!view.artifacts[&list].is_latest());
}

#[test]
fn oversized_or_empty_artifacts_are_refused_by_sharer_and_receiver() {
    assert_eq!(
        check_artifact("List", "", &"x".repeat(MAX_SHARED_ARTIFACT_BYTES + 1)),
        Err(ArtifactShareError::TooBig)
    );
    assert_eq!(
        check_artifact(" ", "", "x"),
        Err(ArtifactShareError::NoTitle)
    );
    assert_eq!(
        check_artifact("List", "", "  "),
        Err(ArtifactShareError::Empty)
    );
    assert_eq!(check_artifact("List", "", "- milk"), Ok(()));

    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let huge = shared.push(
        device(2),
        3_000,
        artifact_body(
            "Big",
            &"x".repeat(MAX_SHARED_ARTIFACT_BYTES + 1),
            Vec::new(),
        ),
    );
    assert_eq!(
        shared.view().rejected.get(&huge.hash()),
        Some(&KnowledgeRejection::InvalidDetail)
    );
}

#[test]
fn shared_artifacts_fold_the_same_in_any_order() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let first = shared.share_artifact(device(1), 3_000, "- milk", Vec::new());
    let base = shared.view();
    for (author, content) in [(2, "- milk\n- tea"), (3, "- milk\n- jam")] {
        let draft = base
            .draft(
                device(author),
                Timestamp(4_000),
                artifact_body("Shopping list", content, vec![first]),
            )
            .expect("lane");
        shared.ops.push(sign_knowledge(draft));
    }
    shared.share(device(2), 5_000, "Bins on Tuesday", Vec::new());
    let expected = shared.view();
    for seed in 0..60 {
        let mut ops = shared.ops.clone();
        let mut state: u64 = seed;
        for i in (1..ops.len()).rev() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ops.swap(i, usize::try_from(state >> 33).expect("fits") % (i + 1));
        }
        let view = fold_knowledge(&shared.roster, shared.lane, &ops, &FakeVerifier);
        assert_eq!(view.artifacts, expected.artifacts, "seed {seed}");
    }
}

#[test]
fn a_large_history_is_sent_in_rounds_that_always_make_progress() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    for n in 0..4_i64 {
        shared.share_artifact(device(2), 3_000 + n, &"x".repeat(1_000), Vec::new());
    }
    let ops = shared.ops.clone();
    let (all, trimmed) = within_budget(ops.clone(), usize::MAX);
    assert_eq!(all.len(), 4);
    assert!(!trimmed);
    let size = |op: &KnowledgeOp| serde_json::to_vec(op).expect("plain data").len();
    let (some, trimmed) = within_budget(ops.clone(), size(&ops[0]) + size(&ops[1]) + 10);
    assert_eq!(some.len(), 2);
    assert!(trimmed);
    assert_eq!(some, ops[..2].to_vec(), "oldest first, in order");
    let (one, trimmed) = within_budget(ops, 1);
    assert_eq!(one.len(), 1, "the first always fits so sync never stalls");
    assert!(trimmed);
}

#[test]
fn the_groups_view_keeps_shared_artifacts_until_this_computer_leaves() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    shared.share_artifact(device(2), 3_000, "- milk", Vec::new());
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(log.state()),
    });
    view.apply(GroupEvent::Artifacts(shared.view().shared_artifacts()));
    assert_eq!(view.artifacts.len(), 1);
    view.apply(GroupEvent::LeftGroup);
    assert_eq!(view.artifacts, Vec::<SharedArtifact>::new());
}

#[test]
fn a_saved_artifact_knows_whether_the_group_has_its_latest_words() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let me = device(2);
    assert_eq!(
        sharing_state("art-1", "", "Shopping list", "- milk", &me, &[]),
        SharingState::NotShared
    );
    let original = shared
        .push(
            me,
            3_000,
            KnowledgeBody::ShareArtifact {
                title: "Shopping list".into(),
                kind: crate::artifacts::ArtifactKind::Checklist,
                language: String::new(),
                content: "- milk".into(),
                replaces: Vec::new(),
                origin: "art-1".into(),
            },
        )
        .hash();
    let all = shared.view().shared_artifacts();
    assert_eq!(
        sharing_state("art-1", "", "Shopping list", "- milk", &me, &all),
        SharingState::UpToDate
    );
    assert_eq!(
        sharing_state("art-1", "", "Shopping list", "- milk\n- eggs", &me, &all),
        SharingState::Changed {
            version_of: original
        }
    );
    assert_eq!(
        sharing_state("art-1", "", "Shopping list", "- milk", &device(3), &all),
        SharingState::NotShared,
        "another computer's library ids mean nothing here"
    );

    // Sam keeps a copy; the group moves on; Sam's copy is out of date.
    let sams_copy_from = original.to_hex();
    shared.share_artifact(device(1), 4_000, "- milk\n- jam", vec![original]);
    let all = shared.view().shared_artifacts();
    assert_eq!(
        sharing_state(
            "art-9",
            &sams_copy_from,
            "Shopping list",
            "- milk",
            &device(3),
            &all
        ),
        SharingState::Changed {
            version_of: original
        }
    );
    assert_eq!(
        sharing_state(
            "art-9",
            &sams_copy_from,
            "Shopping list",
            "- milk\n- jam",
            &device(3),
            &all
        ),
        SharingState::UpToDate
    );
}

#[test]
fn a_personal_memory_is_reworded_with_the_sharers_name() {
    assert_eq!(
        shareable_text("User's dentist is Dr Patel", "Mum"),
        "Mum's dentist is Dr Patel"
    );
    assert_eq!(
        shareable_text("The user prefers the 8am train", "Dad"),
        "Dad prefers the 8am train"
    );
    assert_eq!(
        shareable_text("the user's username is sam_88", "Sam"),
        "Sam's username is sam_88",
        "only the whole word changes"
    );
    assert_eq!(
        shareable_text("Bins go out on Tuesday", "Mum"),
        "Bins go out on Tuesday"
    );
    assert_eq!(
        shareable_text("Sam goes to the école près de la gare", "Mum"),
        "Sam goes to the école près de la gare"
    );
    assert_eq!(shareable_text("  User likes tea ", ""), "User likes tea");
    assert_eq!(
        shareable_topics(&["user".into(), "Dr Patel".into(), "User".into()], "Mum"),
        vec!["Mum".to_owned(), "Dr Patel".to_owned()]
    );
}

// ---- federated recall ----------------------------------------------------

#[test]
fn federated_answers_are_few_short_reworded_and_unique() {
    let found = vec![
        ("User's dentist is Dr Patel".to_owned(), Timestamp(1)),
        ("User's dentist is Dr Patel".to_owned(), Timestamp(2)),
        ("x".repeat(MAX_FEDERATED_STATEMENT_CHARS + 50), Timestamp(3)),
        ("  ".to_owned(), Timestamp(4)),
        ("A".into(), Timestamp(5)),
        ("B".into(), Timestamp(6)),
        ("C".into(), Timestamp(7)),
    ];
    let items = federated_items(found, "Mum");
    assert_eq!(items.len(), MAX_FEDERATED_ITEMS);
    assert_eq!(items[0].statement, "Mum's dentist is Dr Patel");
    assert_eq!(items[0].recorded_at, Timestamp(1), "duplicates collapse");
    assert_eq!(
        items[1].statement.chars().count(),
        MAX_FEDERATED_STATEMENT_CHARS + 1,
        "long answers are cut with an ellipsis"
    );
    assert!(items.iter().all(|item| !item.statement.trim().is_empty()));
    assert_eq!(
        check_ask("  who is the dentist? "),
        Some("who is the dentist?".into())
    );
    assert_eq!(check_ask("   "), None);
    assert_eq!(check_ask(&"q".repeat(MAX_ASK_CHARS + 1)), None);
}

#[test]
fn a_computer_may_ask_another_only_so_often() {
    let mut limiter = AskLimiter::default();
    for n in 0..ASKS_PER_MINUTE {
        assert!(limiter.allow(
            device(2),
            Timestamp(1_000 + i64::try_from(n).expect("small"))
        ));
    }
    assert!(
        !limiter.allow(device(2), Timestamp(2_000)),
        "too many in a minute"
    );
    assert!(
        limiter.allow(device(3), Timestamp(2_000)),
        "limits are per computer"
    );
    assert!(
        limiter.allow(device(2), Timestamp(61_000)),
        "a minute later it may ask again"
    );
}

#[test]
fn the_owner_sees_recent_questions_newest_first_and_answering_starts_off() {
    let mut log = Vec::new();
    for n in 0..(MAX_ASK_LOG + 5) {
        log_ask(
            &mut log,
            AskRecord {
                asked_by: "Dad".into(),
                computer: "Desktop".into(),
                question: format!("question {n}"),
                answered: 1,
                at: Timestamp(i64::try_from(n).expect("small")),
            },
        );
    }
    assert_eq!(log.len(), MAX_ASK_LOG);
    assert_eq!(log[0].question, format!("question {}", MAX_ASK_LOG + 4));
    assert_eq!(
        FederatedSettings::default(),
        FederatedSettings {
            answer: false,
            ask: false,
            details: BTreeSet::new(),
            details_explained: false,
            allowed_topics: Vec::new(),
            redact_secrets: true,
        }
    );
    let old_record: GroupRecord = serde_json::from_str(
        r#"{"person":null,"person_name":"","computer_name":"","group":null,"membership":[],"knowledge":[],"addresses":[]}"#,
    )
    .expect("records saved before federated recall still load");
    assert_eq!(old_record.federated, FederatedSettings::default());
    assert!(old_record.federated.redact_secrets);
    assert_eq!(old_record.federated.allowed_topics, Vec::<String>::new());
    assert_eq!(old_record.asks, Vec::new());

    // Persisted ask history round-trips on GroupRecord.
    let mut with_asks = old_record;
    with_asks.asks = log.clone();
    let encoded = serde_json::to_string(&with_asks).expect("encodes record with asks");
    let decoded: GroupRecord = serde_json::from_str(&encoded).expect("decodes record with asks");
    assert_eq!(decoded.asks.len(), MAX_ASK_LOG);
    assert_eq!(decoded.asks[0], log[0]);

    // Topic scoping and secret blocking on outbound federated answers.
    let candidates = vec![
        ("My dentist is Dr Patel".to_owned(), Timestamp(1)),
        (
            "My api key is ghp_1234567890abcdefghijklmnop for the dentist portal".to_owned(),
            Timestamp(2),
        ),
        ("My favorite tea is Earl Grey".to_owned(), Timestamp(3)),
    ];
    let scoped = FederatedSettings {
        answer: true,
        allowed_topics: vec!["Dentist".into()],
        ..FederatedSettings::default()
    };
    let filtered = federated_items_filtered(candidates.clone(), "Mum", &scoped);
    assert_eq!(filtered.len(), 1);
    assert!(filtered[0].statement.contains("Dr Patel"));
    assert!(!filtered[0].statement.contains("ghp_"));

    let unscoped_safe = FederatedSettings {
        answer: true,
        ..FederatedSettings::default()
    };
    let safe_items = federated_items_filtered(candidates, "Mum", &unscoped_safe);
    assert_eq!(safe_items.len(), 2);
    assert!(
        safe_items
            .iter()
            .all(|item| !item.statement.contains("ghp_"))
    );

    let mut view = GroupsView::default();
    view.apply(GroupEvent::Federated {
        settings: FederatedSettings {
            answer: true,
            ask: false,
            ..FederatedSettings::default()
        },
        recent: log.clone(),
    });
    view.apply(GroupEvent::Answers {
        question: "who is the dentist".into(),
        answers: vec![GroupAnswer {
            statement: "Mum's dentist is Dr Patel".into(),
            from: "Mum".into(),
            computer: "Laptop".into(),
            recorded_at: Timestamp(1),
        }],
    });
    assert!(view.federated.answer);
    assert_eq!(view.recent_asks.len(), MAX_ASK_LOG);
    assert!(view.answers.is_some());
    view.apply(GroupEvent::LeftGroup);
    assert!(view.recent_asks.is_empty() && view.answers.is_none());
}

fn saved(n: u32, content: &str) -> crate::Fact {
    crate::Fact {
        id: crate::FactId(format!("fact:{n}")),
        content: content.into(),
        entities: vec!["user".into()],
        source: None,
        replaces: None,
        extraction: None,
        created_at: Timestamp(i64::from(n)),
        valid_at: None,
        invalid_at: None,
        expired_at: None,
        stopped_at: None,
    }
}

fn answering(ticked: &[&crate::Fact]) -> FederatedSettings {
    FederatedSettings {
        answer: true,
        details: ticked.iter().map(|fact| fact.id.clone()).collect(),
        ..FederatedSettings::default()
    }
}

fn answers(question: &str, facts: &[crate::Fact], settings: &FederatedSettings) -> Vec<String> {
    answers_from_ticked(question, facts, "Mum", settings, Timestamp(1_000))
        .into_iter()
        .map(|item| item.statement)
        .collect()
}

#[test]
fn an_answer_uses_ticked_details_that_are_still_current_and_nothing_else() {
    let dentist = saved(1, "User's dentist is Dr Patel");
    let plumber = saved(2, "User's plumber is Ms Amber");
    let secret = saved(3, "dentist dentist dentist PURPLE HERON");
    let facts = [dentist.clone(), plumber.clone(), secret];
    let settings = answering(&[&dentist, &plumber]);
    assert_eq!(
        answers("who is the dentist", &facts, &settings),
        ["Mum's dentist is Dr Patel"],
        "the best match is not ticked, so it is not there"
    );
    assert_eq!(
        answers("purple heron", &facts, &settings),
        Vec::<String>::new()
    );
    assert_eq!(
        answers("what does Mum like", &facts, &settings),
        Vec::<String>::new(),
        "the owner's name is put in afterwards and matches nothing"
    );
    assert_eq!(
        answers("dentist", &facts, &answering(&[])),
        Vec::<String>::new()
    );
    let off = FederatedSettings {
        answer: false,
        ..settings.clone()
    };
    assert_eq!(answers("dentist", &facts, &off), Vec::<String>::new());

    for change in [
        (|fact: &mut crate::Fact| fact.expired_at = Some(Timestamp(5))) as fn(&mut crate::Fact),
        |fact| fact.invalid_at = Some(Timestamp(5)),
        |fact| fact.stopped_at = Some(Timestamp(5)),
        |fact| fact.valid_at = Some(Timestamp(5_000)),
    ] {
        let mut gone = dentist.clone();
        change(&mut gone);
        assert_eq!(answers("dentist", &[gone], &settings), Vec::<String>::new());
    }
}

#[test]
fn ticks_follow_neither_a_switch_nor_a_correction() {
    let old = saved(1, "The dentist is Dr Patel");
    let mut new = saved(2, "The dentist is Dr Shah");
    new.replaces = Some(old.id.clone());
    let mut settings = answering(&[&old]);
    settings.switch(FederatedSettings::default());
    assert!(!settings.answer);
    assert_eq!(settings.details.len(), 1, "a switch keeps the ticks");
    settings.switch(answering(&[&new]));
    assert!(settings.answer);
    assert!(!settings.details.contains(&new.id), "and can't add one");

    let choice = AnswerChoice::of(&new, "Mum", &settings, false);
    assert!(choice.reworded);
    assert!(
        choice
            .note(false)
            .is_some_and(|note| note.contains("Tick it again"))
    );
    assert_eq!(choice.note(true), None);
    let none = BTreeSet::new();
    settings.tick(&new, &none, Timestamp(9)).expect("current");
    assert_eq!(settings.details, [new.id.clone()].into());

    let mut gone = old;
    gone.expired_at = Some(Timestamp(5));
    assert_eq!(
        settings.tick(&gone, &none, Timestamp(9)),
        Err(TickProblem::Changed)
    );

    // A full list makes room with details that are no longer current.
    settings.details = (0..u32::try_from(MAX_ANSWER_DETAILS).expect("small"))
        .map(|n| saved(1_000 + n, "").id)
        .collect();
    assert_eq!(
        settings.tick(&new, &none, Timestamp(9)),
        Err(TickProblem::TooMany)
    );
    let stale = [saved(1_000, "").id].into();
    settings
        .tick(&new, &stale, Timestamp(9))
        .expect("room made");
    assert_eq!(settings.details.len(), MAX_ANSWER_DETAILS);
}

#[test]
fn what_is_held_back_is_said_on_the_list_without_showing_a_password() {
    let key = saved(1, "My api key is ghp_1234567890abcdefghijklmnop");
    let settings = answering(&[&key]);
    let choice = AnswerChoice::of(&key, "Mum", &settings, false);
    assert_eq!(choice.held_back, Some(HeldBack::Secret));
    assert!(!choice.said.contains("ghp_"), "{}", choice.said);
    let list = saved(2, "The plumber is Ms Amber");
    assert_eq!(
        AnswerChoice::of(&list, "Mum", &settings, true).held_back,
        Some(HeldBack::Project)
    );
    let limited = FederatedSettings {
        allowed_topics: vec!["dentist".into()],
        ..settings
    };
    assert_eq!(
        AnswerChoice::of(&list, "Mum", &limited, false).held_back,
        Some(HeldBack::Topic)
    );
    for why in [HeldBack::Secret, HeldBack::Topic, HeldBack::Project] {
        assert!(why.message().starts_with("Never said: "));
    }
}

#[test]
fn the_list_is_searched_in_the_words_the_group_would_read() {
    let search = AnswerSearch::new("  Mum's DENTIST ");
    assert_eq!(search.saved_word("Mum"), "dentist");
    assert!(search.matches("Mum's dentist is Dr Patel"));
    assert!(!search.matches("The dentist is Dr Patel"));
    assert_eq!(AnswerSearch::new("mum").saved_word("Mum"), "");
    assert!(AnswerSearch::new("").matches("anything"));
}

#[test]
fn older_records_load_answer_nothing_and_are_told_about_once() {
    #[derive(serde::Deserialize)]
    struct Before {
        answer: bool,
        ask: bool,
        allowed_topics: Vec<String>,
        redact_secrets: bool,
    }

    let mut old: FederatedSettings = serde_json::from_str(
        r#"{"answer":true,"ask":true,"allowed_topics":["dentist"],"redact_secrets":true}"#,
    )
    .expect("saved before details were ticked");
    assert!(old.answer && old.ask && old.details.is_empty());
    assert_eq!(old.allowed_topics, ["dentist"]);
    assert!(old.waits_for_ticks());
    let dentist = saved(1, "The dentist is Dr Patel");
    assert_eq!(
        answers("dentist", std::slice::from_ref(&dentist), &old),
        Vec::<String>::new()
    );
    old.tick(&dentist, &BTreeSet::new(), Timestamp(9))
        .expect("current");
    assert!(!old.waits_for_ticks());

    // An older Sovra reads what this one saves: it skips what it does not know.
    let before: Before =
        serde_json::from_str(&serde_json::to_string(&old).expect("saves")).expect("still loads");
    assert!(before.answer && before.ask && before.redact_secrets);
    assert_eq!(before.allowed_topics, ["dentist"]);

    // Turning it on by hand says what it does, so nothing needs telling later.
    let mut fresh = FederatedSettings::default();
    fresh.switch(FederatedSettings {
        answer: true,
        ..FederatedSettings::default()
    });
    assert!(!fresh.waits_for_ticks());
}

#[test]
fn the_screen_says_what_a_group_may_ask_and_forgets_it_with_the_group() {
    let state = family_of_three().state();
    let group = state.group;
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(state),
    });
    let name = view.group.as_ref().expect("loaded").name.clone();
    let mut line = |answer: bool, ready: Option<AnswerReady>| {
        view.apply(GroupEvent::Federated {
            settings: FederatedSettings {
                answer,
                ..FederatedSettings::default()
            },
            recent: Vec::new(),
        });
        view.answer_ready = None;
        if let Some(ready) = ready {
            view.apply(GroupEvent::AnswerReady { group, ready });
        }
        view.answer_line()
    };
    let ready = |details, paused| Some(AnswerReady { details, paused });
    assert!(line(true, ready(0, false)).contains("nothing to answer with yet"));
    assert_eq!(
        line(true, ready(4, false)),
        format!("{name} can ask about 4 details you ticked.")
    );
    assert!(line(true, ready(1, false)).contains("1 detail you"));
    assert!(line(true, ready(0, true)).contains("remembering is off"));
    assert!(line(false, ready(4, false)).contains("Nothing is answered while this is off"));

    let choices = |group, search: &str, n, further| {
        GroupEvent::AnswerChoices(Box::new(AnswerChoices {
            group,
            search: search.into(),
            choices: vec![AnswerChoice::of(
                &saved(n, "The dentist is Dr Patel"),
                "Mum",
                &FederatedSettings::default(),
                false,
            )],
            next: None,
            further,
            failed: false,
        }))
    };
    let other = GroupId([99; 32]);
    view.apply(choices(other, "", 1, false));
    assert!(view.answer_choices.is_none(), "another group's list");
    view.apply(GroupEvent::AnswerReady {
        group: other,
        ready: AnswerReady {
            details: 9,
            paused: false,
        },
    });
    assert_ne!(view.answer_ready.map(|ready| ready.details), Some(9));
    view.apply(choices(group, "", 1, false));
    for n in [2, 2] {
        view.apply(choices(group, "", n, true));
    }
    view.apply(choices(group, "typed since", 3, true));
    assert_eq!(
        view.answer_choices.as_ref().map(|c| c.choices.len()),
        Some(2)
    );

    view.apply(GroupEvent::Federated {
        settings: serde_json::from_str(r#"{"answer":true}"#).expect("older"),
        recent: Vec::new(),
    });
    assert!(
        view.answer_notice()
            .is_some_and(|notice| notice.contains(&name))
    );
    view.apply(GroupEvent::LeftGroup);
    assert!(view.answer_choices.is_none() && view.answer_ready.is_none());
    assert!(!view.federated.answer && view.answer_notice().is_none());
}

// ---- lane encryption -----------------------------------------------------

fn grant_body(key: u8, devices: &[u8]) -> KnowledgeBody {
    KnowledgeBody::KeyGrant {
        key: OpHash([key; 32]),
        grants: devices
            .iter()
            .map(|n| (device(*n), Bytes::from(vec![*n, key])))
            .collect(),
    }
}

#[test]
fn removing_someone_retires_every_key_they_held_and_newcomers_can_be_granted() {
    let mut log = family_of_three();
    let mut shared = Shared::new(&log);
    shared.push(device(1), 3_000, grant_body(1, &[1, 2, 3]));
    let view = shared.view();
    assert_eq!(view.usable_key(&shared.roster), Some(OpHash([1; 32])));
    assert_eq!(view.keys[&OpHash([1; 32])].grants.len(), 3);
    assert!(
        view.keys[&OpHash([1; 32])]
            .missing(&current_devices(&shared.roster))
            .is_empty()
    );

    log.push(
        device(1),
        4_000,
        MembershipBody::RemovePerson { person: person(3) },
    );
    shared.roster = log.state();
    let view = shared.view();
    assert_eq!(
        view.usable_key(&shared.roster),
        None,
        "Sam held it, so it is retired"
    );
    assert!(
        view.keys.contains_key(&OpHash([1; 32])),
        "history under the old key stays readable"
    );

    shared.push(device(1), 5_000, grant_body(2, &[1, 2]));
    let view = shared.view();
    assert_eq!(view.usable_key(&shared.roster), Some(OpHash([2; 32])));

    log.add(4, Role::Member, 6_000);
    shared.roster = log.state();
    let view = shared.view();
    assert_eq!(
        view.keys[&OpHash([2; 32])].missing(&current_devices(&shared.roster)),
        BTreeSet::from([device(4)]),
        "a newcomer still needs a copy"
    );
    assert_eq!(
        view.usable_key(&shared.roster),
        Some(OpHash([2; 32])),
        "adding someone does not retire a key"
    );
}

#[test]
fn sealed_shares_stay_unreadable_until_opened_then_fold_like_plain_ones() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let sealed = shared.push(
        device(2),
        3_000,
        KnowledgeBody::Sealed {
            key: OpHash([1; 32]),
            ciphertext: Bytes::from(vec![1, 2, 3]),
        },
    );
    let view = shared.view();
    assert!(view.unreadable.contains(&sealed.hash()));
    assert!(view.details.is_empty());
    assert!(view.rejected.is_empty());
    assert_eq!(
        view.heads,
        vec![sealed.hash()],
        "it still moves the chain on"
    );

    let opened = BTreeMap::from([(
        sealed.hash(),
        share_body("The boiler service is on 12 March", Vec::new()),
    )]);
    let view = fold_knowledge_opened(
        &shared.roster,
        shared.lane,
        &shared.ops,
        &FakeVerifier,
        &opened,
    );
    assert!(view.unreadable.is_empty());
    let detail = &view.details[&sealed.hash()];
    assert_eq!(detail.shared_by, "Person 2");
    assert_eq!(view.search("boiler service", 5).len(), 1);

    // Sealing inside sealing, or a grant hidden inside a seal, is refused.
    let nested = BTreeMap::from([(sealed.hash(), grant_body(9, &[2]))]);
    let view = fold_knowledge_opened(
        &shared.roster,
        shared.lane,
        &shared.ops,
        &FakeVerifier,
        &nested,
    );
    assert_eq!(
        view.rejected.get(&sealed.hash()),
        Some(&KnowledgeRejection::InvalidDetail)
    );
}

#[test]
fn sealed_bytes_travel_as_hex_and_are_bound_to_their_place() {
    let bytes = Bytes::from(vec![0, 15, 16, 255]);
    let text = serde_json::to_string(&bytes).expect("encodes");
    assert_eq!(text, "\"000f10ff\"");
    assert_eq!(
        serde_json::from_str::<Bytes>(&text).expect("decodes"),
        bytes
    );
    assert!(serde_json::from_str::<Bytes>("\"0g\"").is_err());
    assert!(serde_json::from_str::<Bytes>("\"abc\"").is_err());

    let log = family_of_three();
    let lane = LaneId::whole_group(&log.group);
    let here = sealed_aad(&log.group, &lane, &OpHash([1; 32]), &device(2));
    assert_ne!(
        here,
        sealed_aad(&log.group, &lane, &OpHash([2; 32]), &device(2))
    );
    assert_ne!(
        here,
        sealed_aad(&log.group, &lane, &OpHash([1; 32]), &device(3))
    );
}

// ---- two-person spaces ----------------------------------------------------

#[test]
fn a_two_person_space_is_its_own_lane_only_they_write_and_only_they_hold_keys() {
    let log = family_of_three();
    let roster = log.state();
    let pair = Space::pair(person(2), person(1));
    assert_eq!(
        pair,
        Space::pair(person(1), person(2)),
        "same space either way"
    );
    assert_ne!(pair.lane(&log.group), Space::Group.lane(&log.group));
    assert_eq!(space_of_lane(&roster, &pair.lane(&log.group)), Some(pair));
    assert_eq!(
        space_of_lane(&roster, &Space::Group.lane(&log.group)),
        Some(Space::Group)
    );
    assert_eq!(pair.other(&person(1)), Some(person(2)));
    assert_eq!(
        pair.audience(&roster),
        BTreeSet::from([device(1), device(2)])
    );
    assert_eq!(
        spaces_of(&roster, &person(1)).len(),
        3,
        "the group and two pairs"
    );

    let mut shared = Shared::new(&log);
    shared.lane = pair.lane(&log.group);
    let mums = shared.share(
        device(1),
        3_000,
        "Surprise party for Sam on Friday",
        Vec::new(),
    );
    let sams = shared.push(
        device(3),
        3_100,
        share_body("I know about the party", Vec::new()),
    );
    shared.push(device(1), 3_200, grant_body(5, &[1, 2]));
    shared.push(device(1), 3_300, grant_body(6, &[1, 2, 3]));
    // A share in the group lane is not this view's business.
    let group_op = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: Space::Group.lane(&log.group),
        author: device(2),
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(3_400),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: share_body("Bins on Tuesday", Vec::new()),
    });
    let mut ops = shared.ops.clone();
    ops.push(group_op);
    let view = fold_space(&roster, pair, &ops, &FakeVerifier, &BTreeMap::new());
    assert_eq!(view.details[&mums].space, pair);
    assert_eq!(
        view.rejected.get(&sams.hash()),
        Some(&KnowledgeRejection::NotAllowed),
        "Sam is not in Mum and Dad's space"
    );
    assert_eq!(view.details.len(), 1);
    assert_eq!(
        view.usable_key(&roster),
        Some(OpHash([5; 32])),
        "a key Sam was given is never used for Mum and Dad"
    );
}

#[test]
fn a_same_room_code_is_six_digits_and_binds_both_computers() {
    assert_eq!(normalise_code(" 123 456 "), Some("123456".into()));
    assert_eq!(normalise_code("123-456"), Some("123456".into()));
    assert_eq!(normalise_code("12345"), None);
    assert_eq!(normalise_code("12345a"), None);
    let (digits, shown) = format_code(7);
    assert_eq!((digits.as_str(), shown.as_str()), ("000007", "000 007"));
    let (digits, _) = format_code(u32::MAX);
    assert_eq!(digits.len(), 6);

    let secret = short_code_secret("123456");
    assert_ne!(secret, short_code_secret("123457"));
    let here = invite_proof(&secret, &code_transcript(&device(1), &device(2)));
    assert_ne!(
        here,
        invite_proof(&secret, &code_transcript(&device(1), &device(3))),
        "a proof made for one computer is useless from another"
    );
    // Both screens derive the same pictures once the joiner knows the group.
    let group = GroupId([4; 32]);
    let transcript = join_transcript(&device(1), &device(2), &group);
    assert_eq!(
        short_auth_string(&transcript, &device(1), &device(2)),
        short_auth_string(&transcript, &device(2), &device(1))
    );
    assert_ne!(
        short_auth_string(&transcript, &device(1), &device(2)),
        short_auth_string(
            &join_transcript(&device(9), &device(2), &group),
            &device(9),
            &device(2)
        ),
        "a computer in the middle shows different pictures"
    );
}

// ---- shared helpers and schedules -----------------------------------------

fn helper(instructions: &str) -> Template {
    Template::Helper {
        name: "Gardener".into(),
        icon: "🌱".into(),
        role: "Garden helper".into(),
        tagline: "Knows our garden".into(),
        instructions: instructions.into(),
        expertise: vec!["roses".into()],
        personality: None,
    }
}

#[test]
fn shared_helpers_and_schedules_version_like_artifacts_and_viewers_cannot_share() {
    let mut log = family_of_three();
    log.add(4, Role::Viewer, 2_200);
    let mut shared = Shared::new(&log);
    let first = shared
        .push(
            device(2),
            3_000,
            KnowledgeBody::ShareTemplate {
                template: helper("Water the roses on Sundays."),
                replaces: Vec::new(),
            },
        )
        .hash();
    let update = shared
        .push(
            device(1),
            3_100,
            KnowledgeBody::ShareTemplate {
                template: helper("Water the roses on Sundays and Wednesdays."),
                replaces: vec![first],
            },
        )
        .hash();
    let schedule = shared
        .push(
            device(3),
            3_200,
            KnowledgeBody::ShareTemplate {
                template: Template::Schedule {
                    name: "Bin reminder".into(),
                    cadence: "every Monday at 7pm".into(),
                    prompt: "Remind us to put the bins out.".into(),
                },
                replaces: Vec::new(),
            },
        )
        .hash();
    let viewer = shared.push(
        device(4),
        3_300,
        KnowledgeBody::ShareTemplate {
            template: helper("Anything"),
            replaces: Vec::new(),
        },
    );
    let view = shared.view();
    assert_eq!(
        view.templates[&first].status,
        DetailStatus::Replaced { by: vec![update] }
    );
    assert!(view.templates[&update].is_latest());
    assert_eq!(view.templates[&schedule].shared_by, "Person 3");
    assert_eq!(
        view.rejected.get(&viewer.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert_eq!(
        view.shared_templates()[0].id,
        schedule,
        "newest latest first"
    );
    assert_eq!(
        view.templates[&update].helper_id(),
        view.templates[&update].helper_id()
    );
    assert!(view.templates[&update].helper_id().starts_with("shared-"));

    shared.push(device(1), 3_400, KnowledgeBody::Redact { detail: schedule });
    let erased = &shared.view().templates[&schedule];
    assert_eq!(erased.status, DetailStatus::Redacted);
    assert_eq!(
        erased.template.body(),
        "",
        "its words are erased everywhere"
    );
}

#[test]
fn templates_are_checked_for_names_words_and_size() {
    assert_eq!(check_template(&helper("Help with the garden.")), Ok(()));
    assert_eq!(check_template(&helper("  ")), Err(TemplateError::Empty));
    assert_eq!(
        check_template(&helper(&"x".repeat(MAX_TEMPLATE_INSTRUCTIONS_CHARS + 1))),
        Err(TemplateError::TooLong)
    );
    assert_eq!(
        check_template(&Template::Schedule {
            name: " ".into(),
            cadence: "daily".into(),
            prompt: "Hi".into(),
        }),
        Err(TemplateError::NoName)
    );
    let Template::Helper {
        name,
        icon,
        role,
        tagline,
        instructions,
        ..
    } = helper("Hi")
    else {
        unreachable!("built as a helper");
    };
    let crowded = Template::Helper {
        name,
        icon,
        role,
        tagline,
        instructions,
        expertise: vec!["topic".into(); MAX_TEMPLATE_TOPICS + 1],
        personality: None,
    };
    assert_eq!(check_template(&crowded), Err(TemplateError::TooManyTopics));
}

#[test]
fn each_computer_says_whether_it_is_online_or_when_it_was_last_seen() {
    let now = Timestamp(10_000_000);
    assert_eq!(
        presence_label(None, now),
        "Not seen since this computer started"
    );
    assert_eq!(
        presence_label(Some(Timestamp(now.0 - 5_000)), now),
        "Online now"
    );
    assert_eq!(
        presence_label(Some(Timestamp(now.0 - 5 * 60_000)), now),
        "Seen 5 min ago"
    );
    assert_eq!(
        presence_label(Some(Timestamp(now.0 - 3 * 3_600_000)), now),
        "Seen 3 h ago"
    );
    assert_eq!(
        presence_label(Some(Timestamp(now.0 - 72 * 3_600_000)), now),
        "Seen 3 days ago"
    );

    let log = family_of_three();
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(log.state()),
    });
    view.apply(GroupEvent::Presence(BTreeMap::from([(
        device(2),
        Timestamp(42),
    )])));
    let seen: Vec<Option<Timestamp>> = view
        .rows()
        .iter()
        .flat_map(|row| row.computers.iter())
        .filter(|computer| computer.device == device(2))
        .map(|computer| computer.last_seen)
        .collect();
    assert_eq!(seen, vec![Some(Timestamp(42))]);
}

// ---- work handoff ----------------------------------------------------------

fn job(turns: &[(bool, &str)]) -> ChatJob {
    ChatJob {
        instructions: "Be kind.".into(),
        turns: turns
            .iter()
            .map(|(from_person, text)| JobTurn {
                from_person: *from_person,
                text: (*text).into(),
            })
            .collect(),
    }
}

#[test]
fn a_chat_job_must_end_with_a_question_and_fit() {
    assert_eq!(check_job(&job(&[(true, "What's for dinner?")])), Ok(()));
    assert_eq!(check_job(&job(&[])), Err(WorkError::Empty));
    assert_eq!(
        check_job(&job(&[(true, "Hi"), (false, "Hello!")])),
        Err(WorkError::Empty),
        "the last turn is the person's question"
    );
    let long = "x".repeat(MAX_JOB_BYTES);
    assert_eq!(check_job(&job(&[(true, &long)])), Err(WorkError::TooBig));

    // A long chat is trimmed to its newest turns, keeping the question.
    let many: Vec<(bool, String)> = (0..200)
        .map(|n| (n % 2 == 0, format!("turn {n}")))
        .collect();
    let mut chat = job(&[]);
    chat.turns = many
        .iter()
        .map(|(from_person, text)| JobTurn {
            from_person: *from_person,
            text: text.clone(),
        })
        .collect();
    chat.turns.push(JobTurn {
        from_person: true,
        text: "And now?".into(),
    });
    let trimmed = chat.trimmed();
    assert_eq!(trimmed.turns.len(), MAX_JOB_TURNS);
    assert_eq!(
        trimmed.turns.last().map(|turn| turn.text.as_str()),
        Some("And now?")
    );
    assert_eq!(check_job(&trimmed), Ok(()));
}

#[test]
fn helpers_heard_from_recently_are_asked_first_and_work_settings_start_off() {
    let seen = BTreeMap::from([(device(2), Timestamp(100)), (device(3), Timestamp(900))]);
    assert_eq!(
        helper_order(
            [device(1), device(2), device(3), device(4)],
            &seen,
            &device(1)
        ),
        vec![device(3), device(2), device(4)]
    );
    assert_eq!(
        WorkSettings::default(),
        WorkSettings {
            help_others: false,
            use_group: false
        }
    );
    let mut log = Vec::new();
    for n in 0..(MAX_WORK_LOG + 3) {
        log_work(
            &mut log,
            WorkRecord {
                asked_by: format!("Person {n}"),
                computer: "Laptop".into(),
                at: Timestamp(0),
                answered: true,
            },
        );
    }
    assert_eq!(log.len(), MAX_WORK_LOG);
    assert_eq!(log[0].asked_by, format!("Person {}", MAX_WORK_LOG + 2));
}

#[test]
fn a_growing_answer_is_read_in_pieces_without_splitting_a_character() {
    let mut buffer = JobBuffer::default();
    buffer.text.push_str("Pasta é ");
    let first = buffer.since(0);
    assert_eq!(first.text, "Pasta é ");
    assert!(!first.done);
    buffer.text.push_str("ready.");
    buffer.done = true;
    let rest = buffer.since(first.text.len());
    assert_eq!(rest.text, "ready.");
    assert!(rest.done);
    // An offset inside "é" moves back to its start instead of panicking.
    assert_eq!(buffer.since(7).text, "é ready.");
    assert_eq!(buffer.since(999).text, "");
}

// ---- departments ------------------------------------------------------------

#[test]
fn admins_define_departments_whose_lanes_reach_only_current_members() {
    use crate::swarm::department::DepartmentId;
    let mut log = family_of_three();
    let legal = DepartmentId::new("legal").expect("valid slug");
    let members = BTreeSet::from([person(1), person(3)]);
    // A member who is not an admin cannot create one.
    let refused = log.push(
        device(2),
        3_000,
        MembershipBody::SetDepartment {
            slug: legal.clone(),
            name: "Legal".into(),
            members: members.clone(),
        },
    );
    assert_eq!(
        log.state().rejected.get(&refused.hash()),
        Some(&Rejection::NotAllowed)
    );
    // Someone outside the group cannot be put in one.
    let stranger = log.push(
        device(1),
        3_050,
        MembershipBody::SetDepartment {
            slug: legal.clone(),
            name: "Legal".into(),
            members: BTreeSet::from([person(9)]),
        },
    );
    assert_eq!(
        log.state().rejected.get(&stranger.hash()),
        Some(&Rejection::UnknownTarget)
    );
    log.push(
        device(1),
        3_100,
        MembershipBody::SetDepartment {
            slug: legal.clone(),
            name: "Legal".into(),
            members,
        },
    );
    let roster = log.state();
    let id = department_ref(&log.group, &legal);
    let space = Space::Department { id };
    assert_eq!(roster.departments[&id].name, "Legal");
    assert_eq!(
        space.audience(&roster),
        BTreeSet::from([device(1), device(3)])
    );
    assert!(!space.reaches(&roster, &device(2)));
    assert_eq!(space_of_lane(&roster, &space.lane(&log.group)), Some(space));
    assert!(spaces_of(&roster, &person(3)).contains(&space));
    assert!(!spaces_of(&roster, &person(2)).contains(&space));

    // Person 3 leaves the group: they leave Legal too, but their past still counts.
    log.push(
        device(1),
        3_200,
        MembershipBody::RemovePerson { person: person(3) },
    );
    let roster = log.state();
    assert_eq!(space.audience(&roster), BTreeSet::from([device(1)]));
    assert!(space.includes(&roster, &person(3)));
    assert!(!space.includes_now(&roster, &person(3)));
    assert!(!space.reaches(&roster, &device(3)));
}

/// Repeatable CPU workload: excludes transport, disk and real Ed25519 verification.
/// Run alone with `cargo test -p sovra-core benchmark_group_history -- --ignored`.
#[test]
#[ignore = "manual group history performance benchmark"]
fn benchmark_group_history() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let mut previous = None;
    for seq in 1..=2_000 {
        let body = if seq % 2 == 0 {
            artifact_body("Shared document", &"document text ".repeat(80), Vec::new())
        } else {
            share_body("A shared note for the family", Vec::new())
        };
        let op = sign_knowledge(UnsignedKnowledge {
            group: log.group,
            lane: shared.lane,
            author: device(1),
            seq,
            prev: previous,
            deps: previous.into_iter().collect(),
            at: Timestamp(i64::try_from(seq).expect("bounded sequence")),
            membership_heads: Vec::new(),
            payload_hash: None,
            body,
        });
        previous = Some(op.hash());
        shared.ops.push(op);
    }
    for _ in 0..3 {
        let view = std::hint::black_box(shared.view());
        assert_eq!(view.details.len(), 1_000);
        assert_eq!(view.artifacts.len(), 1_000);
        assert!(view.rejected.is_empty());
        assert!(view.pending.is_empty());
    }
}

// ---- groups across the internet --------------------------------------------

#[test]
fn an_invite_lasts_a_week_survives_a_restart_and_can_be_cancelled() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let group = Log::family().group;
    let now = Timestamp(1_000);
    let grandad = Invite::new(
        group,
        InviteKind::Person {
            name: "Grandad".into(),
            role: Role::Member,
        },
        [1; 16],
        now,
    );
    let laptop = Invite::new(group, InviteKind::OwnDevice, [2; 16], Timestamp(2_000));
    assert_eq!(grandad.expires_at, Timestamp(1_000 + 7 * DAY));

    let mut book = InviteBook::default();
    book.issue(grandad.clone());
    book.issue(laptop.clone());
    let waiting: Vec<String> = book.pending(now).iter().map(PendingInvite::who).collect();
    assert_eq!(waiting, ["Grandad", "Another of your computers"]);

    // Switched off overnight: the link sent yesterday still works the next day.
    let next_day = Timestamp(now.millis() + DAY);
    let mut book = InviteBook::restore(book.saved(next_day), next_day);
    assert_eq!(book.pending(next_day).len(), 2);
    assert_eq!(
        book.redeem(&grandad.proof(b"t"), b"t", next_day),
        Ok(grandad.clone())
    );
    // A used invite is remembered as used until it would have expired anyway.
    let mut book = InviteBook::restore(book.saved(next_day), next_day);
    assert_eq!(
        book.redeem(&grandad.proof(b"t"), b"t", next_day),
        Err(RedeemError::AlreadyUsed)
    );
    assert_eq!(book.pending(next_day).len(), 1);

    // Cancelling stops the link at once.
    let id = InviteId::of(&laptop);
    assert_eq!(book.waiting(&id, next_day), Some(&laptop));
    assert!(book.cancel(&id));
    assert!(!book.cancel(&id));
    assert_eq!(
        book.redeem(&laptop.proof(b"t"), b"t", next_day),
        Err(RedeemError::Unknown)
    );

    // Nothing expired is kept or restored.
    let late = Timestamp(now.millis() + 8 * DAY);
    assert_eq!(book.saved(late), Vec::new());
    let mut stale = InviteBook::default();
    stale.issue(grandad);
    assert_eq!(
        InviteBook::restore(stale.saved(now), late).pending(late),
        []
    );
}

#[test]
fn time_left_is_said_in_days_hours_or_minutes() {
    const MINUTE: i64 = 60_000;
    let now = Timestamp(0);
    let left = |ms: i64| time_left_label(Timestamp(ms), now);
    assert_eq!(left(7 * 24 * 60 * MINUTE), "7 days");
    assert_eq!(left(47 * 60 * MINUTE), "about 47 hours");
    assert_eq!(left(3 * 60 * MINUTE), "about 3 hours");
    assert_eq!(left(119 * MINUTE), "about 119 minutes");
    assert_eq!(left(MINUTE), "about 1 minute");
    assert_eq!(left(1), "about 1 minute");
    assert_eq!(left(-5), "about 1 minute");
}

#[test]
fn the_view_says_who_is_online_and_how_each_computer_is_connected() {
    let log = family_of_three();
    let now = Timestamp(10 * 60_000);
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(log.state()),
    });
    assert_eq!(
        view.connection_summary(now),
        "None of the 2 other computers are online now. They will catch up when they are."
    );
    view.apply(GroupEvent::Presence(BTreeMap::from([
        (device(2), Timestamp(now.0 - 5_000)),
        (device(3), Timestamp(now.0 - 5 * 60_000)),
    ])));
    view.apply(GroupEvent::Network(GroupNetwork {
        reach: Reachability::Anywhere,
        routes: BTreeMap::from([(device(2), Route::Relayed)]),
        checked_at: Some(now),
        checking: false,
    }));
    assert_eq!(view.others_online(now), (1, 2));
    assert_eq!(
        view.connection_summary(now),
        "1 of the 2 other computers are online now."
    );
    let status = |n: u8| -> String {
        view.rows()
            .into_iter()
            .flat_map(|row| row.computers)
            .find(|computer| computer.device == device(n))
            .expect("in the roster")
            .status(now)
    };
    assert_eq!(
        status(2),
        "Online now · connected through a relay (still private, a little slower)"
    );
    assert_eq!(
        status(3),
        "Seen 5 min ago · it will catch up when it's back online"
    );

    view.apply(GroupEvent::Presence(BTreeMap::from([
        (device(2), now),
        (device(3), now),
    ])));
    assert_eq!(
        view.connection_summary(now),
        "All 2 other computers are online now."
    );
    view.apply(GroupEvent::Network(GroupNetwork {
        reach: Reachability::Offline,
        ..GroupNetwork::default()
    }));
    assert!(
        view.connection_summary(now)
            .starts_with("This computer is offline.")
    );
    for reach in [
        Reachability::Connecting,
        Reachability::Anywhere,
        Reachability::SameNetworkOnly,
        Reachability::Offline,
    ] {
        assert_ne!(reach.title(), "");
        assert!(reach.detail().ends_with('.'), "{reach:?}");
    }
}

#[test]
fn a_used_or_cancelled_invite_takes_its_link_off_the_screen_and_waiting_is_explained() {
    let log = Log::family();
    let invite = Invite::new(log.group, InviteKind::OwnDevice, [4; 16], Timestamp(0));
    let link = JoinLink::new(
        log.group,
        "Family".into(),
        device(1),
        "Mum".into(),
        InviteKind::OwnDevice,
        invite.secret,
        invite.expires_at,
        None,
        Vec::new(),
    )
    .encode();
    let pending = PendingInvite {
        id: InviteId::of(&invite),
        kind: invite.kind.clone(),
        expires_at: invite.expires_at,
    };
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(log.state()),
    });
    view.apply(GroupEvent::InviteReady {
        link: link.clone(),
        expires_at: invite.expires_at,
        qr: vec![vec![true]],
    });
    view.apply(GroupEvent::Problem(GroupProblem::BadInvite));
    view.apply(GroupEvent::InviteReady {
        link: link.clone(),
        expires_at: invite.expires_at,
        qr: vec![vec![true]],
    });
    assert_eq!(view.problem, None, "a success clears the last complaint");
    view.apply(GroupEvent::Invites(vec![pending]));
    assert_eq!(view.invite.as_ref().map(|(text, _)| text), Some(&link));
    assert_eq!(view.pending_invites.len(), 1);

    view.apply(GroupEvent::Invites(Vec::new()));
    assert_eq!(view.invite, None);
    assert_eq!(view.invite_qr, Vec::<Vec<bool>>::new());
    assert_eq!(view.pairing, PairingStage::Idle);

    let waiting = JoinWaiting {
        group_name: "Family".into(),
        inviter_name: "Mum".into(),
        tries: 2,
        backups: 0,
    };
    assert_eq!(
        waiting.message(),
        "Waiting for Mum's computer to answer. Ask Mum to switch it on and open Sovra. You'll join “Family” by itself as soon as it answers, so you can leave this open."
    );
    let mut joining = GroupsView::default();
    joining.apply(GroupEvent::Pairing(PairingStep::PeerConnected));
    joining.apply(GroupEvent::JoinWaiting(Some(waiting)));
    assert!(joining.join_waiting.is_some());
    joining.apply(GroupEvent::Pairing(PairingStep::Cancel));
    assert_eq!(joining.join_waiting, None);
}

#[test]
fn joining_and_new_arrivals_are_said_once_in_plain_words() {
    let mut log = Log::family();
    let alone = log.state();
    log.add(2, Role::Member, 2_000);
    let with_dad = log.state();
    log.push(
        device(1),
        3_000,
        MembershipBody::AddDevice {
            person: person(1),
            device: device(9),
            name: "Mum's tablet".into(),
            invite: None,
        },
    );
    let with_tablet = log.state();

    // Mum's screen hears that Dad arrived, then that her own tablet did.
    let mut mum = GroupsView::default();
    mum.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(alone),
    });
    assert_eq!(mum.notice, None, "opening the app is not news");
    mum.apply(GroupEvent::Changed(with_dad.clone()));
    assert_eq!(
        mum.notice.as_deref(),
        Some("🎉 Person 2 joined the group on “Computer 2”.")
    );
    mum.apply(GroupEvent::Changed(with_dad.clone()));
    mum.apply(GroupEvent::Changed(with_tablet));
    assert_eq!(
        mum.notice.as_deref(),
        Some("🎉 “Mum's tablet” was added as another of Mum's computers.")
    );

    // Dad's screen says he is in, and does not announce him to himself.
    let mut dad = GroupsView::default();
    dad.apply(GroupEvent::Loaded {
        this_computer: device(2),
        group: None,
    });
    dad.apply(GroupEvent::Pairing(PairingStep::PeerConnected));
    dad.apply(GroupEvent::Pairing(PairingStep::SkipCode));
    dad.apply(GroupEvent::Pairing(PairingStep::Admitted {
        group: with_dad.group,
    }));
    dad.apply(GroupEvent::Loaded {
        this_computer: device(2),
        group: Some(with_dad.clone()),
    });
    assert_eq!(
        dad.notice.as_deref(),
        Some("🎉 You're in. This computer is now part of “Family”.")
    );
    dad.apply(GroupEvent::Changed(with_dad));
    assert!(
        dad.notice
            .as_deref()
            .is_some_and(|n| n.contains("You're in"))
    );
    dad.apply(GroupEvent::LeftGroup);
    assert_eq!(dad.notice, None);
}

// ---- several groups, and finding things in a large one ------------------------

fn summary(name: &str, id: u8, shown: bool) -> GroupSummary {
    GroupSummary {
        group: GroupId([id; 32]),
        name: name.into(),
        people: usize::from(id),
        you: "Mum".into(),
        shown,
        new: 0,
        role: Role::Admin,
        can_share: true,
        can_borrow_ai: false,
        online_peers: 0,
        total_peers: usize::from(id).saturating_sub(1),
        circles: Vec::new(),
        others: Vec::new(),
    }
}

#[test]
fn a_group_off_screen_says_how_much_is_new_there() {
    let mut work = summary("Work", 2, false);
    assert_eq!(work.spoken(), "Open the group Work");
    work.new = 1;
    assert_eq!(work.label(), "Work · 2 people · 1 new");
    assert_eq!(
        work.spoken(),
        "Open the group Work. 1 new thing was shared there"
    );
    work.new = 3;
    assert_eq!(
        work.spoken(),
        "Open the group Work. 3 new things were shared there"
    );
    work.shown = true;
    assert_eq!(work.spoken(), "Work, the group you are looking at");
}

#[test]
fn switching_groups_clears_what_was_said_about_the_last_one() {
    let log = Log::family();
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Memberships(vec![summary("Family", 1, true)]));
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(log.state()),
    });
    view.apply(GroupEvent::Problem(GroupProblem::NotAllowed));
    view.apply(GroupEvent::ShortCodeReady {
        code: "123 456".into(),
        expires_at: Timestamp(5),
    });
    view.apply(GroupEvent::Problem(GroupProblem::NotAllowed));
    // The same group still on screen: nothing is lost.
    view.apply(GroupEvent::Memberships(vec![
        summary("Family", 1, true),
        summary("Work", 2, false),
    ]));
    assert!(view.short_code.is_some());
    assert!(view.problem.is_some());
    assert_eq!(summary("Work", 2, false).label(), "Work · 2 people");
    assert_eq!(summary("Family", 1, true).label(), "Family · 1 person");

    view.apply(GroupEvent::Memberships(vec![
        summary("Family", 1, false),
        summary("Work", 2, true),
    ]));
    assert_eq!(view.short_code, None);
    assert_eq!(view.problem, None);
    assert_eq!(view.pairing, PairingStage::Idle);
    let offered: Vec<String> = view
        .groups_to_share_with()
        .into_iter()
        .map(|group| group.name)
        .collect();
    assert_eq!(
        offered,
        ["Work", "Family"],
        "the group on screen comes first"
    );

    // Arriving in a group from the start-or-join page keeps "You're in".
    let mut joining = GroupsView {
        notice: Some("🎉 You're in.".into()),
        ..GroupsView::default()
    };
    joining.apply(GroupEvent::Memberships(vec![summary("Family", 1, true)]));
    assert!(joining.notice.is_some());
}

#[test]
fn a_group_is_certain_only_when_there_is_one_or_it_is_the_things_own() {
    let (family, work) = (summary("Family", 1, false), summary("Work", 2, true));
    let (familys, works) = (Some(family.group), Some(work.group));
    let reads_only = |mut group: GroupSummary| {
        group.can_share = false;
        group
    };
    let view = |memberships: Vec<GroupSummary>| GroupsView {
        memberships,
        ..GroupsView::default()
    };

    let nowhere = view(Vec::new());
    assert_eq!(nowhere.certain_group(None), None);
    assert_eq!(nowhere.share_offer(), ShareOffer::Nothing);

    let one = view(vec![family.clone()]);
    assert_eq!(one.certain_group(None), familys);
    assert_eq!(
        one.certain_group(works),
        None,
        "it is for a group that was left"
    );
    assert_eq!(one.share_offer(), ShareOffer::OnePress(family.group));
    let reading = view(vec![reads_only(family.clone())]);
    assert_eq!(reading.share_offer(), ShareOffer::Nothing);

    // Work is on screen. That says nothing about where something should go.
    let both = view(vec![family.clone(), work.clone()]);
    assert_eq!(both.certain_group(None), None);
    assert_eq!(both.certain_group(familys), familys);
    assert_eq!(both.share_offer(), ShareOffer::Choose);

    // Only Work can be added to, which still does not make it the one that was meant.
    let half = view(vec![reads_only(family.clone()), work.clone()]);
    assert_eq!(half.certain_group(None), None);
    assert_eq!(half.certain_group(familys), None);
    assert_eq!(half.share_offer(), ShareOffer::Choose);
    let neither = view(vec![reads_only(family), reads_only(work)]);
    assert_eq!(neither.share_offer(), ShareOffer::Nothing);
}

#[test]
fn people_and_notes_can_be_found_by_typing_part_of_them() {
    let log = family_of_three();
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(log.state()),
    });
    assert_eq!(view.people_matching("").len(), 3);
    let found: Vec<(usize, String)> = view
        .people_matching("  PERSON 3 ")
        .into_iter()
        .map(|(place, row)| (place, row.name))
        .collect();
    assert_eq!(
        found,
        [(2, "Person 3".to_owned())],
        "with its place in the full list"
    );
    assert_eq!(
        view.people_matching("computer 2").len(),
        1,
        "or by a computer's name"
    );
    assert_eq!(view.people_matching("nobody").len(), 0);

    let mut shared = Shared::new(&log);
    shared.share(
        device(2),
        5_000,
        "The boiler service is on 12 March",
        Vec::new(),
    );
    shared.share(device(3), 6_000, "Grandad's birthday is 4 June", Vec::new());
    view.apply(GroupEvent::Knowledge(
        shared.view().details.values().cloned().collect(),
    ));
    assert_eq!(view.notes_matching("").len(), 2);
    let boiler = view.notes_matching("march BOILER");
    assert_eq!(boiler.len(), 1);
    assert!(view.knowledge[boiler[0]].text.contains("boiler"));
    assert_eq!(view.notes_matching("dentist"), Vec::<usize>::new());
}

#[test]
fn a_piece_of_a_chat_is_shared_as_a_note_or_as_a_document_when_long() {
    assert_eq!(
        share_from_chat("  The plumber is Sam, 01234 567890  ", "m1"),
        GroupCommand::Share {
            text: "The plumber is Sam, 01234 567890".into(),
            about: Vec::new(),
            with: None,
        }
    );
    let long = format!("## Holiday plan\n\n{}", "Day one. ".repeat(400));
    match share_from_chat(&long, "m2") {
        GroupCommand::ShareArtifact {
            title,
            kind,
            content,
            local_id,
            with,
            ..
        } => {
            assert_eq!(title, "Holiday plan");
            assert_eq!(kind, crate::artifacts::ArtifactKind::Document);
            assert_eq!(content, long.trim());
            assert_eq!(local_id, "chat-m2");
            assert_eq!(with, None);
        }
        other => panic!("a long piece is a document: {other:?}"),
    }
}

// ---- viewers and contributors ------------------------------------------------

/// Mum (admin), Dad (member), Grandad (viewer, 3) and the babysitter (contributor, 4).
fn family_with_roles() -> Log {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    log.add(3, Role::Viewer, 2_100);
    log.add(4, Role::Contributor, 2_200);
    log
}

#[test]
fn a_contributor_never_gets_the_groups_keys_or_history_but_a_viewer_does() {
    let log = family_with_roles();
    let roster = log.state();
    let readers: BTreeSet<DeviceId> = [device(1), device(2), device(3)].into();
    assert_eq!(Space::Group.audience(&roster), readers);
    assert!(Space::Group.reaches(&roster, &device(3)), "a viewer reads");
    assert!(
        !Space::Group.reaches(&roster, &device(4)),
        "a contributor gets no group history"
    );
    // Something shared just with the babysitter is theirs to read.
    let pair = Space::pair(person(1), person(4));
    assert!(pair.reaches(&roster, &device(4)));
    assert!(pair.audience(&roster).contains(&device(4)));
    assert_eq!(pair.contributor_devices(&roster, &device(4)), None);
    assert_eq!(
        Space::Group.contributor_devices(&roster, &device(4)),
        Some([device(4)].into())
    );
    assert_eq!(Space::Group.contributor_devices(&roster, &device(2)), None);
}

#[test]
fn readers_never_add_with_a_key_a_contributor_handed_out_and_vice_versa() {
    let log = family_with_roles();
    let mut shared = Shared::new(&log);
    // The family's key, held by the readers only.
    shared.push(device(1), 3_000, grant_body(1, &[1, 2, 3]));
    // The babysitter's own key, handed to the readers and kept for themselves.
    shared.push(device(4), 3_100, grant_body(2, &[1, 2, 3, 4]));
    let view = shared.view();
    let family = OpHash([1; 32]);
    let babysitters = OpHash([2; 32]);
    assert!(view.keys[&babysitters].granted_by.contains(&device(4)));
    // Newer, but a contributor handed it out: readers keep using the family's.
    assert_eq!(view.usable_key(&shared.roster), Some(family));
    let (key, holders) = view.key_for(&shared.roster, &device(2));
    assert_eq!(key, Some(family));
    assert_eq!(holders, [device(1), device(2), device(3)].into());
    // The babysitter adds only with their own key, held by readers and themselves.
    let (key, holders) = view.key_for(&shared.roster, &device(4));
    assert_eq!(key, Some(babysitters));
    assert_eq!(holders, [device(1), device(2), device(3), device(4)].into());
    // The babysitter's addition is accepted from a contributor; a viewer's is not.
    let added = shared.share(device(4), 3_200, "Milk is running low", Vec::new());
    assert!(shared.view().details.contains_key(&added));
    let refused = shared.share(device(3), 3_300, "Grandad was here", Vec::new());
    assert_eq!(
        shared.view().rejected.get(&refused),
        Some(&KnowledgeRejection::NotAllowed)
    );
}

#[test]
fn a_key_a_reader_regranted_after_a_contributor_still_stays_out_of_readers_use() {
    let log = family_with_roles();
    let mut shared = Shared::new(&log);
    shared.push(device(4), 3_000, grant_body(2, &[1, 2, 3, 4]));
    // An admin later hands the babysitter's key to someone: still not the family's.
    shared.push(device(1), 3_100, grant_body(2, &[1]));
    let view = shared.view();
    assert_eq!(view.usable_key(&shared.roster), None);
    assert_eq!(
        view.key_for(&shared.roster, &device(4)).0,
        None,
        "a key someone else also handed out is no longer only theirs"
    );
}

#[test]
fn every_role_reads_its_own_plain_words_and_the_picker_offers_all_four() {
    let unique: BTreeSet<Role> = ROLE_CHOICES.into_iter().collect();
    assert_eq!(unique.len(), 4);
    assert_eq!(
        ROLE_CHOICES[0],
        Role::Member,
        "the everyday choice comes first"
    );
    for role in ROLE_CHOICES {
        assert_ne!(role_name(role), "");
        let explained = role_explained(role);
        assert!(explained.ends_with('.'), "{role:?}: {explained}");
        for jargon in ["lane", "key", "device", "agent", "persona"] {
            assert!(
                !explained
                    .to_lowercase()
                    .split_whitespace()
                    .any(|word| word == jargon),
                "{role:?} says {jargon}"
            );
        }
    }
    assert!(role_label(Role::Contributor).contains("can't read"));

    let log = family_with_roles();
    let mut view = GroupsView::default();
    for (n, notice, adds) in [
        (1u8, false, true),
        (2, false, true),
        (3, true, false),
        (4, true, true),
    ] {
        view.apply(GroupEvent::Loaded {
            this_computer: device(n),
            group: Some(log.state()),
        });
        assert_eq!(view.role_notice().is_some(), notice, "computer {n}");
        assert_eq!(view.can_add(), adds, "computer {n}");
        assert_eq!(
            view.first_steps()
                .iter()
                .any(|s| s.page == Some(GroupPage::Notes)),
            adds
        );
    }
    let invite = PendingInvite {
        id: InviteId([0; 32]),
        kind: InviteKind::Person {
            name: "Grandad".into(),
            role: Role::Viewer,
        },
        expires_at: Timestamp(1),
    };
    assert_eq!(invite.who(), "Grandad (as a viewer)");
}

#[test]
fn one_correction_of_a_disputed_note_replaces_every_version_in_the_dispute() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let price = shared.share(device(1), 3_000, "Call-out fee is 60 pounds", Vec::new());
    assert_eq!(
        correction_targets(&shared.view().details[&price]),
        vec![price]
    );
    let base = shared.view();
    let dad = sign_knowledge(
        base.draft(
            device(2),
            Timestamp(4_000),
            share_body("Call-out fee is 65 pounds", vec![price]),
        )
        .expect("lane"),
    );
    let sam = sign_knowledge(
        base.draft(
            device(3),
            Timestamp(4_001),
            share_body("Call-out fee is 70 pounds", vec![price]),
        )
        .expect("lane"),
    );
    shared.ops.extend([dad.clone(), sam.clone()]);
    let view = shared.view();
    let mut targets = correction_targets(&view.details[&dad.hash()]);
    targets.sort();
    let mut both = vec![dad.hash(), sam.hash()];
    both.sort();
    assert_eq!(targets, both);
    // Sending exactly those settles it.
    let settled = shared.share(device(1), 5_000, "Call-out fee is 65 pounds", targets);
    let view = shared.view();
    assert_eq!(view.disputes.len(), 0);
    assert_eq!(view.search("call-out fee", 5)[0].detail.id, settled);
}

// ---- letting people in while the inviting computer is off -------------------

fn two_admins() -> Log {
    let mut log = Log::family();
    log.add(2, Role::Admin, 2_000);
    log.add(3, Role::Member, 2_100);
    log
}

#[test]
fn only_admins_hand_invites_to_admins() {
    let log = two_admins();
    let roster = log.state();
    assert!(may_hand_over_invites(&roster, &device(1), &device(2)));
    assert!(may_hand_over_invites(&roster, &device(2), &device(1)));
    assert!(!may_hand_over_invites(&roster, &device(1), &device(1)));
    assert!(
        !may_hand_over_invites(&roster, &device(1), &device(3)),
        "a member never holds an invite's secret"
    );
    assert!(!may_hand_over_invites(&roster, &device(3), &device(1)));
    assert!(!may_hand_over_invites(&roster, &device(9), &device(1)));
}

#[test]
fn a_backup_admin_lets_someone_in_only_while_the_inviter_is_away() {
    let now = Timestamp(10 * 60_000);
    let a_second_ago = Timestamp(now.millis() - 1_000);
    assert!(backup_may_admit(None, None, now));
    assert!(!backup_may_admit(Some(a_second_ago), None, now));
    assert!(backup_may_admit(
        Some(Timestamp(now.millis() - ONLINE_WINDOW_MS)),
        None,
        now
    ));
    // Just tried and it didn't answer: it's away, however recently it was heard.
    assert!(backup_may_admit(Some(a_second_ago), Some(now), now));
    // A miss before it answered again doesn't count.
    assert!(!backup_may_admit(
        Some(a_second_ago),
        Some(Timestamp(a_second_ago.millis() - 1)),
        now
    ));
}

#[test]
fn an_admin_holds_another_admins_invite_and_it_is_still_used_only_once() {
    let log = two_admins();
    let group = log.group;
    let now = Timestamp(10_000);
    let grandad = Invite::new(
        group,
        InviteKind::Person {
            name: "Grandad".into(),
            role: Role::Viewer,
        },
        [4; 16],
        now,
    );
    let mut mum = InviteBook::default();
    mum.issue(grandad.clone());
    let handover = mum.handover(now);
    assert_eq!(handover.mine.len(), 1);
    assert_eq!(handover.used, Vec::<InviteId>::new());

    let mut dad = InviteBook::default();
    dad.take_handover(device(1), &group, handover, now);
    assert_eq!(dad.pending(now), [], "held invites are Mum's to list");
    assert_eq!(dad.live(now), 0);

    // Dad's computer answers for Mum's link only while hers is away.
    let at_dad = join_transcript(&device(2), &device(7), &group);
    let proof = grandad.proof(&at_dad);
    assert_eq!(
        dad.redeem_any(&proof, &at_dad, now, |_| false),
        Err(RedeemError::InviterOnline)
    );
    assert_eq!(
        dad.redeem(&proof, &at_dad, now),
        Err(RedeemError::InviterOnline)
    );
    let redeemed = dad
        .redeem_any(&proof, &at_dad, now, |issuer| *issuer == device(1))
        .expect("Mum is away");
    assert_eq!(redeemed.issuer, Some(device(1)));
    assert_eq!(redeemed.invite, grandad);
    assert_eq!(
        dad.redeem_any(&proof, &at_dad, now, |_| true),
        Err(RedeemError::AlreadyUsed)
    );

    // Dad tells Mum it was spent; her copy stops working too.
    assert!(dad.is_behind(&mum.handover(now)), "Mum hasn't heard yet");
    let back = dad.handover(now);
    assert_eq!(back.used, vec![InviteId::of(&grandad)]);
    assert_eq!(back.mine.len(), 0);
    mum.take_handover(device(2), &group, back, now);
    let at_mum = join_transcript(&device(1), &device(8), &group);
    assert_eq!(
        mum.redeem(&grandad.proof(&at_mum), &at_mum, now),
        Err(RedeemError::AlreadyUsed)
    );
    assert_eq!(mum.pending(now), []);
    assert!(
        !dad.is_behind(&mum.handover(now)),
        "nothing more to tell her"
    );
    // Saved and restored, the held invite keeps who made it.
    let restored = InviteBook::restore(dad.saved(now), now);
    assert_eq!(restored.saved(now)[0].issuer, Some(device(1)));
}

#[test]
fn a_cancelled_invite_stops_working_on_every_admin_computer() {
    let log = two_admins();
    let group = log.group;
    let now = Timestamp(10_000);
    let laptop = Invite::new(group, InviteKind::OwnDevice, [5; 16], now);
    let elsewhere = Invite::new(GroupId([42; 32]), InviteKind::OwnDevice, [6; 16], now);
    let mut mum = InviteBook::default();
    mum.issue(laptop.clone());
    mum.issue(elsewhere);
    let mut dad = InviteBook::default();
    dad.take_handover(device(1), &group, mum.handover(now), now);
    assert_eq!(
        dad.saved(now).len(),
        1,
        "an invite for another group is never held"
    );
    // Dad cannot cancel Mum's invite for her; Mum can, and Dad hears it.
    assert!(!dad.cancel(&InviteId::of(&laptop)));
    assert!(mum.cancel(&InviteId::of(&laptop)));
    dad.take_handover(device(1), &group, mum.handover(now), now);
    let at_dad = join_transcript(&device(2), &device(7), &group);
    assert_eq!(
        dad.redeem_any(&laptop.proof(&at_dad), &at_dad, now, |_| true),
        Err(RedeemError::Unknown)
    );
}

#[test]
fn held_invites_are_dropped_when_either_admin_stops_being_one() {
    let group = two_admins().group;
    let now = Timestamp(10_000);
    let invite = Invite::new(group, InviteKind::OwnDevice, [5; 16], now);
    let mut mum = InviteBook::default();
    mum.issue(invite);
    let mut dad = InviteBook::default();
    dad.take_handover(device(1), &group, mum.handover(now), now);
    dad.forget_held(true, |issuer| *issuer == device(1));
    assert_eq!(dad.saved(now).len(), 1);
    dad.forget_held(true, |_| false);
    assert_eq!(dad.saved(now).len(), 0, "Mum is no longer an admin");
    dad.take_handover(device(1), &group, mum.handover(now), now);
    dad.forget_held(false, |_| true);
    assert_eq!(dad.saved(now).len(), 0, "Dad is no longer an admin");
    mum.forget_held(false, |_| false);
    assert_eq!(mum.pending(now).len(), 1, "her own invites are untouched");
}

#[test]
fn a_link_names_up_to_three_other_admins_and_old_links_still_read() {
    let group = two_admins().group;
    let link = JoinLink::new(
        group,
        "Family".into(),
        device(1),
        "Mum".into(),
        InviteKind::OwnDevice,
        [9; 16],
        Timestamp(600_000),
        None,
        Vec::new(),
    );
    let plain = link.encode();
    let with = link.with_backups(vec![device(1), device(2), device(3), device(4), device(5)]);
    assert_eq!(with.backups, vec![device(2), device(3), device(4)]);
    let parsed = JoinLink::parse(&with.encode(), Timestamp(0)).expect("valid");
    assert_eq!(parsed.backups, vec![device(2), device(3), device(4)]);
    assert!(with.encode().len() < MAX_JOIN_LINK_CHARS);
    // A link made before backups existed reads with none.
    assert_eq!(
        JoinLink::parse(&plain, Timestamp(0))
            .expect("valid")
            .backups,
        Vec::<DeviceId>::new()
    );
    let waiting = JoinWaiting {
        group_name: "Family".into(),
        inviter_name: "Mum".into(),
        tries: 1,
        backups: 2,
    };
    assert!(waiting.message().contains("or another admin's"));
}

#[test]
fn invites_between_admins_need_membership_in_that_group() {
    let log = two_admins();
    let request = PeerRequest::Invites {
        group: log.group,
        mine: Vec::new(),
        used: Vec::new(),
    };
    assert_eq!(
        admits_request(Some(&log.state()), &device(2), &request),
        Ok(())
    );
    assert_eq!(
        admits_request(Some(&log.state()), &device(9), &request),
        Err(Refusal::NotAMember)
    );
}

// ---- when Groups cannot start -------------------------------------------------

#[test]
fn the_page_says_why_groups_cannot_start_until_a_load_succeeds() {
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Unavailable(GroupProblem::NoKeychain));
    assert_eq!(view.unavailable, Some(GroupProblem::NoKeychain));
    assert!(!view.loaded);
    let words = GroupProblem::NoKeychain.message();
    assert!(words.contains("Try again"), "{words}");
    assert!(GroupProblem::NoNetwork.message().contains("Try again"));
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: None,
    });
    assert_eq!(view.unavailable, None);
    assert!(view.loaded);
    view.apply(GroupEvent::Relay(Some("https://relay.example.com/".into())));
    assert_eq!(view.relay.as_deref(), Some("https://relay.example.com/"));
}

// ---- review fixes: what one computer can make the others accept -------------

/// A grant signed by `author` that names no earlier operation, as if written
/// without having seen anything, with whatever clock the author likes.
fn unseen_grant(
    shared: &Shared,
    author: u8,
    at: i64,
    key: u8,
    copies: &[(u8, &[u8])],
) -> KnowledgeOp {
    sign_knowledge(UnsignedKnowledge {
        group: shared.roster.group,
        lane: shared.lane,
        author: device(author),
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(at),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: KnowledgeBody::KeyGrant {
            key: OpHash([key; 32]),
            grants: copies
                .iter()
                .map(|(n, sealed)| (device(*n), Bytes::from(sealed.to_vec())))
                .collect(),
        },
    })
}

fn shuffled_knowledge(ops: &[KnowledgeOp], seed: u64) -> Vec<KnowledgeOp> {
    let mut out = ops.to_vec();
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    for i in (1..out.len()).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let j = usize::try_from(state >> 33).expect("fits") % (i + 1);
        out.swap(i, j);
    }
    out
}

#[test]
fn a_rubbish_key_copy_with_an_early_clock_never_replaces_or_hides_the_honest_one() {
    let log = family_with_roles();
    let mut shared = Shared::new(&log);
    let key = OpHash([1; 32]);
    // Mum hands the family's key to the three readers.
    shared.push(device(1), 3_000, grant_body(1, &[1, 2, 3]));
    // Grandad's computer (a viewer) claims the same key at the start of time,
    // naming nothing it has seen, with copies nobody can open.
    let poisoned = unseen_grant(
        &shared,
        3,
        0,
        1,
        &[(1, b"rubbish"), (2, b"rubbish"), (3, b"rubbish")],
    );
    shared.ops.push(poisoned);
    for seed in 0..12 {
        let ops = shuffled_knowledge(&shared.ops, seed);
        let view = fold_knowledge(&shared.roster, shared.lane, &ops, &FakeVerifier);
        let lane_key = &view.keys[&key];
        for n in [1, 2] {
            assert_eq!(
                lane_key.grants[&device(n)],
                Bytes::from(vec![n, 1]),
                "the copy older code reads is Mum's (seed {seed})"
            );
            assert_eq!(
                lane_key.copies_for(&device(n)),
                [&Bytes::from(vec![n, 1]), &Bytes::from(b"rubbish".to_vec())],
                "every copy is kept, the honest one first"
            );
            assert_eq!(
                lane_key.copies[&device(n)][&device(1)],
                Bytes::from(vec![n, 1])
            );
        }
    }
}

#[test]
fn someone_who_left_cannot_swap_the_copies_of_a_key_the_group_still_reads() {
    let mut log = family_of_three();
    let mut shared = Shared::new(&log);
    shared.push(device(1), 3_000, grant_body(1, &[1, 2, 3]));
    log.push(
        device(1),
        4_000,
        MembershipBody::RemovePerson { person: person(3) },
    );
    shared.roster = log.state();
    // Sam's computer, now out of the group, replays a grant "from the start".
    let replayed = unseen_grant(&shared, 3, 0, 1, &[(1, b"rubbish"), (2, b"rubbish")]);
    shared.ops.push(replayed);
    for seed in 0..12 {
        let ops = shuffled_knowledge(&shared.ops, seed);
        let view = fold_knowledge(&shared.roster, shared.lane, &ops, &FakeVerifier);
        let lane_key = &view.keys[&OpHash([1; 32])];
        assert_eq!(
            lane_key.grants[&device(2)],
            Bytes::from(vec![2, 1]),
            "seed {seed}"
        );
        assert_eq!(lane_key.copies_for(&device(2)).len(), 2);
    }
}

#[test]
fn a_key_is_handed_on_only_by_a_computer_that_holds_it_or_may_add() {
    let log = family_with_roles();
    let mut shared = Shared::new(&log);
    let key = OpHash([1; 32]);
    // The key goes to Mum and Dad only; Grandad (a viewer) was never given it.
    shared.push(device(1), 3_000, grant_body(1, &[1, 2]));
    // Having seen that, his computer names more holders for it.
    let meddling = shared.push(
        device(3),
        3_100,
        KnowledgeBody::KeyGrant {
            key,
            grants: vec![
                (device(2), Bytes::from(b"rubbish".to_vec())),
                (device(9), Bytes::from(vec![9])),
            ],
        },
    );
    let view = shared.view();
    assert_eq!(
        view.rejected.get(&meddling.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    let lane_key = &view.keys[&key];
    assert_eq!(lane_key.granted_by, BTreeSet::from([device(1)]));
    assert_eq!(lane_key.copies_for(&device(2)), [&Bytes::from(vec![2, 1])]);
    assert!(!lane_key.grants.contains_key(&device(9)));
    assert!(lane_key.usable(&Space::Group.audience(&shared.roster)));
}

#[test]
fn honest_grants_still_work_for_every_role_that_makes_them() {
    let mut log = family_with_roles();
    let mut shared = Shared::new(&log);
    shared.push(device(1), 3_000, grant_body(1, &[1, 2, 3]));
    // Grandad (a viewer who holds the key) adds a second computer and hands it on.
    log.push(
        device(3),
        3_500,
        MembershipBody::AddDevice {
            person: person(3),
            device: device(13),
            name: "Grandad's tablet".into(),
            invite: None,
        },
    );
    shared.roster = log.state();
    assert!(shared.roster.admits(&device(13)));
    let passed_on = shared.push(device(3), 3_600, grant_body(1, &[13]));
    // A viewer may also need a key of its own (to take back something it shared
    // before it became a viewer, after the old key was retired).
    let fresh = shared.push(device(3), 3_700, grant_body(5, &[1, 2, 3, 13]));
    // The contributor's own key, and an admin handing an existing key to someone.
    let own = shared.push(device(4), 3_800, grant_body(6, &[1, 2, 3, 13, 4]));
    let view = shared.view();
    for op in [&passed_on, &fresh, &own] {
        assert_eq!(view.rejected.get(&op.hash()), None);
    }
    assert_eq!(
        view.keys[&OpHash([1; 32])].grants[&device(13)],
        Bytes::from(vec![13, 1])
    );
    assert_eq!(
        view.keys[&OpHash([1; 32])].missing(&current_devices(&shared.roster)),
        BTreeSet::from([device(4)]),
        "only the contributor, who never gets the readers' key"
    );
    assert!(view.keys.contains_key(&OpHash([5; 32])) && view.keys.contains_key(&OpHash([6; 32])));

    // A key granted before its author left is still there afterwards.
    log.push(
        device(1),
        4_000,
        MembershipBody::RemovePerson { person: person(4) },
    );
    shared.roster = log.state();
    let view = shared.view();
    assert_eq!(view.rejected.get(&own.hash()), None);
    assert_eq!(view.keys[&OpHash([6; 32])].grants.len(), 5);
}

#[test]
fn oversized_grants_are_refused() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let fat = shared.push(
        device(2),
        3_000,
        KnowledgeBody::KeyGrant {
            key: OpHash([1; 32]),
            grants: vec![(device(1), Bytes::from(vec![0; MAX_SEALED_KEY_BYTES + 1]))],
        },
    );
    let wide = shared.push(
        device(3),
        3_100,
        KnowledgeBody::KeyGrant {
            key: OpHash([2; 32]),
            grants: (0..=MAX_KEY_GRANTS)
                .map(|n| {
                    let mut id = [0u8; 32];
                    id[..8].copy_from_slice(&(n as u64).to_le_bytes());
                    (DeviceId(id), Bytes::from(vec![1]))
                })
                .collect(),
        },
    );
    let fine = shared.push(
        device(1),
        3_200,
        KnowledgeBody::KeyGrant {
            key: OpHash([3; 32]),
            grants: vec![(device(1), Bytes::from(vec![0; MAX_SEALED_KEY_BYTES]))],
        },
    );
    let view = shared.view();
    for op in [&fat, &wide] {
        assert_eq!(
            view.rejected.get(&op.hash()),
            Some(&KnowledgeRejection::InvalidDetail)
        );
    }
    assert_eq!(view.rejected.get(&fine.hash()), None);
    assert_eq!(
        view.keys.keys().copied().collect::<Vec<_>>(),
        [OpHash([3; 32])]
    );
}

#[test]
fn an_admin_with_no_computer_left_does_not_count_as_someone_who_can_manage() {
    // Mum and Dad are both admins; Sam is a member.
    let mut log = two_admins();
    // Mum removes Dad's only computer. That is allowed: she can still manage.
    let strip = log.push(
        device(1),
        3_000,
        MembershipBody::RemoveDevice { device: device(2) },
    );
    let state = log.state();
    assert!(state.applied.contains(&strip.hash()));
    assert_eq!(state.admin_count(), 1, "Dad can sign nothing now");
    assert!(state.needs_second_admin());
    // Now Mum may neither leave, step down, nor remove her own last computer:
    // each would leave Sam in a group nobody can ever manage again.
    let leave = log.push(
        device(1),
        3_100,
        MembershipBody::RemovePerson { person: person(1) },
    );
    let demote = log.push(
        device(1),
        3_200,
        MembershipBody::ChangeRole {
            person: person(1),
            role: Role::Member,
        },
    );
    let unplug = log.push(
        device(1),
        3_300,
        MembershipBody::RemoveDevice { device: device(1) },
    );
    let state = log.state();
    for op in [&leave, &demote, &unplug] {
        assert_eq!(
            state.rejected.get(&op.hash()),
            Some(&Rejection::WouldLeaveNoAdmin)
        );
    }
    assert!(state.admits(&device(1)));
    for seed in 0..20 {
        assert_eq!(
            roster(&fold(log.group, &shuffled(&log.ops, seed), &FakeVerifier)),
            roster(&state),
            "seed {seed}"
        );
    }
    // Dad, who cannot manage anyway, can still be demoted or removed.
    let tidy = log.push(
        device(1),
        3_400,
        MembershipBody::ChangeRole {
            person: person(2),
            role: Role::Member,
        },
    );
    assert!(log.state().applied.contains(&tidy.hash()));
}

#[test]
fn the_only_admin_cannot_remove_their_last_computer_while_others_remain() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    let unplug = log.push(
        device(1),
        3_000,
        MembershipBody::RemoveDevice { device: device(1) },
    );
    assert_eq!(
        log.state().rejected.get(&unplug.hash()),
        Some(&Rejection::WouldLeaveNoAdmin)
    );
    // With a second computer, replacing the first one is fine.
    log.push(
        device(1),
        3_100,
        MembershipBody::AddDevice {
            person: person(1),
            device: device(11),
            name: "Mum's new laptop".into(),
            invite: None,
        },
    );
    let replace = log.push(
        device(11),
        3_200,
        MembershipBody::RemoveDevice { device: device(1) },
    );
    let state = log.state();
    assert!(state.applied.contains(&replace.hash()));
    assert_eq!(state.admin_count(), 1);
    // A member's last computer was never the group's problem.
    let members = log.push(
        device(11),
        3_300,
        MembershipBody::RemoveDevice { device: device(2) },
    );
    assert!(log.state().applied.contains(&members.hash()));
    // Alone in the group, the admin may remove their only computer (it ends).
    let mut alone = Log::family();
    let last = alone.push(
        device(1),
        3_000,
        MembershipBody::RemoveDevice { device: device(1) },
    );
    assert!(alone.state().applied.contains(&last.hash()));
}

#[test]
fn everything_built_on_a_rejected_operation_is_rejected_whatever_the_hash_order() {
    let mut log = Log::family();
    log.add(2, Role::Member, 2_000);
    let base = log.state();
    // Dad's computer signs two histories: both are set aside.
    let forks: Vec<MembershipOp> = ["One", "Two"]
        .into_iter()
        .map(|name| {
            sign(base.draft(
                device(2),
                Timestamp(2_500),
                MembershipBody::AddDevice {
                    person: person(2),
                    device: device(22),
                    name: name.into(),
                    invite: None,
                },
            ))
        })
        .collect();
    // Mum's computer builds three operations on one of them. Hashes decide the
    // order operations are looked at, so try many.
    for nonce in 0..40 {
        let mut ops = log.ops.clone();
        ops.extend(forks.iter().cloned());
        let mut draft = base.draft(
            device(1),
            Timestamp(3_000 + nonce),
            MembershipBody::Rename { name: "X".into() },
        );
        draft.deps.push(forks[0].hash());
        let mut chain = vec![sign(draft)];
        for step in 1..3 {
            let prev = chain.last().expect("one so far");
            chain.push(sign(UnsignedOp {
                group: log.group,
                author: device(1),
                seq: prev.unsigned.seq + 1,
                prev: Some(prev.hash()),
                deps: Vec::new(),
                at: Timestamp(3_000 + nonce + step),
                body: MembershipBody::Rename { name: "Y".into() },
            }));
        }
        ops.extend(chain.iter().cloned());
        let state = fold(log.group, &ops, &FakeVerifier);
        for op in &chain {
            assert_eq!(
                state.rejected.get(&op.hash()),
                Some(&Rejection::ParentRejected),
                "nonce {nonce}"
            );
        }
        assert!(
            state.pending.is_empty(),
            "nothing waits for history that never comes"
        );
        assert_eq!(state.name, "Family");
    }
}

/// Counts signature checks, to show a history is not checked again on each fold.
struct CountingVerifier(std::sync::atomic::AtomicUsize);

impl SignatureVerifier for CountingVerifier {
    fn verify(&self, signer: &DeviceId, message: &[u8], signature: &Signature) -> bool {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        fake_signature(signer, message) == *signature
    }
}

#[test]
fn a_membership_signature_is_checked_once_however_often_the_history_is_folded() {
    let mut log = two_admins();
    log.push(
        device(2),
        3_000,
        MembershipBody::Rename {
            name: "Smiths".into(),
        },
    );
    // Fresh copies, as loaded from disk: nothing remembered yet.
    let saved = serde_json::to_string(&log.ops).unwrap();
    let ops: Vec<MembershipOp> = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        ops, log.ops,
        "the saved form is unchanged and reads back equal"
    );
    assert!(
        !saved.contains("signed"),
        "what is remembered is never saved"
    );
    let verifier = CountingVerifier(std::sync::atomic::AtomicUsize::new(0));
    let first = fold(log.group, &ops, &verifier);
    let checks = verifier.0.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(checks, ops.len());
    let second = fold(log.group, &ops, &verifier);
    assert_eq!(
        verifier.0.load(std::sync::atomic::Ordering::Relaxed),
        checks
    );
    assert_eq!(first, second);
    assert_eq!(first, log.state());

    // A forged signature is remembered as forged, and a changed operation is
    // judged afresh, never by what was remembered for the original.
    let mut forged = ops[1].clone();
    assert!(forged.signed_by_author(&FakeVerifier));
    forged.signature = Signature([0; 64]);
    assert!(!forged.signed_by_author(&FakeVerifier));
    let mut altered = ops[1].clone();
    altered.unsigned.at = Timestamp(1);
    assert!(!altered.signed_by_author(&FakeVerifier));
    let state = fold(log.group, &[forged.clone()], &FakeVerifier);
    assert_eq!(
        state.rejected.get(&forged.hash()),
        Some(&Rejection::BadSignature)
    );
}

#[test]
fn leaving_or_finishing_a_pairing_takes_the_code_picture_down_with_the_link() {
    let log = Log::family();
    let ready = || GroupEvent::InviteReady {
        link: "sovra://join/abc".into(),
        expires_at: Timestamp(10_000),
        qr: vec![vec![true, false]],
    };
    for finished in [
        PairingStep::Cancel,
        PairingStep::Failed(PairingFailure::Expired),
    ] {
        let mut view = GroupsView::default();
        view.apply(GroupEvent::Loaded {
            this_computer: device(1),
            group: Some(log.state()),
        });
        view.apply(ready());
        assert!(view.invite.is_some() && !view.invite_qr.is_empty());
        view.apply(GroupEvent::Pairing(finished));
        assert_eq!(view.invite, None);
        assert_eq!(view.invite_qr, Vec::<Vec<bool>>::new());
    }
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Loaded {
        this_computer: device(1),
        group: Some(log.state()),
    });
    view.apply(ready());
    view.apply(GroupEvent::LeftGroup);
    assert_eq!(view.invite, None);
    assert_eq!(view.invite_qr, Vec::<Vec<bool>>::new());
}

#[test]
fn notes_are_found_by_words_spread_over_their_text_sharer_and_topics() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    shared.push(
        device(2),
        5_000,
        KnowledgeBody::Share {
            text: "The boiler service is on 12 March".into(),
            about: vec!["House".into(), "Heating".into()],
            valid_at: None,
            replaces: Vec::new(),
        },
    );
    shared.share(device(3), 6_000, "Grandad's birthday is 4 June", Vec::new());
    let mut view = GroupsView::default();
    view.apply(GroupEvent::Knowledge(
        shared.view().details.values().cloned().collect(),
    ));
    let place = |word: &str| {
        view.knowledge
            .iter()
            .position(|detail| detail.text.contains(word))
            .expect("shared above")
    };
    let (boiler, birthday) = (place("boiler"), place("birthday"));
    assert_eq!(view.notes_matching("   "), [0, 1], "an empty box shows all");
    // One word from the text, one from a topic, one from who shared it.
    assert_eq!(view.notes_matching("BOILER heating  person"), [boiler]);
    assert_eq!(view.notes_matching("computer 3"), [birthday]);
    assert_eq!(view.notes_matching("boiler birthday"), Vec::<usize>::new());
    // A word is never matched across two fields.
    assert_eq!(view.notes_matching("marchperson"), Vec::<usize>::new());
}

#[test]
fn the_lane_map_is_kept_with_the_roster_and_never_goes_stale() {
    let mut log = family_of_three();
    let roster = log.state();
    let first = lane_map(&roster);
    assert_eq!(first.len(), 4, "the group and three pairs");
    assert!(
        std::sync::Arc::ptr_eq(&first, &lane_map(&roster)),
        "worked out once"
    );
    assert_eq!(lanes_of(&roster), *first);
    // A copy of the roster whose people change gets the right map, not the old one.
    let mut changed = roster.clone();
    changed.people.remove(&person(3));
    assert_eq!(lane_map(&changed).len(), 2);
    assert_eq!(
        space_of_lane(
            &changed,
            &Space::pair(person(1), person(3)).lane(&log.group)
        ),
        None
    );
    // Remembering the map changes neither what a roster equals nor how it is saved.
    assert_eq!(roster, log.state());
    let saved = serde_json::to_string(&roster).unwrap();
    assert_eq!(saved, serde_json::to_string(&log.state()).unwrap());
    log.add(4, Role::Member, 5_000);
    assert_eq!(lane_map(&log.state()).len(), 7);
}

#[test]
fn many_saved_artifacts_are_judged_against_many_shared_ones_as_before() {
    // The check as it was first written: every candidate's whole history first.
    fn reference(
        local_id: &str,
        shared_from: &str,
        title: &str,
        content: &str,
        me: &DeviceId,
        shared: &[SharedArtifact],
    ) -> SharingState {
        let copied = OpHash::from_hex(shared_from)
            .ok()
            .filter(|id| shared.iter().any(|a| a.id == *id));
        let link = copied.or_else(|| {
            shared
                .iter()
                .filter(|a| !local_id.is_empty() && a.author == *me && a.origin == local_id)
                .max_by_key(|a| (a.shared_at, a.id))
                .map(|a| a.id)
        });
        let Some(link) = link else {
            return SharingState::NotShared;
        };
        if shared.iter().any(|c| {
            c.is_latest()
                && lineage_ids(c.id, shared).contains(&link)
                && c.title == title.trim()
                && &*c.content == content
        }) {
            SharingState::UpToDate
        } else {
            SharingState::Changed { version_of: link }
        }
    }

    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let me = device(2);
    let mut ids = Vec::new();
    // 50 artifacts of 4 versions each: 200 shared versions.
    for n in 0..50_i64 {
        let mut previous = Vec::new();
        for version in 0..4_i64 {
            let author = if version % 2 == 0 { me } else { device(3) };
            let id = shared
                .push(
                    author,
                    3_000 + n * 10 + version,
                    KnowledgeBody::ShareArtifact {
                        title: format!("List {n}"),
                        kind: crate::artifacts::ArtifactKind::Checklist,
                        language: String::new(),
                        content: format!("list {n} version {version}").into(),
                        replaces: previous.clone(),
                        origin: if author == me {
                            format!("art-{n}")
                        } else {
                            String::new()
                        },
                    },
                )
                .hash();
            previous = vec![id];
            ids.push(id);
        }
    }
    let all = shared.view().shared_artifacts();
    assert_eq!(all.len(), 200);
    let mut seen = BTreeSet::new();
    for n in 0..100_usize {
        let local_id = format!("art-{n}");
        let from = if n % 3 == 0 {
            ids[n * 2].to_hex()
        } else {
            String::new()
        };
        let title = format!(" List {} ", n % 60);
        let content = format!("list {} version {}", n % 60, 3 - n % 4);
        let got = sharing_state(&local_id, &from, &title, &content, &me, &all);
        assert_eq!(
            got,
            reference(&local_id, &from, &title, &content, &me, &all),
            "artifact {n}"
        );
        seen.insert(match got {
            SharingState::NotShared => 0,
            SharingState::UpToDate => 1,
            SharingState::Changed { .. } => 2,
        });
    }
    assert_eq!(seen.len(), 3, "the cases cover all three answers");
}

/// The text of a shared artifact is reference-counted in memory, and is still
/// written and read as the plain string older versions and saved groups use.
#[test]
fn a_shared_artifacts_text_is_shared_in_memory_and_plain_on_disk() {
    let body = KnowledgeBody::ShareArtifact {
        title: "Packing list".into(),
        kind: crate::artifacts::ArtifactKind::Document,
        language: "markdown".into(),
        content: "- passports\n- chargers".into(),
        replaces: Vec::new(),
        origin: String::new(),
    };
    let json = serde_json::to_value(&body).expect("encodes");
    assert_eq!(json["content"], "- passports\n- chargers");
    let old = r#"{"op":"share_artifact","title":"Packing list","kind":"document","language":"markdown","content":"- passports\n- chargers","replaces":[]}"#;
    assert_eq!(
        serde_json::to_string(&body).expect("encodes"),
        old,
        "byte for byte what was written before"
    );
    let back: KnowledgeBody = serde_json::from_str(old).expect("an older record still reads");
    assert_eq!(back, body);
    let KnowledgeBody::ShareArtifact { content, .. } = &body else {
        unreachable!()
    };
    let copy = content.clone();
    assert!(
        std::sync::Arc::ptr_eq(content, &copy),
        "a copy is a pointer"
    );
}

/// A catch-up starts by comparing what each side holds in a few bytes; only
/// lanes both computers may hold count, and any difference is noticed.
#[test]
fn two_computers_compare_what_they_hold_without_listing_it() {
    let log = family_of_three();
    let roster = log.state();
    let mut shared = Shared::new(&log);
    shared.share(
        device(2),
        3_000,
        "The boiler is serviced in March",
        Vec::new(),
    );
    shared.share(device(3), 3_100, "Bins go out on Tuesday", Vec::new());
    let group_ops = shared.ops.clone();

    // Something just between people 1 and 2, which computer 3 never holds.
    let pair = Space::pair(person(1), person(2));
    let private = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: pair.lane(&log.group),
        author: device(1),
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(3_200),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: share_body("A surprise for person 3", Vec::new()),
    });
    let with_private: Vec<KnowledgeOp> = group_ops.iter().cloned().chain([private]).collect();

    let ones = knowledge_digests(&with_private);
    let twos = knowledge_digests(&with_private);
    let threes = knowledge_digests(&group_ops);
    assert_eq!(ones.len(), 2, "one digest per lane");
    assert!(same_knowledge(
        &roster,
        (&device(1), &ones),
        (&device(2), &twos)
    ));
    // Computer 3 lacks the private lane, and that is as it should be.
    assert!(same_knowledge(
        &roster,
        (&device(1), &ones),
        (&device(3), &threes)
    ));
    assert!(same_knowledge(
        &roster,
        (&device(3), &threes),
        (&device(1), &ones)
    ));

    // One note short in the group's lane: noticed from either side.
    let behind = knowledge_digests(&group_ops[..1]);
    assert!(!same_knowledge(
        &roster,
        (&device(1), &ones),
        (&device(3), &behind)
    ));
    assert!(!same_knowledge(
        &roster,
        (&device(3), &behind),
        (&device(1), &ones)
    ));
    // Nothing at all on one side, and the private lane missing where it belongs.
    let nothing = BTreeMap::new();
    assert!(!same_knowledge(
        &roster,
        (&device(1), &ones),
        (&device(3), &nothing)
    ));
    assert!(!same_knowledge(
        &roster,
        (&device(1), &ones),
        (&device(2), &threes)
    ));

    // The same set gives the same digest in any order; a different one does not.
    let hashes: BTreeSet<OpHash> = group_ops.iter().map(KnowledgeOp::hash).collect();
    let digest = SetDigest::of(&hashes);
    assert_eq!(digest.count, 2);
    let fewer: BTreeSet<OpHash> = hashes.iter().take(1).copied().collect();
    assert_ne!(SetDigest::of(&fewer), digest);
    assert_eq!(SetDigest::of(&BTreeSet::new()).count, 0);
}

/// The check travels as JSON like every other message, and a Sovra from before
/// it cannot read it, which is how the asker learns to send the full list.
#[test]
fn the_sync_check_round_trips_and_older_versions_cannot_read_it() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    shared.share(
        device(2),
        3_000,
        "The boiler is serviced in March",
        Vec::new(),
    );
    let request = PeerRequest::SyncCheck {
        group: log.group,
        membership: SetDigest::of(&log.ops.iter().map(MembershipOp::hash).collect()),
        knowledge: knowledge_digests(&shared.ops),
        contributor_lanes: BTreeMap::new(),
        from: PeerAddress {
            device: device(2),
            relay: None,
            addrs: Vec::new(),
        },
    };
    let json = serde_json::to_string(&request).expect("encodes");
    assert!(json.contains(r#""request":"sync_check""#));
    assert_eq!(
        serde_json::from_str::<PeerRequest>(&json).expect("decodes"),
        request
    );
    assert!(
        json.len() < 1_000,
        "small whatever the history: {}",
        json.len()
    );
    let answer = PeerResponse::SyncChecked { same: true };
    let json = serde_json::to_string(&answer).expect("encodes");
    assert_eq!(
        serde_json::from_str::<PeerResponse>(&json).expect("decodes"),
        answer
    );
    // What an older Sovra knows of: the old requests still read as they did.
    let old = PeerRequest::Sync {
        group: log.group,
        membership: BTreeSet::new(),
        knowledge: BTreeSet::new(),
        from: PeerAddress {
            device: device(2),
            relay: None,
            addrs: Vec::new(),
        },
    };
    let old_json = serde_json::to_string(&old).expect("encodes");
    assert_eq!(
        serde_json::from_str::<PeerRequest>(&old_json).expect("decodes"),
        old
    );
}

/// Answering a catch-up copies only what fits the round, in order.
#[test]
fn a_round_copies_only_the_operations_it_keeps() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    for n in 0..4_i64 {
        shared.share_artifact(device(2), 3_000 + n, &"x".repeat(1_000), Vec::new());
    }
    let ops = shared.ops.clone();
    let size = |op: &KnowledgeOp| serde_json::to_vec(op).expect("plain data").len();
    let budget = size(&ops[0]) + size(&ops[1]) + 10;
    assert_eq!(
        take_within_budget(&ops, budget),
        within_budget(ops.clone(), budget).0
    );
    assert_eq!(take_within_budget(&ops, 1).len(), 1, "always progress");
    assert_eq!(take_within_budget(&ops, usize::MAX), ops);
    assert_eq!(take_within_budget(&[], 10), Vec::new());
}

// ---- Stage 1 overhaul tests ------------------------------------------------

fn draft_knowledge_at(
    view: &KnowledgeView,
    author: DeviceId,
    at: i64,
    membership_heads: Vec<OpHash>,
    body: KnowledgeBody,
) -> KnowledgeOp {
    let mut unsigned = view.draft(author, Timestamp(at), body).expect("lane");
    unsigned.membership_heads = membership_heads;
    sign_knowledge(unsigned)
}

#[test]
fn invite_ids_reject_reuse_for_other_people_or_devices_and_cross_person_device_readd_is_refused() {
    let mut log = Log::family();
    let inv = InviteId([0x77; 32]);
    let add_p2 = log.push(
        device(1),
        2_000,
        MembershipBody::AddPerson {
            person: person(2),
            name: "Dad".into(),
            role: Role::Member,
            invite: Some(inv),
        },
    );
    assert!(log.state().applied.contains(&add_p2.hash()));
    // Reusing the same invite for a different person is rejected.
    let wrong_person = log.push(
        device(1),
        2_010,
        MembershipBody::AddPerson {
            person: person(3),
            name: "Sam".into(),
            role: Role::Member,
            invite: Some(inv),
        },
    );
    assert_eq!(
        log.state().rejected.get(&wrong_person.hash()),
        Some(&Rejection::InviteAlreadyUsed)
    );
    // Same person binding their device to the same invite is allowed.
    let add_d2 = log.push(
        device(1),
        2_020,
        MembershipBody::AddDevice {
            person: person(2),
            device: device(2),
            name: "Dad PC".into(),
            invite: Some(inv),
        },
    );
    assert!(log.state().applied.contains(&add_d2.hash()));
    // Reusing the invite for a second distinct device is rejected.
    let second_dev = log.push(
        device(1),
        2_030,
        MembershipBody::AddDevice {
            person: person(2),
            device: device(22),
            name: "Dad Laptop".into(),
            invite: Some(inv),
        },
    );
    assert_eq!(
        log.state().rejected.get(&second_dev.hash()),
        Some(&Rejection::InviteAlreadyUsed)
    );
    // Removing device 2 and trying to re-add it under a different person is rejected.
    log.push(
        device(1),
        2_040,
        MembershipBody::RemoveDevice { device: device(2) },
    );
    log.add(3, Role::Member, 2_050);
    let hijack = log.push(
        device(1),
        2_060,
        MembershipBody::AddDevice {
            person: person(3),
            device: device(2),
            name: "Hijacked".into(),
            invite: None,
        },
    );
    assert_eq!(
        log.state().rejected.get(&hijack.hash()),
        Some(&Rejection::AlreadyPresent)
    );
    // Same person re-adding their own former device still works.
    let restore = log.push(
        device(1),
        2_070,
        MembershipBody::AddDevice {
            person: person(2),
            device: device(2),
            name: "Dad PC back".into(),
            invite: None,
        },
    );
    assert!(log.state().applied.contains(&restore.hash()));
    // Deterministic joiner_person_id.
    let p_a = joiner_person_id(&log.group, &[5; 16], &device(42));
    let p_b = joiner_person_id(&log.group, &[5; 16], &device(42));
    let p_c = joiner_person_id(&log.group, &[6; 16], &device(42));
    assert_eq!(p_a, p_b);
    assert_ne!(p_a, p_c);
}

#[test]
fn bytes_shares_storage_via_arc_and_serializes_lowercase_hex() {
    let raw = vec![0x00, 0xab, 0xcd, 0xff];
    let b1 = Bytes::from(raw);
    let b2 = b1.clone();
    assert!(std::sync::Arc::ptr_eq(&b1.0, &b2.0));
    assert_eq!(b1.as_slice(), &[0x00, 0xab, 0xcd, 0xff]);
    assert_eq!(b1.len(), 4);
    assert!(!b1.is_empty());
    assert!(Bytes::default().is_empty());
    let encoded = serde_json::to_string(&b1).unwrap();
    assert_eq!(encoded, "\"00abcdff\"");
    assert_eq!(serde_json::from_str::<Bytes>(&encoded).unwrap(), b1);
}

#[test]
fn causal_roster_preserves_pre_demotion_history_and_admin_redactions() {
    let mut log = family_of_three();
    let heads_member = log.state().heads;
    let lane = Space::Group.lane(&log.group);
    let empty_open = BTreeMap::new();
    let mut ops: Vec<KnowledgeOp> = Vec::new();

    // Person 2 (Member) writes k1 citing pre-demotion roster.
    let v0 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let k1 = draft_knowledge_at(
        &v0,
        device(2),
        3_000,
        heads_member,
        share_body("Boiler service on Tuesday", Vec::new()),
    );
    ops.push(k1.clone());

    // Person 1 (Admin) also writes k2; Person 3 (Admin? promote first) redacts k2 before demotion.
    let promo = log.push(
        device(1),
        3_050,
        MembershipBody::ChangeRole {
            person: person(3),
            role: Role::Admin,
        },
    );
    assert!(log.state().applied.contains(&promo.hash()));
    let heads_p3_admin = log.state().heads;
    let v1 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let k2 = draft_knowledge_at(
        &v1,
        device(1),
        3_100,
        heads_p3_admin.clone(),
        share_body("Secret pin 9999", Vec::new()),
    );
    ops.push(k2.clone());
    let v2 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let redact_k2 = draft_knowledge_at(
        &v2,
        device(3),
        3_150,
        heads_p3_admin,
        KnowledgeBody::Redact { detail: k2.hash() },
    );
    ops.push(redact_k2);

    // Demote person 2 -> Viewer and person 3 -> Viewer, and later remove person 3.
    log.push(
        device(1),
        3_200,
        MembershipBody::ChangeRole {
            person: person(2),
            role: Role::Viewer,
        },
    );
    log.push(
        device(1),
        3_210,
        MembershipBody::ChangeRole {
            person: person(3),
            role: Role::Viewer,
        },
    );
    let heads_demoted = log.state().heads;
    // Person 1 replaces k1 after person 2 was demoted: lineage stays intact.
    let v3 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let k1_v2 = draft_knowledge_at(
        &v3,
        device(1),
        3_250,
        heads_demoted.clone(),
        share_body("Boiler service on Wednesday", vec![k1.hash()]),
    );
    ops.push(k1_v2.clone());

    // Post-demotion write by person 2 citing demoted roster is rejected.
    let post_demotion = draft_knowledge_at(
        &v3,
        device(2),
        3_260,
        heads_demoted,
        share_body("Should be rejected", Vec::new()),
    );
    ops.push(post_demotion.clone());

    // Remove person 3 entirely.
    log.push(
        device(1),
        3_300,
        MembershipBody::RemovePerson { person: person(3) },
    );
    let heads_after_rem = log.state().heads;

    // Post-removal write by person 1, then removed device 3 tries to redact it
    // (once with post-removal heads, once cheating with pre-removal heads).
    let v4 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let k_after = draft_knowledge_at(
        &v4,
        device(1),
        3_350,
        heads_after_rem.clone(),
        share_body("Post-removal note", Vec::new()),
    );
    ops.push(k_after.clone());
    let v5 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let bad_redact_new = draft_knowledge_at(
        &v5,
        device(3),
        3_360,
        heads_after_rem,
        KnowledgeBody::Redact {
            detail: k_after.hash(),
        },
    );
    let bad_redact_stale = draft_knowledge_at(
        &v5,
        device(3),
        3_361,
        vec![promo.hash()],
        KnowledgeBody::Redact {
            detail: k_after.hash(),
        },
    );
    ops.push(bad_redact_new.clone());

    let final_view = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let mut ops_stale = ops[..ops.len() - 1].to_vec();
    ops_stale.push(bad_redact_stale.clone());
    let stale_view = fold_space_with_membership(
        &log.state(),
        &log.ops,
        Space::Group,
        &ops_stale,
        &FakeVerifier,
        &empty_open,
    );
    assert_eq!(lane, Space::Group.lane(&log.group));
    assert!(final_view.details.contains_key(&k1.hash()));
    assert_eq!(
        final_view.details[&k1.hash()].status,
        DetailStatus::Replaced {
            by: vec![k1_v2.hash()]
        }
    );
    assert_eq!(
        final_view.details[&k2.hash()].status,
        DetailStatus::Redacted
    );
    assert_eq!(final_view.details[&k2.hash()].text, "");
    assert_eq!(
        final_view.rejected.get(&post_demotion.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert_eq!(
        final_view.rejected.get(&bad_redact_new.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert_eq!(
        stale_view.rejected.get(&bad_redact_stale.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert_eq!(
        final_view.details[&k_after.hash()].status,
        DetailStatus::Current
    );
}

#[test]
fn removed_department_member_cannot_write_to_department_and_sealed_mode_enforces_sealing() {
    use crate::swarm::department::DepartmentId;
    let mut log = family_of_three();
    let legal = DepartmentId::new("legal").expect("slug");
    let dept_id = department_ref(&log.group, &legal);
    let space = Space::Department { id: dept_id };
    log.push(
        device(1),
        3_000,
        MembershipBody::SetDepartment {
            slug: legal.clone(),
            name: "Legal".into(),
            members: BTreeSet::from([person(1), person(2)]),
        },
    );
    let heads_in = log.state().heads;
    let empty_open = BTreeMap::new();
    let mut ops = Vec::new();
    let v0 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        space,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let ok = draft_knowledge_at(
        &v0,
        device(2),
        3_050,
        heads_in,
        share_body("Initial legal note", Vec::new()),
    );
    ops.push(ok.clone());

    // Remove person 2 from Legal (still in group!).
    log.push(
        device(1),
        3_100,
        MembershipBody::SetDepartment {
            slug: legal,
            name: "Legal".into(),
            members: BTreeSet::from([person(1)]),
        },
    );
    let heads_out = log.state().heads;
    let v1 = fold_space_with_membership(
        &log.state(),
        &log.ops,
        space,
        &ops,
        &FakeVerifier,
        &empty_open,
    );
    let rejected_causal = draft_knowledge_at(
        &v1,
        device(2),
        3_150,
        heads_out,
        share_body("Unauthorized update", Vec::new()),
    );
    let rejected_legacy = draft_knowledge_at(
        &v1,
        device(2),
        3_151,
        Vec::new(),
        share_body("Legacy unauthorized update", Vec::new()),
    );
    let mut ops_causal = ops.clone();
    ops_causal.push(rejected_causal.clone());
    let mut ops_legacy = ops;
    ops_legacy.push(rejected_legacy.clone());

    let view = fold_space_with_membership(
        &log.state(),
        &log.ops,
        space,
        &ops_causal,
        &FakeVerifier,
        &empty_open,
    );
    let legacy_view = fold_space_with_membership(
        &log.state(),
        &log.ops,
        space,
        &ops_legacy,
        &FakeVerifier,
        &empty_open,
    );
    assert!(view.details.contains_key(&ok.hash()));
    assert_eq!(
        view.rejected.get(&rejected_causal.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert_eq!(
        legacy_view.rejected.get(&rejected_legacy.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );

    // Strict sealed mode rejects plaintext content ops and validates detached payload hashes.
    let detached_hash = ContentHash::of(b"encrypted-blob");
    let detached = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: space.lane(&log.group),
        author: device(1),
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(3_200),
        membership_heads: log.state().heads,
        payload_hash: Some(detached_hash),
        body: KnowledgeBody::Detached {
            key: OpHash([9; 32]),
            payload_hash: detached_hash,
            size: 14,
        },
    });
    let opened = BTreeMap::from([(
        detached.hash(),
        share_body("Opened detached legal note", Vec::new()),
    )]);
    let sealed_view = fold_space_sealed(
        &log.state(),
        &log.ops,
        space,
        [&ok, &detached],
        &FakeVerifier,
        &opened,
    );
    assert_eq!(
        sealed_view.rejected.get(&ok.hash()),
        Some(&KnowledgeRejection::NotAllowed)
    );
    assert!(sealed_view.details.contains_key(&detached.hash()));

    let bad_detached = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: space.lane(&log.group),
        author: device(1),
        seq: 2,
        prev: Some(detached.hash()),
        deps: Vec::new(),
        at: Timestamp(3_210),
        membership_heads: log.state().heads,
        payload_hash: Some(ContentHash::of(b"other")),
        body: KnowledgeBody::Detached {
            key: OpHash([9; 32]),
            payload_hash: detached_hash,
            size: 14,
        },
    });
    let bad_view = fold_space_sealed(
        &log.state(),
        &log.ops,
        space,
        [&detached, &bad_detached],
        &FakeVerifier,
        &opened,
    );
    assert_eq!(
        bad_view.rejected.get(&bad_detached.hash()),
        Some(&KnowledgeRejection::InvalidDetail)
    );
}

#[test]
fn corroborate_withdraw_and_redact_require_causal_deps_and_settlement_handles_withdrawals() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let base_note = shared.share(device(1), 3_000, "Call-out fee is 60", Vec::new());

    // Without deps naming base_note, Corroborate/Withdraw/Redact are rejected.
    let no_deps_corrob = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: shared.lane,
        author: device(2),
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(3_010),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: KnowledgeBody::Corroborate { detail: base_note },
    });
    let no_deps_withdraw = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: shared.lane,
        author: device(1),
        seq: 2,
        prev: Some(base_note),
        deps: Vec::new(),
        at: Timestamp(3_011),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: KnowledgeBody::Withdraw { detail: base_note },
    });
    // Wait: device(1)'s prev IS base_note so it sees base_note; use device(3) with no deps!
    let d3_no_deps_withdraw = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: shared.lane,
        author: device(3),
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(3_012),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: KnowledgeBody::Withdraw { detail: base_note },
    });
    let check_view = fold_knowledge(
        &shared.roster,
        shared.lane,
        &[
            shared.ops[0].clone(),
            no_deps_corrob.clone(),
            d3_no_deps_withdraw.clone(),
        ],
        &FakeVerifier,
    );
    assert_eq!(
        check_view.rejected.get(&no_deps_corrob.hash()),
        Some(&KnowledgeRejection::UnknownDetail)
    );
    assert_eq!(
        check_view.rejected.get(&d3_no_deps_withdraw.hash()),
        Some(&KnowledgeRejection::UnknownDetail)
    );
    drop(no_deps_withdraw);

    // Concurrent corrections b and c create a dispute; withdrawing b clears Disputed on c.
    let v0 = shared.view();
    let b = sign_knowledge(
        v0.draft(
            device(2),
            Timestamp(3_100),
            share_body("Call-out fee is 65", vec![base_note]),
        )
        .unwrap(),
    );
    let c = sign_knowledge(
        v0.draft(
            device(3),
            Timestamp(3_101),
            share_body("Call-out fee is 70", vec![base_note]),
        )
        .unwrap(),
    );
    shared.ops.extend([b.clone(), c.clone()]);
    assert_eq!(shared.view().disputes.len(), 1);
    shared.push(
        device(2),
        3_150,
        KnowledgeBody::Withdraw { detail: b.hash() },
    );
    let cleared = shared.view();
    assert_eq!(cleared.disputes.len(), 0);
    assert_eq!(cleared.details[&b.hash()].status, DetailStatus::Withdrawn);
    assert_eq!(cleared.details[&c.hash()].status, DetailStatus::Current);

    // Replacing a withdrawn item marks the old item Replaced.
    let replacement = shared.share(device(1), 3_200, "Call-out fee is 75", vec![b.hash()]);
    let replaced_view = shared.view();
    assert_eq!(
        replaced_view.details[&b.hash()].status,
        DetailStatus::Replaced {
            by: vec![replacement]
        }
    );
}

#[test]
fn files_templates_live_projects_counts_scored_search_and_redaction() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);

    // Invalid file manifests are rejected.
    let bad_names = ["", "../etc/passwd", "a/b.txt", "a\\b.txt"];
    for name in bad_names {
        let m = SharedFileManifest {
            file_name: name.into(),
            mime_type: "text/plain".into(),
            total_bytes: 10,
            root_hash: ContentHash::of(b"x"),
            chunks: vec![ContentHash::of(b"x")],
            preview_blob: None,
        };
        assert!(check_file_manifest(&m, "").is_err(), "{name:?}");
    }
    let too_big = SharedFileManifest {
        file_name: "big.bin".into(),
        mime_type: "application/octet-stream".into(),
        total_bytes: MAX_SHARED_FILE_BYTES + 1,
        root_hash: ContentHash::of(b"x"),
        chunks: Vec::new(),
        preview_blob: None,
    };
    assert!(check_file_manifest(&too_big, "").is_err());
    let wrong_chunks = SharedFileManifest {
        file_name: "ok.bin".into(),
        mime_type: "application/octet-stream".into(),
        total_bytes: FILE_CHUNK_BYTES as u64 + 1,
        root_hash: ContentHash::of(b"x"),
        chunks: vec![ContentHash::of(b"only-one")],
        preview_blob: None,
    };
    assert!(check_file_manifest(&wrong_chunks, "").is_err());

    let manifest = SharedFileManifest {
        file_name: "receipt.pdf".into(),
        mime_type: "application/pdf".into(),
        total_bytes: 512,
        root_hash: ContentHash::of(b"pdf"),
        chunks: vec![ContentHash::of(b"chunk0")],
        preview_blob: Some(ContentHash::of(b"thumb")),
    };
    let file_op = shared.push(
        device(1),
        3_000,
        KnowledgeBody::ShareFile {
            manifest,
            caption: "Boiler invoice".into(),
            replaces: Vec::new(),
            origin: String::new(),
        },
    );
    shared.push(
        device(2),
        3_010,
        KnowledgeBody::ShareTemplate {
            template: Template::Schedule {
                name: "Bin night".into(),
                cadence: "every Monday".into(),
                prompt: "Put the bins out".into(),
            },
            replaces: Vec::new(),
        },
    );
    shared.push(
        device(2),
        3_020,
        artifact_body("Boiler guide", "How to bleed the radiators.", Vec::new()),
    );
    shared.push(
        device(1),
        3_030,
        KnowledgeBody::ProjectOp {
            project_uid: "proj-1".into(),
            change: ProjectSyncBody::CreateOrUpdateMeta {
                project_uid: "proj-1".into(),
                name: "Kitchen".into(),
                about: "Refit plan".into(),
            },
        },
    );
    let view = shared.view();
    assert_eq!(view.shared_counts(), (0, 4));
    assert_eq!(
        view.shared_item_counts(),
        SharedCounts {
            details: 0,
            artifacts: 1,
            templates: 1,
            files: 1,
            live_projects: 1,
        }
    );
    let scored = view.search_artifacts_scored("boiler radiator", 5);
    assert_eq!(scored.len(), 1);
    assert!(scored[0].score > 0.0);
    // Repeated lookup uses cached index and matches exactly.
    assert_eq!(view.search_artifacts_scored("boiler radiator", 5), scored);

    // Redacting a file clears file_name, mime_type, preview_blob and caption.
    shared.push(
        device(1),
        3_100,
        KnowledgeBody::Redact {
            detail: file_op.hash(),
        },
    );
    let after = shared.view();
    let redacted = &after.files[&file_op.hash()];
    assert_eq!(redacted.status, DetailStatus::Redacted);
    assert_eq!(redacted.manifest.file_name, "");
    assert_eq!(redacted.manifest.mime_type, "");
    assert_eq!(redacted.manifest.preview_blob, None);
    assert_eq!(redacted.caption, "");
}

#[test]
fn live_project_sync_converges_under_any_delivery_order() {
    let log = family_of_three();
    let mut shared = Shared::new(&log);
    let meta = shared.push(
        device(1),
        3_000,
        KnowledgeBody::ProjectOp {
            project_uid: "p1".into(),
            change: ProjectSyncBody::CreateOrUpdateMeta {
                project_uid: "p1".into(),
                name: "Garden".into(),
                about: "Spring planting".into(),
            },
        },
    );
    let v0 = shared.view();
    let card_a = sign_knowledge(
        v0.draft(
            device(2),
            Timestamp(3_100),
            KnowledgeBody::ProjectOp {
                project_uid: "p1".into(),
                change: ProjectSyncBody::UpsertBoardCard {
                    project_uid: "p1".into(),
                    card_uid: "c1".into(),
                    title: "Buy compost".into(),
                    details: "2 bags".into(),
                    column: crate::projects::BoardColumn::ToDo,
                    archived: false,
                },
            },
        )
        .unwrap(),
    );
    let card_b = sign_knowledge(
        v0.draft(
            device(3),
            Timestamp(3_200),
            KnowledgeBody::ProjectOp {
                project_uid: "p1".into(),
                change: ProjectSyncBody::UpsertBoardCard {
                    project_uid: "p1".into(),
                    card_uid: "c1".into(),
                    title: "Buy compost (organic)".into(),
                    details: "3 bags".into(),
                    column: crate::projects::BoardColumn::InProgress,
                    archived: false,
                },
            },
        )
        .unwrap(),
    );
    let remove_c2 = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: shared.lane,
        author: device(2),
        seq: 2,
        prev: Some(card_a.hash()),
        deps: Vec::new(),
        at: Timestamp(3_300),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: KnowledgeBody::ProjectOp {
            project_uid: "p1".into(),
            change: ProjectSyncBody::RemoveItem {
                project_uid: "p1".into(),
                item_uid: "c2".into(),
            },
        },
    });
    let old_c2 = sign_knowledge(UnsignedKnowledge {
        group: log.group,
        lane: shared.lane,
        author: device(3),
        seq: 2,
        prev: Some(card_b.hash()),
        deps: Vec::new(),
        at: Timestamp(3_250),
        membership_heads: Vec::new(),
        payload_hash: None,
        body: KnowledgeBody::ProjectOp {
            project_uid: "p1".into(),
            change: ProjectSyncBody::UpsertBoardCard {
                project_uid: "p1".into(),
                card_uid: "c2".into(),
                title: "Old card".into(),
                details: String::new(),
                column: crate::projects::BoardColumn::ToDo,
                archived: false,
            },
        },
    });
    let all = vec![meta, card_a, card_b, remove_c2, old_c2];
    let baseline = fold_knowledge(&shared.roster, shared.lane, &all, &FakeVerifier);
    let proj = &baseline.live_projects["p1"];
    assert_eq!(proj.cards["c1"].title, "Buy compost (organic)");
    assert!(!proj.cards.contains_key("c2"));

    for seed in 0..20 {
        let perm = shuffled_knowledge(&all, seed);
        let folded = fold_knowledge(&shared.roster, shared.lane, &perm, &FakeVerifier);
        assert_eq!(folded.live_projects, baseline.live_projects, "seed {seed}");
    }
}

#[test]
fn contributor_sync_check_forces_catch_up_and_same_person_devices_sync() {
    let mut log = Log::family();
    log.add(2, Role::Contributor, 2_000);
    log.push(
        device(1),
        2_100,
        MembershipBody::AddDevice {
            person: person(2),
            device: device(22),
            name: "Contributor tablet".into(),
            invite: None,
        },
    );
    let roster = log.state();
    let mut shared = Shared::new(&log);
    shared.share(device(2), 3_000, "Bought milk", Vec::new());

    let contrib_all = knowledge_digests(&shared.ops);
    let contrib_authored = authored_lane_digests(&roster, &person(2), &shared.ops);
    let empty = BTreeMap::new();

    // Two devices of the same contributor always sync their own person's lane.
    assert!(Space::Group.syncs_between(&roster, &device(2), &device(22)));
    assert!(!same_knowledge(
        &roster,
        (&device(2), &contrib_all),
        (&device(22), &empty)
    ));
    assert!(same_knowledge(
        &roster,
        (&device(2), &contrib_all),
        (&device(22), &contrib_all)
    ));

    // Contributor vs reader: never falsely reports same when reader lacks notes.
    assert!(!same_knowledge(
        &roster,
        (&device(2), &contrib_all),
        (&device(1), &empty)
    ));
    assert!(!same_knowledge_checked(
        &roster,
        (&device(2), &contrib_all, &contrib_authored),
        (&device(1), &empty, &empty)
    ));
    // Once reader confirms matching authored digest, SyncCheck reports same == true.
    assert!(same_knowledge_checked(
        &roster,
        (&device(2), &contrib_all, &contrib_authored),
        (&device(1), &contrib_all, &contrib_authored)
    ));
}

#[test]
fn gossip_v3_wire_cpace_audit_origin_sharing_and_tabs_work_cleanly() {
    let log = family_of_three();
    let group = log.group;
    assert_eq!(PEER_ALPN_V3, b"sovra/group/3");

    let gossip = GroupGossip::Heads {
        group,
        lane: Space::Group.lane(&group),
        count: 5,
        head: Some(OpHash([0xaa; 32])),
        sender: device(1),
        at: Timestamp(4_000),
        sig: fake_signature(&device(1), &{
            let tmp = GroupGossip::Heads {
                group,
                lane: Space::Group.lane(&group),
                count: 5,
                head: Some(OpHash([0xaa; 32])),
                sender: device(1),
                at: Timestamp(4_000),
                sig: Signature([0; 64]),
            };
            tmp.signing_bytes()
        }),
    };
    assert!(gossip.verify(&FakeVerifier));
    assert_eq!(GroupGossip::from_bytes(&gossip.to_bytes()), Some(gossip));

    let transcript = cpace_transcript(Some(&group), 7, &device(1), &device(2), b"s", b"c");
    let key = [0x42; 32];
    let mac = cpace_confirm_mac(&key, "server", &transcript);
    assert!(verify_cpace_confirm(&key, "server", &transcript, &mac));
    assert!(!verify_cpace_confirm(&key, "client", &transcript, &mac));
    assert_ne!(cpace_sas_bytes(&key, &transcript), mac);

    let chunk_req = PeerRequest::GetBlobChunk {
        group,
        hash: ContentHash::of(b"blob"),
        chunk_index: Some(0),
    };
    assert_eq!(
        admits_request(Some(&log.state()), &device(2), &chunk_req),
        Ok(())
    );
    let pake_req = PeerRequest::PakeStart {
        group: Some(group),
        hint: 3,
        peer_share: Bytes::from(&[1, 2, 3][..]),
        person: person(9),
        computer_name: "Phone".into(),
        from: PeerAddress {
            device: device(9),
            relay: None,
            addrs: Vec::new(),
        },
    };
    assert_eq!(
        admits_request(Some(&log.state()), &device(9), &pake_req),
        Ok(())
    );

    assert_ne!(
        crate::swarm::audit::origin_for_group(&GroupId([1; 32]), &device(1)),
        crate::swarm::audit::origin_for_group(&GroupId([2; 32]), &device(1))
    );

    assert_eq!(GroupPage::Notes.tab(), GroupTab::Shared);
    assert_eq!(GroupPage::Helpers.tab(), GroupTab::Shared);
    assert_eq!(GroupPage::People.tab(), GroupTab::People);
    assert_eq!(GroupPage::Invite.tab(), GroupTab::People);
    assert_eq!(GroupPage::Departments.tab(), GroupTab::People);
    assert_eq!(GroupPage::Ask.tab(), GroupTab::AiSettings);
    assert_eq!(GroupPage::Answers.tab(), GroupTab::AiSettings);
    assert_eq!(GroupPage::BorrowAi.tab(), GroupTab::AiSettings);
    assert_eq!(GroupPage::History.tab(), GroupTab::AiSettings);

    // Multi-device same-person project ownership & department publication.
    let mut dept_log = family_of_three();
    dept_log.push(
        device(1),
        2_500,
        MembershipBody::AddDevice {
            person: person(1),
            device: device(11),
            name: "Mum desktop".into(),
            invite: None,
        },
    );
    let slug = crate::swarm::department::DepartmentId::new("home").unwrap();
    let dept_id = department_ref(&dept_log.group, &slug);
    let dept_space = Space::Department { id: dept_id };
    dept_log.push(
        device(1),
        2_600,
        MembershipBody::SetDepartment {
            slug,
            name: "Home".into(),
            members: BTreeSet::from([person(1), person(2)]),
        },
    );
    let roster = dept_log.state();
    let audience = crate::projects::ProjectAudience::of(&roster, &device(11)).unwrap();
    let shared_doc = SharedArtifact {
        id: OpHash([0x55; 32]),
        title: "Kitchen".into(),
        kind: crate::artifacts::ArtifactKind::Document,
        language: crate::projects::SHARED_PROJECT.into(),
        content: std::sync::Arc::from("# Kitchen"),
        author: device(1),
        person: Some(person(1)),
        shared_by: "Mum".into(),
        computer: "Mum laptop".into(),
        shared_at: Timestamp(3_000),
        replaces: Vec::new(),
        status: DetailStatus::Current,
        from_former_member: false,
        origin: "kitchen".into(),
        space: Space::Group,
    };
    let pub_dept = crate::projects::ProjectPublication {
        audience,
        id: "kitchen".into(),
        title: "Kitchen".into(),
        text: Some("# Kitchen".into()),
        previous: None,
        space: dept_space,
    };
    assert!(
        pub_dept
            .validate(&roster, &device(11), std::iter::once(&shared_doc))
            .is_ok()
    );
    assert!(
        crate::projects::my_shared_in_space(
            "kitchen",
            &device(11),
            person(1),
            Space::Group,
            std::slice::from_ref(&shared_doc),
        )
        .is_some()
    );
    assert_eq!(
        crate::projects::offered_projects_for_person(
            &crate::projects::ProjectBook::default(),
            &device(11),
            person(1),
            &[shared_doc],
        ),
        Vec::new()
    );
}
