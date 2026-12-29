//! Pairing a computer into a group: invites, the short-code window, and the steps a
//! person sees. Pure bookkeeping — the mesh adapter finds nearby computers and carries
//! the messages, and reports what happened here so every rule stays testable.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::fold::GroupState;
use super::keys::{DeviceId, GroupId};
use super::membership::Role;
use super::sas::ShortAuthString;
use crate::Timestamp;

/// A QR code or link stays usable for seven days, once. Long enough to send to
/// someone far away who still has to install Sovra and find a quiet moment; the
/// person who made it can cancel it sooner (see [`InviteBook::cancel`]).
pub const INVITE_LIFETIME_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// A same-room six-digit code stays open for two minutes and allows one guess.
pub const SHORT_CODE_LIFETIME_MS: i64 = 2 * 60 * 1000;

/// Who the invite is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InviteKind {
    /// Another computer of the person who made the invite.
    OwnDevice,
    /// A new person, joining with the role the inviter chose.
    Person { name: String, role: Role },
}

/// A one-time invitation, shown as a QR code or a `sovra://join/…` link. The secret
/// is 128 random bits from the adapter, so it cannot be guessed and needs no PAKE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub group: GroupId,
    pub kind: InviteKind,
    pub secret: [u8; 16],
    pub issued_at: Timestamp,
    pub expires_at: Timestamp,
}

impl Invite {
    pub fn new(group: GroupId, kind: InviteKind, secret: [u8; 16], now: Timestamp) -> Self {
        Self {
            group,
            kind,
            secret,
            issued_at: now,
            expires_at: Timestamp(now.millis() + INVITE_LIFETIME_MS),
        }
    }

    /// What a joiner sends to prove it holds this invite, bound to the connection's
    /// transcript so a captured proof is useless on any other connection.
    pub fn proof(&self, transcript: &[u8]) -> [u8; 32] {
        invite_proof(&self.secret, transcript)
    }
}

/// `SHA-256(tag ‖ secret ‖ SHA-256(transcript))`: the secret is fixed-size and the
/// transcript is pre-hashed, so length extension gains nothing.
pub fn invite_proof(secret: &[u8; 16], transcript: &[u8]) -> [u8; 32] {
    let inner: [u8; 32] = Sha256::digest(transcript).into();
    let mut hasher = Sha256::new();
    hasher.update(b"sovra-invite-proof-v1");
    hasher.update(secret);
    hasher.update(inner);
    hasher.finalize().into()
}

/// Why an invite could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RedeemError {
    #[error("this invite isn't from this computer")]
    Unknown,
    #[error("this invite has expired — make a new one")]
    Expired,
    #[error("this invite was already used — make a new one")]
    AlreadyUsed,
    /// Another admin's invite, held here in case that admin's computer is off.
    /// It is online, so the person should be let in by it instead.
    #[error("the computer that made this invite is online — it lets them in")]
    InviterOnline,
}

/// Names one invite without giving away its secret (the secret's hash).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct InviteId(pub [u8; 32]);

impl InviteId {
    pub fn of(invite: &Invite) -> Self {
        Self(Sha256::digest(invite.secret).into())
    }
}

/// An invite as it is kept between restarts, so a link sent yesterday still works
/// after the inviting computer was switched off overnight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedInvite {
    pub invite: Invite,
    pub used: bool,
    /// The admin computer that made it, when that is not this one: it was handed
    /// here so this computer can let the person in while that one is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<DeviceId>,
}

/// An invite that was found and spent, and who made it (`None`: this computer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redeemed {
    pub invite: Invite,
    pub issuer: Option<DeviceId>,
}

/// What one admin computer tells the group's other admin computers about invites,
/// so any of them can let a person in while the inviting computer is off.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InviteHandover {
    /// Every invite this computer made that has not expired, used or not. The
    /// receiver drops the ones missing from it: they were cancelled.
    pub mine: Vec<SavedInvite>,
    /// Other admins' invites this computer has spent, so their makers and the
    /// other admins stop accepting them too.
    pub used: Vec<InviteId>,
}

/// Whether `from` may hand its invites to `to`, and `to` may accept them: both
/// computers belong to admins of the group right now. An admin can make an invite
/// anyway, so holding another admin's gives them nothing new; nobody else ever
/// holds an invite's secret.
pub fn may_hand_over_invites(roster: &GroupState, from: &DeviceId, to: &DeviceId) -> bool {
    from != to
        && roster.role_of(from).is_some_and(Role::manages)
        && roster.role_of(to).is_some_and(Role::manages)
}

/// Whether a computer holding another admin's invite may use it now: only while
/// the computer that made it is away, meaning it has not been heard from within
/// the online window, or the last try to reach it failed after it was last heard
/// from. While the maker is online it answers itself, so two computers do not
/// race to spend the same link.
pub fn backup_may_admit(
    issuer_last_seen: Option<Timestamp>,
    issuer_last_missed: Option<Timestamp>,
    now: Timestamp,
) -> bool {
    match issuer_last_seen {
        None => true,
        Some(seen) => {
            now.millis().saturating_sub(seen.millis()) >= super::session::ONLINE_WINDOW_MS
                || issuer_last_missed.is_some_and(|missed| missed > seen)
        }
    }
}

/// The most other admin computers a link names, so it stays short enough to
/// scan as a QR code.
pub const MAX_LINK_BACKUPS: usize = 3;

/// An invite nobody has used yet, as the Invite page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingInvite {
    pub id: InviteId,
    pub kind: InviteKind,
    pub expires_at: Timestamp,
}

impl PendingInvite {
    /// Who the invite is waiting for, in plain words.
    pub fn who(&self) -> String {
        match &self.kind {
            InviteKind::OwnDevice => "Another of your computers".to_owned(),
            InviteKind::Person { name, role } => {
                let name = if name.trim().is_empty() {
                    "Someone new"
                } else {
                    name.trim()
                };
                match role {
                    Role::Admin => format!("{name} (as an admin)"),
                    Role::Viewer => format!("{name} (as a viewer)"),
                    Role::Contributor => format!("{name} (as a contributor)"),
                    Role::Member => name.to_owned(),
                }
            }
        }
    }
}

/// "6 days", "about 3 hours", "about 5 minutes": how long something still works.
pub fn time_left_label(expires_at: Timestamp, now: Timestamp) -> String {
    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let left = expires_at.millis().saturating_sub(now.millis()).max(0);
    let plural = |count: i64, unit: &str| {
        if count == 1 {
            format!("{count} {unit}")
        } else {
            format!("{count} {unit}s")
        }
    };
    if left >= 2 * DAY {
        plural((left + DAY / 2) / DAY, "day")
    } else if left >= 2 * HOUR {
        format!("about {}", plural((left + HOUR / 2) / HOUR, "hour"))
    } else {
        format!(
            "about {}",
            plural(((left + MINUTE - 1) / MINUTE).max(1), "minute")
        )
    }
}

/// One invite in the book: whether it was spent, and who made it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    invite: Invite,
    used: bool,
    /// `None` for this computer's own invites; otherwise the admin computer that
    /// made it and handed it here.
    issuer: Option<DeviceId>,
}

/// Invites this computer has issued, and other admins' invites it holds for them,
/// each usable once before it expires.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InviteBook {
    invites: BTreeMap<[u8; 32], Entry>,
}

impl InviteBook {
    pub fn issue(&mut self, invite: Invite) {
        self.invites.insert(
            InviteId::of(&invite).0,
            Entry {
                invite,
                used: false,
                issuer: None,
            },
        );
    }

    /// The book as it was saved, without anything that has expired since.
    pub fn restore(saved: Vec<SavedInvite>, now: Timestamp) -> Self {
        let mut book = Self::default();
        for SavedInvite {
            invite,
            used,
            issuer,
        } in saved
        {
            if now < invite.expires_at {
                book.invites.insert(
                    InviteId::of(&invite).0,
                    Entry {
                        invite,
                        used,
                        issuer,
                    },
                );
            }
        }
        book
    }

    /// What to keep between restarts: every invite that has not expired. Used ones
    /// stay until then so a second try is told "already used", not "unknown".
    pub fn saved(&self, now: Timestamp) -> Vec<SavedInvite> {
        self.invites
            .values()
            .filter(|entry| now < entry.invite.expires_at)
            .map(|entry| SavedInvite {
                invite: entry.invite.clone(),
                used: entry.used,
                issuer: entry.issuer,
            })
            .collect()
    }

    /// This computer's own invites still waiting for someone, the one that runs
    /// out first at the top. Invites held for other admins are theirs to list.
    pub fn pending(&self, now: Timestamp) -> Vec<PendingInvite> {
        let mut pending: Vec<PendingInvite> = self
            .invites
            .iter()
            .filter(|(_, entry)| {
                entry.issuer.is_none() && !entry.used && now < entry.invite.expires_at
            })
            .map(|(id, entry)| PendingInvite {
                id: InviteId(*id),
                kind: entry.invite.kind.clone(),
                expires_at: entry.invite.expires_at,
            })
            .collect();
        pending.sort_by_key(|invite| (invite.expires_at, invite.id));
        pending
    }

    /// One of this computer's waiting invites, to show its link again.
    pub fn waiting(&self, id: &InviteId, now: Timestamp) -> Option<&Invite> {
        self.invites
            .get(&id.0)
            .filter(|entry| entry.issuer.is_none() && !entry.used && now < entry.invite.expires_at)
            .map(|entry| &entry.invite)
    }

    /// Makes a redeemed invite usable again, when the computer that redeemed it
    /// could not be added after all. A link is only spent by a real arrival.
    pub fn reopen(&mut self, id: &InviteId) {
        if let Some(entry) = self.invites.get_mut(&id.0) {
            entry.used = false;
        }
    }

    /// Cancels one of this computer's invites so its link stops working at once.
    /// Returns whether there was one to cancel. The admins holding it drop it when
    /// they next hear this computer's invites.
    pub fn cancel(&mut self, id: &InviteId) -> bool {
        if self
            .invites
            .get(&id.0)
            .is_some_and(|entry| entry.issuer.is_none())
        {
            self.invites.remove(&id.0);
            true
        } else {
            false
        }
    }

    /// Finds one of this computer's own invites a joiner proved it holds and burns
    /// it. Invites held for other admins are refused (see [`Self::redeem_any`]).
    pub fn redeem(
        &mut self,
        proof: &[u8; 32],
        transcript: &[u8],
        now: Timestamp,
    ) -> Result<Invite, RedeemError> {
        self.redeem_any(proof, transcript, now, |_| false)
            .map(|redeemed| redeemed.invite)
    }

    /// Finds the invite a joiner proved it holds and burns it: one of this
    /// computer's own, or another admin's held here when `issuer_away` says the
    /// computer that made it is not online (see [`backup_may_admit`]). The proof is
    /// compared against every live invite in constant time per invite.
    pub fn redeem_any(
        &mut self,
        proof: &[u8; 32],
        transcript: &[u8],
        now: Timestamp,
        issuer_away: impl Fn(&DeviceId) -> bool,
    ) -> Result<Redeemed, RedeemError> {
        let entry = self
            .invites
            .values_mut()
            .find(|entry| constant_time_eq(&entry.invite.proof(transcript), proof))
            .ok_or(RedeemError::Unknown)?;
        if entry.used {
            return Err(RedeemError::AlreadyUsed);
        }
        if now >= entry.invite.expires_at {
            return Err(RedeemError::Expired);
        }
        if entry.issuer.is_some_and(|issuer| !issuer_away(&issuer)) {
            return Err(RedeemError::InviterOnline);
        }
        entry.used = true;
        Ok(Redeemed {
            invite: entry.invite.clone(),
            issuer: entry.issuer,
        })
    }

    /// What to tell the group's other admin computers: this computer's own
    /// invites, and the other admins' invites it has spent.
    pub fn handover(&self, now: Timestamp) -> InviteHandover {
        let live = |entry: &&Entry| now < entry.invite.expires_at;
        InviteHandover {
            mine: self
                .invites
                .values()
                .filter(live)
                .filter(|entry| entry.issuer.is_none())
                .map(|entry| SavedInvite {
                    invite: entry.invite.clone(),
                    used: entry.used,
                    issuer: None,
                })
                .collect(),
            used: self
                .invites
                .iter()
                .filter(|(_, entry)| entry.issuer.is_some() && entry.used && live(entry))
                .map(|(id, _)| InviteId(*id))
                .collect(),
        }
    }

    /// Takes in what admin computer `issuer` said about invites. Its own list is
    /// the truth about its invites: anything held from it that it no longer lists
    /// was cancelled. A spent invite stays spent whoever spent it. `group` is the
    /// group this book is for; invites for any other group are ignored.
    pub fn take_handover(
        &mut self,
        issuer: DeviceId,
        group: &GroupId,
        handover: InviteHandover,
        now: Timestamp,
    ) {
        let listed: std::collections::BTreeSet<[u8; 32]> = handover
            .mine
            .iter()
            .map(|saved| InviteId::of(&saved.invite).0)
            .collect();
        self.invites
            .retain(|id, entry| entry.issuer != Some(issuer) || listed.contains(id));
        for saved in handover.mine {
            if saved.invite.group != *group || now >= saved.invite.expires_at {
                continue;
            }
            let id = InviteId::of(&saved.invite).0;
            match self.invites.get_mut(&id) {
                // Known already (an own invite that came back stays this
                // computer's): only "spent" can change, and only one way.
                Some(entry) => entry.used |= saved.used,
                None => {
                    self.invites.insert(
                        id,
                        Entry {
                            invite: saved.invite,
                            used: saved.used,
                            issuer: Some(issuer),
                        },
                    );
                }
            }
        }
        for id in handover.used {
            if let Some(entry) = self.invites.get_mut(&id.0) {
                entry.used = true;
            }
        }
    }

    /// Whether `handover` lists as unspent an invite this book knows was spent:
    /// its maker has not heard yet and should be told.
    pub fn is_behind(&self, handover: &InviteHandover) -> bool {
        handover.mine.iter().any(|saved| {
            !saved.used
                && self
                    .invites
                    .get(&InviteId::of(&saved.invite).0)
                    .is_some_and(|entry| entry.used)
        })
    }

    /// Drops invites held for admins `still_admin` no longer recognises, or all
    /// of them when this computer's own person is no longer an admin.
    pub fn forget_held(&mut self, i_am_admin: bool, still_admin: impl Fn(&DeviceId) -> bool) {
        self.invites.retain(|_, entry| {
            entry
                .issuer
                .is_none_or(|issuer| i_am_admin && still_admin(&issuer))
        });
    }

    /// Drops invites that have expired. Spent ones stay until then, so a second
    /// try is told "already used" and the other admins keep hearing it was spent.
    pub fn prune(&mut self, now: Timestamp) {
        self.invites
            .retain(|_, entry| now < entry.invite.expires_at);
    }

    pub fn live(&self, now: Timestamp) -> usize {
        self.invites
            .values()
            .filter(|entry| entry.issuer.is_none() && !entry.used && now < entry.invite.expires_at)
            .count()
    }
}

fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The same-room code: open for two minutes, one guess, then burnt (the Magic
/// Wormhole rule that makes a six-digit code safe).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortCodeWindow {
    pub expires_at: Timestamp,
    used: bool,
}

impl ShortCodeWindow {
    pub const fn open(now: Timestamp) -> Self {
        Self {
            expires_at: Timestamp(now.millis() + SHORT_CODE_LIFETIME_MS),
            used: false,
        }
    }

    /// Spends the single guess. Returns false when the window is closed or spent.
    pub fn take_guess(&mut self, now: Timestamp) -> bool {
        if self.used || now >= self.expires_at {
            return false;
        }
        self.used = true;
        true
    }
}

/// Why pairing stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingFailure {
    Expired,
    CodeMismatch,
    Unreachable,
    Refused,
    Cancelled,
}

/// What the pairing screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingStage {
    Idle,
    ShowingInvite {
        expires_at: Timestamp,
    },
    Connecting,
    /// Both people check the code. `None` means that side has not answered yet.
    ConfirmCode {
        code: ShortAuthString,
        here: Option<bool>,
        there: Option<bool>,
    },
    Admitting,
    Joined {
        group: GroupId,
    },
    Failed {
        reason: PairingFailure,
    },
}

/// What the adapter or the person reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingStep {
    InviteShown {
        expires_at: Timestamp,
    },
    PeerConnected,
    CodeReady(ShortAuthString),
    /// The person on this computer tapped "They match" (`true`) or "They don't".
    ConfirmedHere(bool),
    ConfirmedThere(bool),
    /// A code check was not needed (QR scanned in the same room).
    SkipCode,
    Admitted {
        group: GroupId,
    },
    Failed(PairingFailure),
    Cancel,
    Tick(Timestamp),
}

impl PairingStage {
    /// Pure transition. Steps that make no sense in the current stage are ignored.
    #[must_use]
    pub fn advance(self, step: PairingStep) -> Self {
        match (self, step) {
            (_, PairingStep::Cancel) => Self::Failed {
                reason: PairingFailure::Cancelled,
            },
            (_, PairingStep::Failed(reason)) => Self::Failed { reason },
            (Self::Idle | Self::Failed { .. }, PairingStep::InviteShown { expires_at }) => {
                Self::ShowingInvite { expires_at }
            }
            (Self::ShowingInvite { expires_at }, PairingStep::Tick(now)) if now >= expires_at => {
                Self::Failed {
                    reason: PairingFailure::Expired,
                }
            }
            // A new attempt starts from wherever the last one ended.
            (
                Self::Idle | Self::ShowingInvite { .. } | Self::Failed { .. } | Self::Joined { .. },
                PairingStep::PeerConnected,
            ) => Self::Connecting,
            (Self::Connecting, PairingStep::CodeReady(code)) => Self::ConfirmCode {
                code,
                here: None,
                there: None,
            },
            (Self::Connecting, PairingStep::SkipCode) => Self::Admitting,
            (Self::ConfirmCode { code, there, .. }, PairingStep::ConfirmedHere(answer)) => {
                Self::after_answers(code, Some(answer), there)
            }
            (Self::ConfirmCode { code, here, .. }, PairingStep::ConfirmedThere(answer)) => {
                Self::after_answers(code, here, Some(answer))
            }
            (Self::Admitting, PairingStep::Admitted { group }) => Self::Joined { group },
            (stage, _) => stage,
        }
    }

    fn after_answers(code: ShortAuthString, here: Option<bool>, there: Option<bool>) -> Self {
        match (here, there) {
            (Some(false), _) | (_, Some(false)) => Self::Failed {
                reason: PairingFailure::CodeMismatch,
            },
            (Some(true), Some(true)) => Self::Admitting,
            _ => Self::ConfirmCode { code, here, there },
        }
    }
}

/// A typed same-room code, as six digits (spaces and dashes ignored).
pub fn normalise_code(input: &str) -> Option<String> {
    let digits: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_digit())).then_some(digits)
}

/// Six digits from 32 random bits, shown as "123 456".
pub fn format_code(random: u32) -> (String, String) {
    let number = random % 1_000_000;
    let digits = format!("{number:06}");
    let shown = format!("{} {}", &digits[..3], &digits[3..]);
    (digits, shown)
}

/// The invite secret both computers derive from the same-room code.
///
/// Six digits are guessable offline by whoever receives a proof, so the code alone
/// never admits anyone: the inviting computer allows one guess in two minutes, and
/// both people must then see the same four pictures (`short_auth_string`), which a
/// computer in the middle cannot arrange.
pub fn short_code_secret(digits: &str) -> [u8; 16] {
    let digest = Sha256::digest([b"sovra-short-code-v1".as_slice(), digits.as_bytes()].concat());
    let mut secret = [0u8; 16];
    secret.copy_from_slice(&digest[..16]);
    secret
}

/// What a same-room proof is bound to: both computers (the joiner does not know the
/// group yet).
pub fn code_transcript(inviter: &DeviceId, joiner: &DeviceId) -> Vec<u8> {
    let mut bytes = b"sovra-code-join-v1".to_vec();
    bytes.extend_from_slice(inviter.as_bytes());
    bytes.extend_from_slice(joiner.as_bytes());
    bytes
}

/// A 4-bit hint a computer showing a code announces, so a joiner only contacts the
/// computers whose hint matches its code. Two people showing codes in one office
/// then rarely spend each other's single guess. It gives away 4 of the code's ~20
/// bits, leaving a nearby attacker one guess in about 62,500 before the picture check.
pub fn code_hint(digits: &str) -> u8 {
    Sha256::digest([b"sovra-code-hint-v1".as_slice(), digits.as_bytes()].concat())[0] & 0x0f
}

/// Pure HMAC-SHA256 helper for PAKE confirmation messages without new dependencies.
fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut padded = [0u8; BLOCK];
    if key.len() > BLOCK {
        let hashed = Sha256::digest(key);
        padded[..32].copy_from_slice(&hashed);
    } else {
        padded[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let ipad: Vec<u8> = padded.iter().map(|b| b ^ 0x36).collect();
    inner.update(&ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    let opad: Vec<u8> = padded.iter().map(|b| b ^ 0x5c).collect();
    outer.update(&opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

/// Transcript binding a `CPace` exchange to the group (when known), code hint, both
/// device keys, and both ephemeral shares.
pub fn cpace_transcript(
    group: Option<&GroupId>,
    hint: u8,
    inviter: &DeviceId,
    joiner: &DeviceId,
    server_share: &[u8],
    client_share: &[u8],
) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(b"sovra-cpace-transcript-v1");
    match group {
        Some(id) => {
            hasher.update([1]);
            hasher.update(id.as_bytes());
        }
        None => hasher.update([0]),
    }
    hasher.update([hint]);
    hasher.update(inviter.as_bytes());
    hasher.update(joiner.as_bytes());
    hasher.update(
        u32::try_from(server_share.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    hasher.update(server_share);
    hasher.update(
        u32::try_from(client_share.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    hasher.update(client_share);
    hasher.finalize().to_vec()
}

/// Key-confirmation MAC for one side (`"server"` or `"client"`) of a `CPace` exchange.
pub fn cpace_confirm_mac(shared_secret: &[u8; 32], role: &str, transcript: &[u8]) -> [u8; 32] {
    let mut msg = b"sovra-cpace-confirm-v1\0".to_vec();
    msg.extend_from_slice(role.as_bytes());
    msg.push(0);
    msg.extend_from_slice(transcript);
    hmac_sha256(shared_secret, &msg)
}

/// Constant-time verification of a `CPace` confirmation MAC.
pub fn verify_cpace_confirm(
    shared_secret: &[u8; 32],
    role: &str,
    transcript: &[u8],
    mac: &[u8; 32],
) -> bool {
    let expected = cpace_confirm_mac(shared_secret, role, transcript);
    constant_time_eq(&expected, mac)
}

/// Domain-separated 32-byte key used to derive the human-checkable emoji SAS after
/// a `CPace` key exchange.
pub fn cpace_sas_bytes(shared_secret: &[u8; 32], transcript: &[u8]) -> [u8; 32] {
    let mut msg = b"sovra-cpace-sas-v1\0".to_vec();
    msg.extend_from_slice(transcript);
    hmac_sha256(shared_secret, &msg)
}
