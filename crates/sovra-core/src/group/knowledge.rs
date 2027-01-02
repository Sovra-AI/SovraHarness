//! Shared knowledge: details people choose to share with their group.
//!
//! Each detail is a signed operation in the group's shared lane. Nothing is edited
//! or deleted in place: a correction is a new detail that *replaces* older ones, and
//! "erase the words" is a redaction the fold applies everywhere. Any set of these
//! operations folds to the same [`KnowledgeView`] on every computer:
//!
//! - Signature, group, lane and own-chain shape are checked; forks quarantine a device.
//! - A replacement retires every detail it names that its author had seen.
//! - Two corrections of the same detail made without seeing each other are a
//!   **dispute**: both stay visible, one is the display choice (later `valid_at`, then
//!   later share time, then hash), and a later correction naming both settles it.
//! - Details from a computer that is no longer in the group are kept but hidden from
//!   answers. That is conservative and needs no clock: someone removed cannot keep
//!   adding "old-looking" details to what others' helpers read.
//! - Only the author's person, or an admin, may withdraw or redact a detail.
//!
//! [`KnowledgeView::search`] is the keyword leg helpers use; it ranks with a small
//! BM25 and weights agreement and disputes so a lone contested claim never outranks a
//! corroborated one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::dag::{self, DagNode};
use super::files_and_projects::{
    LiveProjectState, LwwStamp, ProjectSyncBody, SharedFile, SharedFileManifest,
    check_file_manifest, manifest_wire_bytes,
};
use super::fold::GroupState;
use super::keys::{ContentHash, DeviceId, GroupId, OpHash, PersonId, Signature, SignatureVerifier};
use super::lane_keys::{Bytes, LaneKey, MAX_GRANT_COPIES, MAX_KEY_GRANTS, MAX_SEALED_KEY_BYTES};
use super::membership::MembershipOp;
use super::shared_artifact::{MAX_ORIGIN_CHARS, SharedArtifact, check_artifact};
use super::space::Space;
use crate::Timestamp;
use crate::artifacts::ArtifactKind;

/// Longest shared detail, in characters (a paragraph, not a document).
pub const MAX_SHARED_DETAIL_CHARS: usize = 2_000;
/// At most this many topic names per detail.
pub const MAX_SHARED_TOPICS: usize = 8;

/// Which shared space a detail lives in. Today every group has one shared lane;
/// person-to-person lanes come later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LaneId(pub OpHash);

impl LaneId {
    /// The whole-group lane.
    pub fn whole_group(group: &GroupId) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"sovra-lane-v1/group");
        hasher.update(group.as_bytes());
        Self(OpHash(hasher.finalize().into()))
    }
}

/// The change a knowledge operation makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum KnowledgeBody {
    /// A detail, optionally correcting earlier ones.
    Share {
        text: String,
        about: Vec<String>,
        valid_at: Option<Timestamp>,
        replaces: Vec<OpHash>,
    },
    /// "I agree" from another person.
    Corroborate { detail: OpHash },
    /// Stop using a detail in answers (it stays in history).
    Withdraw { detail: OpHash },
    /// Erase a detail's words on every computer; only the record that it existed stays.
    Redact { detail: OpHash },
    /// An artifact (document, checklist, picture…), optionally a newer version of
    /// earlier shared ones. Withdraw and Redact name artifacts the same way as details.
    ShareArtifact {
        title: String,
        kind: ArtifactKind,
        language: String,
        /// Reference-counted: an operation, its opened copy and every view of it
        /// share one text. In JSON it is a plain string, as it always was.
        #[serde(with = "super::shared_artifact::shared_text")]
        content: std::sync::Arc<str>,
        replaces: Vec<OpHash>,
        /// The sharer's own library id for it, so their later edits of that artifact
        /// are shared as its new versions. Not meaningful on other computers.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        origin: String,
    },
    /// A helper or schedule, optionally an update of earlier shared ones.
    ShareTemplate {
        template: super::template::Template,
        replaces: Vec<OpHash>,
    },
    /// Hands the lane key `key` to member computers: one sealed copy per computer.
    KeyGrant {
        key: OpHash,
        grants: Vec<(DeviceId, Bytes)>,
    },
    /// Any other operation, encrypted with lane key `key` (see `group::lane_keys`).
    Sealed { key: OpHash, ciphertext: Bytes },
    /// Detached encrypted payload stored in content-addressed blob storage so DAG
    /// headers stay tiny and redaction can physically erase the ciphertext.
    Detached {
        key: OpHash,
        payload_hash: ContentHash,
        size: u64,
    },
    /// A chunked shared file manifest whose encrypted chunks live in blob storage.
    ShareFile {
        manifest: SharedFileManifest,
        caption: String,
        replaces: Vec<OpHash>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        origin: String,
    },
    /// One causal LWW update to a live shared project.
    ProjectOp {
        project_uid: String,
        change: ProjectSyncBody,
    },
}

impl KnowledgeBody {
    fn estimated_wire_bytes(&self) -> usize {
        match self {
            Self::Share {
                text,
                about,
                valid_at,
                replaces,
            } => {
                80 + text.len()
                    + about.iter().map(|s| s.len() + 3).sum::<usize>()
                    + if valid_at.is_some() { 16 } else { 0 }
                    + replaces.len() * 67
            }
            Self::Corroborate { .. } | Self::Withdraw { .. } | Self::Redact { .. } => 96,
            Self::ShareArtifact {
                title,
                language,
                content,
                replaces,
                origin,
                ..
            } => {
                96 + title.len()
                    + language.len()
                    + content.len()
                    + replaces.len() * 67
                    + if origin.is_empty() {
                        0
                    } else {
                        12 + origin.len()
                    }
            }
            Self::ShareTemplate { template, replaces } => {
                let extra = match template {
                    super::template::Template::Helper {
                        name,
                        icon,
                        role,
                        tagline,
                        instructions,
                        expertise,
                        personality,
                    } => {
                        120 + name.len()
                            + icon.len()
                            + role.len()
                            + tagline.len()
                            + instructions.len()
                            + expertise.iter().map(|s| s.len() + 3).sum::<usize>()
                            + if personality.is_some() { 256 } else { 0 }
                    }
                    super::template::Template::Schedule {
                        name,
                        cadence,
                        prompt,
                    } => 80 + name.len() + cadence.len() + prompt.len(),
                    super::template::Template::Skill {
                        name,
                        description,
                        instructions,
                    } => 80 + name.len() + description.len() + instructions.len(),
                };
                40 + extra + replaces.len() * 67
            }
            Self::KeyGrant { grants, .. } => {
                100 + grants
                    .iter()
                    .map(|(_, sealed)| 74 + sealed.len() * 2)
                    .sum::<usize>()
            }
            Self::Sealed { ciphertext, .. } => 112 + ciphertext.len() * 2,
            Self::Detached { .. } => 210,
            Self::ShareFile {
                manifest,
                caption,
                replaces,
                origin,
            } => {
                64 + manifest_wire_bytes(manifest)
                    + caption.len()
                    + replaces.len() * 67
                    + if origin.is_empty() {
                        0
                    } else {
                        12 + origin.len()
                    }
            }
            Self::ProjectOp {
                project_uid,
                change,
            } => 56 + project_uid.len() + change.estimated_wire_bytes(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsignedKnowledge {
    pub group: GroupId,
    pub lane: LaneId,
    pub author: DeviceId,
    pub seq: u64,
    pub prev: Option<OpHash>,
    pub deps: Vec<OpHash>,
    pub at: Timestamp,
    /// Membership DAG heads observed when this operation was authored, so receivers
    /// evaluate write/admin/circle authority against the causal roster at authoring time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub membership_heads: Vec<OpHash>,
    /// BLAKE3 hash of the encrypted payload (inline ciphertext or detached blob).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_hash: Option<ContentHash>,
    pub body: KnowledgeBody,
}

/// A signed knowledge operation. Read-only once made: its hash is computed once and
/// kept, because a shared artifact makes hashing the whole operation costly and every
/// merge, fold and sync asks for it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeOp {
    #[serde(flatten)]
    pub(super) unsigned: UnsignedKnowledge,
    pub(super) signature: Signature,
    #[serde(skip)]
    hash: OnceLock<OpHash>,
    /// Whether the signature checked out, remembered after the first fold. Each
    /// computer checks with one verifier (its own transport's), so the answer holds.
    #[serde(skip)]
    signed: OnceLock<bool>,
}

impl PartialEq for KnowledgeOp {
    fn eq(&self, other: &Self) -> bool {
        self.unsigned == other.unsigned && self.signature == other.signature
    }
}

impl Eq for KnowledgeOp {}

impl UnsignedKnowledge {
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut bytes = b"sovra-knowledge-v1\n".to_vec();
        bytes.extend(serde_json::to_vec(self).expect("knowledge operations are plain data"));
        bytes
    }

    pub fn hash(&self) -> OpHash {
        OpHash(Sha256::digest(self.signing_bytes()).into())
    }

    pub fn sign(self, signature: Signature) -> KnowledgeOp {
        KnowledgeOp {
            unsigned: self,
            signature,
            hash: OnceLock::new(),
            signed: OnceLock::new(),
        }
    }
}

impl KnowledgeOp {
    pub fn hash(&self) -> OpHash {
        *self.hash.get_or_init(|| self.unsigned.hash())
    }

    /// Whether its author really signed it; checked once, then remembered.
    pub fn signed_by_author(&self, verifier: &dyn SignatureVerifier) -> bool {
        *self.signed.get_or_init(|| {
            verifier.verify(
                &self.unsigned.author,
                &self.unsigned.signing_bytes(),
                &self.signature,
            )
        })
    }

    pub fn unsigned(&self) -> &UnsignedKnowledge {
        &self.unsigned
    }

    pub fn signature(&self) -> &Signature {
        &self.signature
    }

    /// Constant-time estimate of this operation's JSON wire size without allocating.
    pub fn estimated_wire_bytes(&self) -> usize {
        let u = &self.unsigned;
        let prev = if u.prev.is_some() { 62 } else { 0 };
        let deps = u.deps.len() * 67;
        let heads = if u.membership_heads.is_empty() {
            0
        } else {
            22 + u.membership_heads.len() * 67
        };
        let payload_hash = if u.payload_hash.is_some() { 82 } else { 0 };
        420 + prev + deps + heads + payload_hash + u.body.estimated_wire_bytes()
    }

    fn node(&self) -> DagNode {
        DagNode {
            author: self.unsigned.author,
            seq: self.unsigned.seq,
            prev: self.unsigned.prev,
            deps: self.unsigned.deps.clone(),
            at: self.unsigned.at,
        }
    }
}

/// Why a shared detail could not be shared (checked before signing, and again on fold).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ShareError {
    #[error("there's nothing to share")]
    Empty,
    #[error("that's too long to share as one detail")]
    TooLong,
    #[error("too many topics")]
    TooManyTopics,
    #[error("that file or project update isn't valid")]
    InvalidFile,
}

/// The rules a detail must meet, used by the sharer and by every receiver.
pub fn check_share(text: &str, about: &[String]) -> Result<(), ShareError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ShareError::Empty);
    }
    if trimmed.chars().count() > MAX_SHARED_DETAIL_CHARS {
        return Err(ShareError::TooLong);
    }
    if about.len() > MAX_SHARED_TOPICS {
        return Err(ShareError::TooManyTopics);
    }
    Ok(())
}

/// Where a detail stands now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DetailStatus {
    Current,
    /// Corrected by these later details.
    Replaced {
        by: Vec<OpHash>,
    },
    /// Corrected differently at the same time as these; `chosen` is the display pick.
    Disputed {
        with: Vec<OpHash>,
        chosen: bool,
    },
    Withdrawn,
    Redacted,
}

/// One shared detail as people and helpers see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedDetail {
    pub id: OpHash,
    pub text: String,
    pub about: Vec<String>,
    pub author: DeviceId,
    /// The sharer's person and display name, from the roster.
    pub person: Option<PersonId>,
    pub shared_by: String,
    pub computer: String,
    pub shared_at: Timestamp,
    pub valid_at: Option<Timestamp>,
    pub replaces: Vec<OpHash>,
    pub status: DetailStatus,
    /// Other people who agreed.
    pub agreed_by: BTreeSet<PersonId>,
    /// The sharer's computer is no longer in the group.
    pub from_former_member: bool,
    /// Who it is shared with: the whole group, or just two people.
    #[serde(default)]
    pub space: Space,
}

impl SharedDetail {
    /// Whether helpers may use it in answers.
    pub fn usable(&self) -> bool {
        !self.from_former_member
            && matches!(
                self.status,
                DetailStatus::Current | DetailStatus::Disputed { .. }
            )
    }
}

/// Why an operation is not part of the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeRejection {
    WrongGroup,
    WrongLane,
    BadSignature,
    BrokenChain,
    Forked,
    ParentRejected,
    UnknownAuthor,
    NotAllowed,
    InvalidDetail,
    UnknownDetail,
}

/// Granular item counts inside a [`KnowledgeView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SharedCounts {
    pub details: usize,
    pub artifacts: usize,
    pub templates: usize,
    pub files: usize,
    pub live_projects: usize,
}

impl SharedCounts {
    pub const fn total(self) -> usize {
        self.details + self.artifacts + self.templates + self.files + self.live_projects
    }
}

/// Cached tokenized search index built once per [`KnowledgeView`] for fast BM25 queries.
#[derive(Debug, Clone, Default)]
struct SearchCache(OnceLock<LaneSearchIndex>);

impl PartialEq for SearchCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for SearchCache {}

#[derive(Debug, Clone, Default)]
struct LaneSearchIndex {
    details: Vec<(OpHash, Vec<String>)>,
    artifacts: Vec<(OpHash, Vec<String>)>,
}

/// Everything shared in a lane, folded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KnowledgeView {
    pub details: BTreeMap<OpHash, SharedDetail>,
    /// Every shared artifact version, by id.
    pub artifacts: BTreeMap<OpHash, SharedArtifact>,
    /// Shared helpers and schedules, by id.
    pub templates: BTreeMap<OpHash, super::template::SharedTemplate>,
    /// Shared chunked files, by id.
    pub files: BTreeMap<OpHash, SharedFile>,
    /// Live shared projects folded by causal LWW-element-set rules.
    pub live_projects: BTreeMap<String, LiveProjectState>,
    /// Lane keys and which computers hold a copy.
    pub keys: BTreeMap<OpHash, LaneKey>,
    /// Sealed or detached operations this computer cannot open (yet): no key/blob here.
    pub unreadable: BTreeSet<OpHash>,
    pub rejected: BTreeMap<OpHash, KnowledgeRejection>,
    pub pending: BTreeSet<OpHash>,
    pub forked: BTreeSet<DeviceId>,
    /// Groups of details in dispute with each other, each sorted.
    pub disputes: Vec<Vec<OpHash>>,
    /// The `deps` for this computer's next operation.
    pub heads: Vec<OpHash>,
    tips: BTreeMap<DeviceId, (u64, OpHash)>,
    lane: Option<(GroupId, LaneId)>,
    /// Which space this lane is (the whole group unless folded with `fold_space`).
    pub space: Space,
    search_cache: SearchCache,
}

/// Every device that has ever been in the roster, with its person and names.
fn device_directory(roster: &GroupState) -> BTreeMap<DeviceId, (PersonId, String, String)> {
    roster
        .people
        .values()
        .flat_map(|member| {
            member.devices.iter().map(|(device, entry)| {
                (
                    *device,
                    (member.person, member.name.clone(), entry.name.clone()),
                )
            })
        })
        .collect()
}

/// Folds shared-knowledge operations for one lane against the current roster.
///
/// Details from computers that have left (`roster.former_devices`) are kept but
/// hidden from answers. Computers that were never in the group are rejected.
pub fn fold_knowledge<'a>(
    roster: &GroupState,
    lane: LaneId,
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
    verifier: &dyn SignatureVerifier,
) -> KnowledgeView {
    fold_knowledge_opened(roster, lane, ops, verifier, &BTreeMap::new())
}

/// [`fold_knowledge`] with the plaintext of sealed operations this computer could open
/// (`opened`, by operation hash). Sealed operations missing from it are kept, counted
/// as applied for ordering, and listed in [`KnowledgeView::unreadable`].
pub fn fold_knowledge_opened<'a>(
    roster: &GroupState,
    lane: LaneId,
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
    verifier: &dyn SignatureVerifier,
    opened: &BTreeMap<OpHash, KnowledgeBody>,
) -> KnowledgeView {
    fold_lane(
        roster,
        None,
        lane,
        Space::Group,
        ops,
        verifier,
        opened,
        false,
    )
}

/// Folds one space's lane: only operations in that lane are read (others are not
/// this view's business), and in a two-person space only those two may write.
pub fn fold_space<'a>(
    roster: &GroupState,
    space: Space,
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
    verifier: &dyn SignatureVerifier,
    opened: &BTreeMap<OpHash, KnowledgeBody>,
) -> KnowledgeView {
    let lane = space.lane(&roster.group);
    fold_lane(
        roster,
        None,
        lane,
        space,
        ops.into_iter().filter(|op| op.unsigned.lane == lane),
        verifier,
        opened,
        false,
    )
}

/// Folds one space's lane evaluating author permissions against causal membership
/// snapshots whenever an operation carries `membership_heads`.
pub fn fold_space_with_membership<'a>(
    roster: &GroupState,
    membership: &[MembershipOp],
    space: Space,
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
    verifier: &dyn SignatureVerifier,
    opened: &BTreeMap<OpHash, KnowledgeBody>,
) -> KnowledgeView {
    let lane = space.lane(&roster.group);
    fold_lane(
        roster,
        Some(membership),
        lane,
        space,
        ops.into_iter().filter(|op| op.unsigned.lane == lane),
        verifier,
        opened,
        false,
    )
}

/// Strict wire fold: like [`fold_space_with_membership`], and rejects unsealed outer
/// content operations (only `KeyGrant`, `Sealed`, and `Detached` are accepted).
pub fn fold_space_sealed<'a>(
    roster: &GroupState,
    membership: &[MembershipOp],
    space: Space,
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
    verifier: &dyn SignatureVerifier,
    opened: &BTreeMap<OpHash, KnowledgeBody>,
) -> KnowledgeView {
    let lane = space.lane(&roster.group);
    fold_lane(
        roster,
        Some(membership),
        lane,
        space,
        ops.into_iter().filter(|op| op.unsigned.lane == lane),
        verifier,
        opened,
        true,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal lane fold entry point unifying legacy, causal, and strict sealed modes"
)]
fn fold_lane<'a>(
    roster: &GroupState,
    membership: Option<&[MembershipOp]>,
    lane: LaneId,
    space: Space,
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
    verifier: &dyn SignatureVerifier,
    opened: &BTreeMap<OpHash, KnowledgeBody>,
    require_sealed: bool,
) -> KnowledgeView {
    let group = roster.group;
    let mut view = KnowledgeView {
        lane: Some((group, lane)),
        space,
        ..KnowledgeView::default()
    };
    let mut candidates: BTreeMap<OpHash, &KnowledgeOp> = BTreeMap::new();
    for op in ops {
        candidates.entry(op.hash()).or_insert(op);
    }
    for (hash, op) in &candidates {
        let unsigned = &op.unsigned;
        let rejection = if unsigned.group != group {
            Some(KnowledgeRejection::WrongGroup)
        } else if unsigned.lane != lane {
            Some(KnowledgeRejection::WrongLane)
        } else if !op.signed_by_author(verifier) {
            Some(KnowledgeRejection::BadSignature)
        } else {
            None
        };
        if let Some(rejection) = rejection {
            view.rejected.insert(*hash, rejection);
        }
    }
    let nodes: BTreeMap<OpHash, DagNode> = candidates
        .iter()
        .filter(|(hash, _)| !view.rejected.contains_key(*hash))
        .map(|(hash, op)| (*hash, op.node()))
        .collect();
    let order = dag::order(&nodes);
    let ranks = order.ranks(&nodes);
    for (hash, reason) in &order.rejected {
        view.rejected.insert(
            *hash,
            match reason {
                dag::DagReject::BrokenChain => KnowledgeRejection::BrokenChain,
                dag::DagReject::Forked => KnowledgeRejection::Forked,
                dag::DagReject::ParentRejected => KnowledgeRejection::ParentRejected,
            },
        );
    }
    view.pending.clone_from(&order.pending);
    view.forked.clone_from(&order.forked);
    view.tips.clone_from(&order.tips);

    let current = device_directory(roster);
    let mut snapshots =
        membership.map(|ops| super::fold::RosterSnapshots::new(group, ops, verifier));
    let mut applied: BTreeSet<OpHash> = BTreeSet::new();
    let mut agreements: Vec<(OpHash, PersonId)> = Vec::new();
    let mut withdrawals: Vec<OpHash> = Vec::new();
    let mut redactions: Vec<OpHash> = Vec::new();
    // Accepted project ops, folded into `view.live_projects` after withdrawals/redactions.
    let mut project_ops: Vec<(OpHash, LwwStamp, PersonId, String, bool, &ProjectSyncBody)> =
        Vec::new();
    let mut project_op_owners: BTreeMap<OpHash, Option<PersonId>> = BTreeMap::new();
    // Which grant supplied the copy in `LaneKey::grants` for (key, computer), and
    // whether its author could add at the time of authoring/folding.
    let mut preferred: BTreeMap<(OpHash, DeviceId), (OpHash, bool)> = BTreeMap::new();
    // The accepted grants of each key, to tell whether a later grant's author saw one.
    let mut granted: BTreeMap<OpHash, Vec<OpHash>> = BTreeMap::new();

    for hash in &order.order {
        let op = candidates[hash];
        let author = op.unsigned.author;
        let (person, shared_by, computer, former) = match current.get(&author) {
            Some((person, name, computer)) => (*person, name.clone(), computer.clone(), false),
            None => {
                if let Some((person, name)) = roster.former_devices.get(&author) {
                    (*person, name.clone(), String::new(), true)
                } else {
                    view.rejected
                        .insert(*hash, KnowledgeRejection::UnknownAuthor);
                    continue;
                }
            }
        };
        let has_membership_heads = !op.unsigned.membership_heads.is_empty();
        // Resolve the causal roster snapshot once so authority checks evaluate who
        // could write/admin/access the circle at authoring time rather than today.
        let causal_role: Option<super::Role>;
        let in_causal_department: bool;
        let in_causal_space: bool;
        if has_membership_heads {
            if let Some(snaps) = snapshots.as_mut() {
                let Some(snap) = snaps.at(&op.unsigned.membership_heads) else {
                    view.rejected
                        .insert(*hash, KnowledgeRejection::ParentRejected);
                    continue;
                };
                let Some(member) = snap.owner_of(&author) else {
                    view.rejected.insert(
                        *hash,
                        if former {
                            KnowledgeRejection::NotAllowed
                        } else {
                            KnowledgeRejection::UnknownAuthor
                        },
                    );
                    continue;
                };
                if member.person != person {
                    view.rejected.insert(*hash, KnowledgeRejection::NotAllowed);
                    continue;
                }
                causal_role = Some(member.role);
                in_causal_department = space.includes_now(snap, &person);
                in_causal_space = space.includes(snap, &person);
            } else {
                causal_role = roster.role_of(&author);
                in_causal_department = space.includes_now(roster, &person);
                in_causal_space = space.includes(roster, &person);
            }
        } else {
            causal_role = roster.role_of(&author);
            in_causal_department = space.includes_now(roster, &person);
            in_causal_space = space.includes(roster, &person);
        }
        if !space.includes(roster, &person) && !in_causal_space {
            view.rejected.insert(*hash, KnowledgeRejection::NotAllowed);
            continue;
        }
        if require_sealed
            && !matches!(
                op.unsigned.body,
                KnowledgeBody::KeyGrant { .. }
                    | KnowledgeBody::Sealed { .. }
                    | KnowledgeBody::Detached { .. }
            )
        {
            view.rejected.insert(*hash, KnowledgeRejection::NotAllowed);
            continue;
        }
        let body = match &op.unsigned.body {
            KnowledgeBody::Sealed { ciphertext, .. } => {
                if op
                    .unsigned
                    .payload_hash
                    .is_some_and(|expected| expected != ContentHash::of(&ciphertext.0))
                {
                    view.rejected
                        .insert(*hash, KnowledgeRejection::InvalidDetail);
                    continue;
                }
                match opened.get(hash) {
                    Some(
                        KnowledgeBody::Sealed { .. }
                        | KnowledgeBody::Detached { .. }
                        | KnowledgeBody::KeyGrant { .. },
                    ) => {
                        view.rejected
                            .insert(*hash, KnowledgeRejection::InvalidDetail);
                        continue;
                    }
                    Some(inner) => inner,
                    None => {
                        view.unreadable.insert(*hash);
                        applied.insert(*hash);
                        continue;
                    }
                }
            }
            KnowledgeBody::Detached { payload_hash, .. } => {
                if op
                    .unsigned
                    .payload_hash
                    .is_some_and(|expected| expected != *payload_hash)
                {
                    view.rejected
                        .insert(*hash, KnowledgeRejection::InvalidDetail);
                    continue;
                }
                match opened.get(hash) {
                    Some(
                        KnowledgeBody::Sealed { .. }
                        | KnowledgeBody::Detached { .. }
                        | KnowledgeBody::KeyGrant { .. },
                    ) => {
                        view.rejected
                            .insert(*hash, KnowledgeRejection::InvalidDetail);
                        continue;
                    }
                    Some(inner) => inner,
                    None => {
                        view.unreadable.insert(*hash);
                        applied.insert(*hash);
                        continue;
                    }
                }
            }
            plain => plain,
        };
        let adds = matches!(
            body,
            KnowledgeBody::Share { .. }
                | KnowledgeBody::ShareArtifact { .. }
                | KnowledgeBody::ShareTemplate { .. }
                | KnowledgeBody::ShareFile { .. }
                | KnowledgeBody::ProjectOp { .. }
                | KnowledgeBody::Corroborate { .. }
        );
        if adds {
            let writes = if has_membership_heads && snapshots.is_some() {
                causal_role.is_some_and(super::Role::writes)
            } else {
                former || roster.role_of(&author).is_some_and(super::Role::writes)
            };
            if !writes {
                view.rejected.insert(*hash, KnowledgeRejection::NotAllowed);
                continue;
            }
            if matches!(space, Space::Department { .. })
                && ((has_membership_heads && snapshots.is_some() && !in_causal_department)
                    || ((!has_membership_heads || snapshots.is_none())
                        && !former
                        && !space.includes_now(roster, &person)))
            {
                view.rejected.insert(*hash, KnowledgeRejection::NotAllowed);
                continue;
            }
        }
        let author_trusted = if has_membership_heads && snapshots.is_some() {
            causal_role.is_some_and(super::Role::writes)
        } else {
            current.contains_key(&author)
                && roster.role_of(&author).is_some_and(super::Role::writes)
        };
        let result = match body {
            // Kept even from someone who has since left: removing a person must not
            // make what the group already shared under their key unreadable. Their key
            // is retired for new content by `LaneKey::usable` instead.
            KnowledgeBody::KeyGrant { key, grants } => {
                // Whether the author may add right now: such a computer's copy is
                // preferred over one from a viewer or from someone who has left.
                let trusted = |device: &DeviceId| {
                    if *device == author {
                        author_trusted
                    } else {
                        current.contains_key(device)
                            && roster.role_of(device).is_some_and(super::Role::writes)
                    }
                };
                let holds = view.keys.get(key).is_some_and(|entry| {
                    entry.granted_by.contains(&author) || entry.copies.contains_key(&author)
                });
                // Judged by what the author had seen, never by the fold's order among
                // grants that did not see each other: that order follows clocks their
                // authors set, and must not let a late grant void an honest first one.
                let saw_key = granted
                    .get(key)
                    .is_some_and(|earlier| earlier.iter().any(|grant| order.saw(hash, grant)));
                if grants.len() > MAX_KEY_GRANTS
                    || grants
                        .iter()
                        .any(|(_, sealed)| sealed.0.len() > MAX_SEALED_KEY_BYTES)
                {
                    Err(KnowledgeRejection::InvalidDetail)
                } else if saw_key && !holds && !trusted(&author) {
                    // A key its author knew to exist is handed on only by a computer
                    // that was given it (or made it). Someone who can't add, or has
                    // left, has no business naming more holders for a key they never
                    // had.
                    Err(KnowledgeRejection::NotAllowed)
                } else {
                    granted.entry(*key).or_default().push(*hash);
                    let entry = view.keys.entry(*key).or_default();
                    entry.granted_by.insert(author);
                    entry.created_at = Some(
                        entry
                            .created_at
                            .map_or(op.unsigned.at, |at| at.min(op.unsigned.at)),
                    );
                    for (device, sealed) in grants {
                        // Every copy is kept (bounded), by who signed it, so a
                        // rubbish copy can never be the only one a computer has.
                        let copies = entry.copies.entry(*device).or_default();
                        if copies.len() >= MAX_GRANT_COPIES
                            && !copies.contains_key(&author)
                            && trusted(&author)
                            && let Some(evicted) =
                                copies.keys().rev().find(|other| !trusted(other)).copied()
                        {
                            copies.remove(&evicted);
                        }
                        if copies.len() < MAX_GRANT_COPIES {
                            copies.entry(author).or_insert_with(|| sealed.clone());
                        }
                        // The one copy older code reads: the first, unless a grant
                        // made without seeing it comes from a computer that may add
                        // and the first did not. The fold's order among grants that
                        // did not see each other follows clocks their authors set,
                        // so it must not decide alone whose copy is used.
                        let slot = (*key, *device);
                        match preferred.get(&slot) {
                            Some((first, first_trusted))
                                if order.saw(hash, first)
                                    || *first_trusted
                                    || !trusted(&author) => {}
                            _ => {
                                entry.grants.insert(*device, sealed.clone());
                                preferred.insert(slot, (*hash, trusted(&author)));
                            }
                        }
                    }
                    Ok(())
                }
            }
            KnowledgeBody::Sealed { .. } | KnowledgeBody::Detached { .. } => {
                Err(KnowledgeRejection::InvalidDetail)
            }
            KnowledgeBody::ShareFile {
                manifest,
                caption,
                replaces,
                origin,
            } => {
                if check_file_manifest(manifest, caption).is_err()
                    || origin.chars().count() > MAX_ORIGIN_CHARS
                {
                    Err(KnowledgeRejection::InvalidDetail)
                } else if replaces
                    .iter()
                    .any(|old| !view.files.contains_key(old) || !order.saw(hash, old))
                {
                    Err(KnowledgeRejection::UnknownDetail)
                } else {
                    view.files.insert(
                        *hash,
                        SharedFile {
                            id: *hash,
                            manifest: manifest.clone(),
                            caption: caption.trim().to_owned(),
                            author,
                            person: Some(person),
                            shared_by: shared_by.clone(),
                            computer: computer.clone(),
                            shared_at: op.unsigned.at,
                            replaces: replaces.clone(),
                            status: DetailStatus::Current,
                            from_former_member: former,
                            origin: origin.clone(),
                            space,
                        },
                    );
                    Ok(())
                }
            }
            KnowledgeBody::ProjectOp {
                project_uid,
                change,
            } => {
                if project_uid != change.project_uid() || change.validate().is_err() {
                    Err(KnowledgeRejection::InvalidDetail)
                } else {
                    let stamp = LwwStamp {
                        rank: ranks.get(hash).copied().unwrap_or(0),
                        at: op.unsigned.at,
                        op: *hash,
                    };
                    project_op_owners.insert(*hash, Some(person));
                    project_ops.push((*hash, stamp, person, shared_by.clone(), former, change));
                    Ok(())
                }
            }
            KnowledgeBody::ShareTemplate { template, replaces } => {
                if super::template::check_template(template).is_err() {
                    Err(KnowledgeRejection::InvalidDetail)
                } else if replaces
                    .iter()
                    .any(|old| !view.templates.contains_key(old) || !order.saw(hash, old))
                {
                    Err(KnowledgeRejection::UnknownDetail)
                } else {
                    view.templates.insert(
                        *hash,
                        super::template::SharedTemplate {
                            id: *hash,
                            template: template.clone(),
                            author,
                            person: Some(person),
                            shared_by: shared_by.clone(),
                            computer: computer.clone(),
                            shared_at: op.unsigned.at,
                            replaces: replaces.clone(),
                            status: DetailStatus::Current,
                            from_former_member: former,
                            space,
                        },
                    );
                    Ok(())
                }
            }
            KnowledgeBody::ShareArtifact {
                title,
                kind,
                language,
                content,
                replaces,
                origin,
            } => {
                if check_artifact(title, language, content).is_err()
                    || origin.chars().count() > MAX_ORIGIN_CHARS
                {
                    Err(KnowledgeRejection::InvalidDetail)
                } else if replaces
                    .iter()
                    .any(|old| !view.artifacts.contains_key(old) || !order.saw(hash, old))
                {
                    Err(KnowledgeRejection::UnknownDetail)
                } else {
                    view.artifacts.insert(
                        *hash,
                        SharedArtifact {
                            id: *hash,
                            title: title.trim().to_owned(),
                            kind: *kind,
                            language: language.trim().to_owned(),
                            content: content.clone(),
                            author,
                            person: Some(person),
                            shared_by: shared_by.clone(),
                            computer: computer.clone(),
                            shared_at: op.unsigned.at,
                            replaces: replaces.clone(),
                            status: DetailStatus::Current,
                            from_former_member: former,
                            origin: origin.clone(),
                            space,
                        },
                    );
                    Ok(())
                }
            }
            KnowledgeBody::Share {
                text,
                about,
                valid_at,
                replaces,
            } => {
                if check_share(text, about).is_err() {
                    Err(KnowledgeRejection::InvalidDetail)
                } else if replaces
                    .iter()
                    .any(|old| !view.details.contains_key(old) || !order.saw(hash, old))
                {
                    Err(KnowledgeRejection::UnknownDetail)
                } else {
                    view.details.insert(
                        *hash,
                        SharedDetail {
                            id: *hash,
                            text: text.trim().to_owned(),
                            about: about.clone(),
                            author,
                            person: Some(person),
                            shared_by,
                            computer,
                            shared_at: op.unsigned.at,
                            valid_at: *valid_at,
                            replaces: replaces.clone(),
                            status: DetailStatus::Current,
                            agreed_by: BTreeSet::new(),
                            from_former_member: former,
                            space,
                        },
                    );
                    Ok(())
                }
            }
            KnowledgeBody::Corroborate { detail } => {
                if order.saw(hash, detail) {
                    match view.details.get(detail) {
                        None => Err(KnowledgeRejection::UnknownDetail),
                        Some(target) if target.person == Some(person) => {
                            Err(KnowledgeRejection::NotAllowed)
                        }
                        Some(_) => {
                            if !former {
                                agreements.push((*detail, person));
                            }
                            Ok(())
                        }
                    }
                } else {
                    Err(KnowledgeRejection::UnknownDetail)
                }
            }
            KnowledgeBody::Withdraw { detail } | KnowledgeBody::Redact { detail } => {
                if order.saw(hash, detail) {
                    let admin = if has_membership_heads && snapshots.is_some() {
                        causal_role.is_some_and(super::Role::manages)
                    } else {
                        roster.role_of(&author).is_some_and(super::Role::manages)
                    };
                    // A removed device cannot withdraw or redact content authored
                    // after its removal, even if it stamps stale membership_heads.
                    let removed_before_target = former
                        && candidates.get(detail).is_some_and(|target_op| {
                            !target_op.unsigned.membership_heads.is_empty()
                                && snapshots
                                    .as_mut()
                                    .and_then(|snaps| {
                                        snaps.at(&target_op.unsigned.membership_heads)
                                    })
                                    .is_some_and(|target_roster| {
                                        target_roster.owner_of(&author).is_none()
                                    })
                        });
                    let owner = view
                        .details
                        .get(detail)
                        .map(|target| target.person)
                        .or_else(|| view.artifacts.get(detail).map(|target| target.person))
                        .or_else(|| view.templates.get(detail).map(|target| target.person))
                        .or_else(|| view.files.get(detail).map(|target| target.person))
                        .or_else(|| project_op_owners.get(detail).copied());
                    match owner {
                        None => Err(KnowledgeRejection::UnknownDetail),
                        Some(_) if removed_before_target => Err(KnowledgeRejection::NotAllowed),
                        Some(owner) if owner != Some(person) && !admin => {
                            Err(KnowledgeRejection::NotAllowed)
                        }
                        Some(_) => {
                            if matches!(body, KnowledgeBody::Redact { .. }) {
                                redactions.push(*detail);
                            } else {
                                withdrawals.push(*detail);
                            }
                            Ok(())
                        }
                    }
                } else {
                    Err(KnowledgeRejection::UnknownDetail)
                }
            }
        };
        match result {
            Ok(()) => {
                applied.insert(*hash);
            }
            Err(rejection) => {
                view.rejected.insert(*hash, rejection);
            }
        }
    }

    // Apply withdrawals and redactions BEFORE settling replacements so withdrawing
    // one side of a dispute clears `Disputed` on the survivor, while replacing a
    // withdrawn item still marks the old item `Replaced`.
    let mut inactive: BTreeSet<OpHash> = BTreeSet::new();
    for id in &withdrawals {
        inactive.insert(*id);
        if let Some(target) = view.details.get_mut(id)
            && !matches!(target.status, DetailStatus::Redacted)
        {
            target.status = DetailStatus::Withdrawn;
        }
        if let Some(target) = view.artifacts.get_mut(id)
            && !matches!(target.status, DetailStatus::Redacted)
        {
            target.status = DetailStatus::Withdrawn;
        }
        if let Some(target) = view.templates.get_mut(id)
            && !matches!(target.status, DetailStatus::Redacted)
        {
            target.status = DetailStatus::Withdrawn;
        }
        if let Some(target) = view.files.get_mut(id)
            && !matches!(target.status, DetailStatus::Redacted)
        {
            target.status = DetailStatus::Withdrawn;
        }
    }
    for id in &redactions {
        inactive.insert(*id);
        if let Some(target) = view.details.get_mut(id) {
            target.text.clear();
            target.about.clear();
            target.status = DetailStatus::Redacted;
        }
        if let Some(target) = view.artifacts.get_mut(id) {
            target.title.clear();
            target.content = std::sync::Arc::from("");
            target.status = DetailStatus::Redacted;
        }
        if let Some(target) = view.templates.get_mut(id) {
            target.erase();
            target.status = DetailStatus::Redacted;
        }
        if let Some(target) = view.files.get_mut(id) {
            target.erase();
            target.status = DetailStatus::Redacted;
        }
    }

    view.disputes = settle_replacements(&mut view.details, &order, &inactive);
    settle_replacements(&mut view.artifacts, &order, &inactive);
    settle_replacements(&mut view.templates, &order, &inactive);
    settle_replacements(&mut view.files, &order, &inactive);
    for (detail, person) in agreements {
        if let Some(target) = view.details.get_mut(&detail) {
            target.agreed_by.insert(person);
        }
    }
    let redacted_set: BTreeSet<OpHash> = redactions.iter().copied().collect();
    let mut redacted_project_uids: BTreeSet<String> = BTreeSet::new();
    for (op_hash, stamp, person, shared_by, former, change) in project_ops {
        let uid = change.project_uid();
        if redacted_set.contains(&op_hash) {
            redacted_project_uids.insert(uid.to_owned());
            let entry = view.live_projects.entry(uid.to_owned()).or_insert_with(|| {
                LiveProjectState::new(
                    uid.to_owned(),
                    space,
                    shared_by.clone(),
                    Some(person),
                    stamp,
                    former,
                )
            });
            entry.redact_item(stamp, change);
            continue;
        }
        if inactive.contains(&op_hash) {
            continue;
        }
        let entry = view.live_projects.entry(uid.to_owned()).or_insert_with(|| {
            LiveProjectState::new(
                uid.to_owned(),
                space,
                shared_by.clone(),
                Some(person),
                stamp,
                former,
            )
        });
        entry.apply_change(stamp, person, &shared_by, former, change);
    }
    for uid in redacted_project_uids {
        if let Some(project) = view.live_projects.get(&uid)
            && project.name.is_empty()
            && project.about.is_empty()
            && project.cards.is_empty()
            && project.notes.is_empty()
            && project.meetings.is_empty()
            && project.files.is_empty()
        {
            view.live_projects.remove(&uid);
        }
    }
    view.heads = order.heads(&nodes, &applied);
    view
}

/// Something shared that newer shares can replace: a detail, artifact, template or file.
trait Versioned {
    fn replaces(&self) -> &[OpHash];
    fn is_from_former_member(&self) -> bool;
    fn status(&self) -> &DetailStatus;
    fn set_status(&mut self, status: DetailStatus);
    /// Two replacements that say the same thing agree rather than conflict.
    fn same_as(&self, other: &Self) -> bool;
    /// Which side of a dispute is shown first: later `valid_at`, then later share.
    fn preference(&self) -> (Option<Timestamp>, Timestamp);
}

impl Versioned for SharedDetail {
    fn replaces(&self) -> &[OpHash] {
        &self.replaces
    }
    fn is_from_former_member(&self) -> bool {
        self.from_former_member
    }
    fn status(&self) -> &DetailStatus {
        &self.status
    }
    fn set_status(&mut self, status: DetailStatus) {
        self.status = status;
    }
    fn same_as(&self, other: &Self) -> bool {
        same_claim(self, other)
    }
    fn preference(&self) -> (Option<Timestamp>, Timestamp) {
        (self.valid_at, self.shared_at)
    }
}

impl Versioned for super::template::SharedTemplate {
    fn replaces(&self) -> &[OpHash] {
        &self.replaces
    }
    fn is_from_former_member(&self) -> bool {
        self.from_former_member
    }
    fn status(&self) -> &DetailStatus {
        &self.status
    }
    fn set_status(&mut self, status: DetailStatus) {
        self.status = status;
    }
    fn same_as(&self, other: &Self) -> bool {
        self.template == other.template
    }
    fn preference(&self) -> (Option<Timestamp>, Timestamp) {
        (None, self.shared_at)
    }
}

impl Versioned for SharedArtifact {
    fn replaces(&self) -> &[OpHash] {
        &self.replaces
    }
    fn is_from_former_member(&self) -> bool {
        self.from_former_member
    }
    fn status(&self) -> &DetailStatus {
        &self.status
    }
    fn set_status(&mut self, status: DetailStatus) {
        self.status = status;
    }
    fn same_as(&self, other: &Self) -> bool {
        self.title == other.title && self.content == other.content
    }
    fn preference(&self) -> (Option<Timestamp>, Timestamp) {
        (None, self.shared_at)
    }
}

impl Versioned for SharedFile {
    fn replaces(&self) -> &[OpHash] {
        &self.replaces
    }
    fn is_from_former_member(&self) -> bool {
        self.from_former_member
    }
    fn status(&self) -> &DetailStatus {
        &self.status
    }
    fn set_status(&mut self, status: DetailStatus) {
        self.status = status;
    }
    fn same_as(&self, other: &Self) -> bool {
        self.manifest == other.manifest && self.caption == other.caption
    }
    fn preference(&self) -> (Option<Timestamp>, Timestamp) {
        (None, self.shared_at)
    }
}

/// Marks replaced items, and disputes where replacements did not see each other.
/// Withdrawn and redacted items are excluded from active replacement/dispute sets,
/// while a withdrawn target replaced by an active item becomes `Replaced`.
fn settle_replacements<T: Versioned>(
    items: &mut BTreeMap<OpHash, T>,
    order: &dag::DagOrder,
    inactive: &BTreeSet<OpHash>,
) -> Vec<Vec<OpHash>> {
    // Which active shares replace each old item.
    let mut replaced_by: BTreeMap<OpHash, Vec<OpHash>> = BTreeMap::new();
    for (id, item) in items.iter() {
        if !item.is_from_former_member() && !inactive.contains(id) {
            for old in item.replaces() {
                replaced_by.entry(*old).or_default().push(*id);
            }
        }
    }
    let mut disputed: BTreeMap<OpHash, BTreeSet<OpHash>> = BTreeMap::new();
    for (old, replacements) in &replaced_by {
        if let Some(target) = items.get_mut(old)
            && !matches!(target.status(), DetailStatus::Redacted)
        {
            target.set_status(DetailStatus::Replaced {
                by: replacements.clone(),
            });
        }
        // Siblings that differ and did not see each other are in dispute, unless a
        // later replacement already retired them.
        for a in replacements {
            for b in replacements {
                if a < b && order.concurrent(a, b) && !items[a].same_as(&items[b]) {
                    disputed.entry(*a).or_default().insert(*b);
                    disputed.entry(*b).or_default().insert(*a);
                }
            }
        }
    }
    let mut groups: BTreeSet<Vec<OpHash>> = BTreeSet::new();
    for (id, others) in &disputed {
        if replaced_by.contains_key(id) {
            continue;
        }
        let mut members: Vec<OpHash> = others
            .iter()
            .copied()
            .filter(|other| !replaced_by.contains_key(other))
            .collect();
        if members.is_empty() {
            continue;
        }
        members.push(*id);
        members.sort();
        groups.insert(members);
    }
    for members in &groups {
        let chosen = members
            .iter()
            .copied()
            .max_by_key(|id| (items[id].preference(), *id))
            .expect("a dispute has at least two items");
        for id in members {
            let with = members
                .iter()
                .copied()
                .filter(|other| other != id)
                .collect();
            if let Some(item) = items.get_mut(id) {
                item.set_status(DetailStatus::Disputed {
                    with,
                    chosen: *id == chosen,
                });
            }
        }
    }
    groups.into_iter().collect()
}

/// Corrections that say the same thing agree rather than conflict.
fn same_claim(a: &SharedDetail, b: &SharedDetail) -> bool {
    normalise(&a.text) == normalise(&b.text) && a.valid_at == b.valid_at
}

fn normalise(text: &str) -> String {
    terms(text).collect::<Vec<_>>().join(" ")
}

/// Lowercase alphanumeric words; the shared tokenizer for matching and ranking.
fn terms(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// Words that carry no meaning on their own, so a question's "is" or "the" never
/// matches every detail.
const STOP_WORDS: &[&str] = &[
    "a", "about", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did",
    "do", "does", "for", "from", "had", "has", "have", "how", "i", "if", "in", "into", "is", "it",
    "its", "me", "my", "of", "on", "or", "our", "s", "so", "that", "the", "their", "them", "there",
    "they", "this", "to", "us", "was", "we", "were", "what", "when", "where", "which", "who",
    "why", "will", "with", "would", "you", "your",
];

/// A light English stemmer so "serviced", "service" and "servicing" meet. It only
/// trims common endings from longer words; it never needs to be linguistically exact,
/// just the same on both sides of the match.
fn stem(word: &str) -> String {
    let mut stem = word;
    if stem.chars().count() > 4 {
        for (suffix, keep) in [("ies", "y"), ("ing", ""), ("ed", ""), ("es", ""), ("s", "")] {
            if let Some(base) = stem.strip_suffix(suffix)
                && (suffix != "s" || !base.ends_with('s'))
            {
                let mut out = base.to_owned();
                out.push_str(keep);
                return trim_e(&out);
            }
        }
        stem = stem.strip_suffix('e').unwrap_or(stem);
    }
    stem.to_owned()
}

fn trim_e(word: &str) -> String {
    if word.chars().count() > 4 {
        word.strip_suffix('e').unwrap_or(word).to_owned()
    } else {
        word.to_owned()
    }
}

/// Words people ask with. They say nothing about what the question is about.
const ASKING_WORDS: &[&str] = &[
    "again", "all", "any", "find", "get", "give", "hello", "help", "hey", "hi", "just", "know",
    "let", "like", "many", "more", "much", "need", "no", "not", "now", "ok", "pleas", "please",
    "show", "some", "tell", "thank", "then", "use", "want", "yes",
];

/// A document with more words than this has most everyday words in it somewhere.
const LONG_DOCUMENT_WORDS: usize = 300;

/// Searchable keys for text: meaningful words, stemmed.
pub(super) fn keys(text: &str) -> impl Iterator<Item = String> + '_ {
    terms(text)
        .filter(|word| word.chars().count() > 1 && !STOP_WORDS.contains(&word.as_str()))
        .map(|word| stem(&word))
}

/// BM25 (k1 1.2, b 0.75) of each document's words against the query terms.
pub(super) fn bm25(query: &BTreeSet<String>, docs: &[&[String]]) -> Vec<f32> {
    const K1: f32 = 1.2;
    const B: f32 = 0.75;
    if docs.is_empty() {
        return Vec::new();
    }
    #[expect(clippy::cast_precision_loss, reason = "document counts are small")]
    let total = docs.len() as f32;
    #[expect(clippy::cast_precision_loss, reason = "word counts are small")]
    let average = docs.iter().map(|words| words.len()).sum::<usize>() as f32 / total;
    // How rare each query term is depends only on the term, so it is worked out
    // once here. Inside the loop below it was a scan of every document for every
    // (document, term) pair: quadratic in the number of notes.
    let rarity: Vec<f32> = query
        .iter()
        .map(|term| {
            #[expect(clippy::cast_precision_loss, reason = "counts are small")]
            let containing = docs.iter().filter(|w| w.contains(term)).count() as f32;
            ((total - containing + 0.5) / (containing + 0.5) + 1.0).ln()
        })
        .collect();
    docs.iter()
        .map(|words| {
            #[expect(clippy::cast_precision_loss, reason = "word counts are small")]
            let length = words.len() as f32;
            query
                .iter()
                .zip(&rarity)
                .map(|(term, idf)| {
                    #[expect(clippy::cast_precision_loss, reason = "counts are small")]
                    let frequency = words.iter().filter(|w| *w == term).count() as f32;
                    if frequency == 0.0 {
                        return 0.0;
                    }
                    idf * frequency * (K1 + 1.0)
                        / (frequency + K1 * (1.0 - B + B * length / average.max(1.0)))
                })
                .sum()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_worth_mentioning_only_when_it_is_clearly_about_the_question() {
        let mut view = KnowledgeView::default();
        let detail = |id: u8, text: &str| SharedDetail {
            id: OpHash([id; 32]),
            text: text.into(),
            about: Vec::new(),
            valid_at: None,
            author: DeviceId([1; 32]),
            person: None,
            shared_by: "Dad".into(),
            computer: "Desktop".into(),
            shared_at: Timestamp(1),
            replaces: Vec::new(),
            status: DetailStatus::Current,
            agreed_by: BTreeSet::new(),
            from_former_member: false,
            space: Space::Group,
        };
        for (id, text) in [
            (1, "The boiler service is booked for 12 March"),
            (2, "Dinner with gran on Sunday"),
        ] {
            view.details.insert(OpHash([id; 32]), detail(id, text));
        }
        assert_eq!(view.clearly_about("When is the boiler serviced?"), Some(2));
        assert_eq!(
            view.clearly_about("Please tell me about the boiler"),
            Some(1)
        );
        for passing in [
            "",
            "Hello, can you help me?",
            "What should I cook for dinner tonight?",
            "Write a poem about the sea",
        ] {
            assert_eq!(view.clearly_about(passing), None, "{passing}");
        }
    }

    /// The ranking as it was first written: rarity recomputed for every pair.
    #[expect(clippy::cast_precision_loss, reason = "counts are small")]
    fn bm25_reference(query: &BTreeSet<String>, docs: &[Vec<String>]) -> Vec<f32> {
        let total = docs.len() as f32;
        let average = docs.iter().map(Vec::len).sum::<usize>() as f32 / total;
        docs.iter()
            .map(|words| {
                let length = words.len() as f32;
                query
                    .iter()
                    .map(|term| {
                        let frequency = words.iter().filter(|w| *w == term).count() as f32;
                        if frequency == 0.0 {
                            return 0.0;
                        }
                        let containing = docs.iter().filter(|w| w.contains(term)).count() as f32;
                        let idf = ((total - containing + 0.5) / (containing + 0.5) + 1.0).ln();
                        idf * frequency * (1.2 + 1.0)
                            / (frequency + 1.2 * (1.0 - 0.75 + 0.75 * length / average.max(1.0)))
                    })
                    .sum()
            })
            .collect()
    }

    #[test]
    fn ranking_scores_are_exactly_what_they_were_before_the_speed_up() {
        let vocabulary = [
            "boiler",
            "service",
            "dentist",
            "school",
            "milk",
            "car",
            "insurance",
            "holiday",
            "garden",
            "wifi",
            "password",
            "recipe",
        ];
        // Reproducible documents of varied length, some empty, with repeats.
        let mut state = 7_u64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 40).expect("fits")
        };
        let docs: Vec<Vec<String>> = (0..300)
            .map(|n| {
                (0..(n % 23))
                    .map(|_| vocabulary[next() % vocabulary.len()].to_owned())
                    .collect()
            })
            .collect();
        for words in [
            vec!["boiler"],
            vec!["milk", "recipe", "garden"],
            vec!["nothing", "matches"],
            vec!["wifi", "password", "absent", "car", "school"],
        ] {
            let query: BTreeSet<String> = words.into_iter().map(str::to_owned).collect();
            let doc_slices: Vec<&[String]> = docs.iter().map(Vec::as_slice).collect();
            let fast = bm25(&query, &doc_slices);
            let slow = bm25_reference(&query, &docs);
            assert_eq!(fast.len(), docs.len());
            for (a, b) in fast.iter().zip(&slow) {
                assert_eq!(a.to_bits(), b.to_bits());
            }
        }
        assert_eq!(
            bm25(&BTreeSet::from(["milk".to_owned()]), &[]),
            Vec::<f32>::new()
        );
    }
}

/// One shared detail ranked for a question.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedHit {
    pub detail: SharedDetail,
    pub score: f32,
}

/// One shared artifact ranked for a question.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedArtifactHit {
    pub artifact: SharedArtifact,
    pub score: f32,
}

impl KnowledgeView {
    fn search_index(&self) -> &LaneSearchIndex {
        /// Long artifacts are ranked by their opening, which is what they are about.
        const RANKED_CHARS: usize = 20_000;
        self.search_cache.0.get_or_init(|| {
            let details = self
                .usable()
                .map(|detail| {
                    let mut words: Vec<String> = keys(&detail.text).collect();
                    for topic in &detail.about {
                        words.extend(keys(topic));
                    }
                    (detail.id, words)
                })
                .collect();
            let artifacts = self
                .artifacts
                .values()
                .filter(|artifact| artifact.is_latest())
                .map(|artifact| {
                    let opening: String = artifact.content.chars().take(RANKED_CHARS).collect();
                    let mut words: Vec<String> = keys(&artifact.title).collect();
                    words.extend(keys(&artifact.title));
                    words.extend(keys(&opening));
                    (artifact.id, words)
                })
                .collect();
            LaneSearchIndex { details, artifacts }
        })
    }

    /// Details helpers may use, newest first.
    pub fn usable(&self) -> impl Iterator<Item = &SharedDetail> {
        let mut details: Vec<&SharedDetail> = self
            .details
            .values()
            .filter(|detail| detail.usable())
            .collect();
        details.sort_by(|a, b| b.shared_at.cmp(&a.shared_at).then(b.id.cmp(&a.id)));
        details.into_iter()
    }

    /// Ranks usable details for `question` with BM25 (k1 1.2, b 0.75) over text and
    /// topics, then weights agreement up and unresolved disputes down.
    pub fn search(&self, question: &str, limit: usize) -> Vec<SharedHit> {
        let query: BTreeSet<String> = keys(question).collect();
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let index = self.search_index();
        let docs: Vec<&[String]> = index
            .details
            .iter()
            .map(|(_, words)| words.as_slice())
            .collect();
        let mut hits: Vec<SharedHit> = index
            .details
            .iter()
            .zip(bm25(&query, &docs))
            .filter(|(_, score)| *score > 0.0)
            .filter_map(|((id, _), score)| {
                let detail = self.details.get(id)?;
                #[expect(clippy::cast_precision_loss, reason = "agreement counts are small")]
                let agreement = 1.0 + 0.25 * detail.agreed_by.len().min(4) as f32;
                let dispute = match detail.status {
                    DetailStatus::Disputed { chosen: true, .. } => 0.8,
                    DetailStatus::Disputed { chosen: false, .. } => 0.6,
                    _ => 1.0,
                };
                Some(SharedHit {
                    detail: detail.clone(),
                    score: score * agreement * dispute,
                })
            })
            .collect();
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| b.detail.shared_at.cmp(&a.detail.shared_at))
                .then_with(|| a.detail.id.cmp(&b.detail.id))
        });
        hits.truncate(limit);
        hits
    }

    /// How many of the words `question` is about the best note or document here has,
    /// when it clearly is about the same thing. A ranking always has a first place;
    /// this says whether that place is worth telling the person about.
    pub fn clearly_about(&self, question: &str) -> Option<usize> {
        let asked: BTreeSet<String> = keys(question)
            .filter(|word| !ASKING_WORDS.contains(&word.as_str()))
            .collect();
        let index = self.search_index();
        let shared_words = |words: &[String]| {
            let shared = asked.iter().filter(|word| words.contains(word)).count();
            let enough = match asked.len() {
                0 => false,
                1 => shared == 1,
                all => shared >= 2 && (shared * 2 >= all || (shared >= 3 && shared * 3 >= all)),
            };
            enough.then_some(shared)
        };
        let details = (index.details.iter()).filter_map(|(_, words)| shared_words(words));
        let artifacts = index.artifacts.iter().filter_map(|(id, words)| {
            let shared = shared_words(words)?;
            let named = || {
                (self.artifacts.get(id))
                    .is_some_and(|artifact| keys(&artifact.title).any(|word| asked.contains(&word)))
            };
            (words.len() <= LONG_DOCUMENT_WORDS || named()).then_some(shared)
        });
        details.chain(artifacts).max()
    }

    /// Ranks the latest shared artifacts for `question` with the same BM25 as details,
    /// over the title (counted twice) and the start of the content. Best first.
    pub fn search_artifacts(&self, question: &str, limit: usize) -> Vec<&SharedArtifact> {
        let query: BTreeSet<String> = keys(question).collect();
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let index = self.search_index();
        let docs: Vec<&[String]> = index
            .artifacts
            .iter()
            .map(|(_, words)| words.as_slice())
            .collect();
        let mut hits: Vec<(&SharedArtifact, f32)> = index
            .artifacts
            .iter()
            .zip(bm25(&query, &docs))
            .filter(|(_, score)| *score > 0.0)
            .filter_map(|((id, _), score)| self.artifacts.get(id).map(|a| (a, score)))
            .collect();
        hits.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| b.0.shared_at.cmp(&a.0.shared_at))
                .then_with(|| a.0.id.cmp(&b.0.id))
        });
        hits.into_iter()
            .take(limit)
            .map(|(artifact, _)| artifact)
            .collect()
    }

    /// Ranks the latest shared artifacts for `question`, including BM25 scores.
    pub fn search_artifacts_scored(&self, question: &str, limit: usize) -> Vec<SharedArtifactHit> {
        let query: BTreeSet<String> = keys(question).collect();
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let index = self.search_index();
        let docs: Vec<&[String]> = index
            .artifacts
            .iter()
            .map(|(_, words)| words.as_slice())
            .collect();
        let mut hits: Vec<SharedArtifactHit> = index
            .artifacts
            .iter()
            .zip(bm25(&query, &docs))
            .filter(|(_, score)| *score > 0.0)
            .filter_map(|((id, _), score)| {
                self.artifacts.get(id).map(|artifact| SharedArtifactHit {
                    artifact: artifact.clone(),
                    score,
                })
            })
            .collect();
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| b.artifact.shared_at.cmp(&a.artifact.shared_at))
                .then_with(|| a.artifact.id.cmp(&b.artifact.id))
        });
        hits.truncate(limit);
        hits
    }

    /// Shared chunked files, latest versions first, newest first.
    pub fn shared_files(&self) -> Vec<SharedFile> {
        let mut files: Vec<_> = self.files.values().cloned().collect();
        files.sort_by(|a, b| {
            b.is_latest()
                .cmp(&a.is_latest())
                .then(b.shared_at.cmp(&a.shared_at))
                .then(b.id.cmp(&a.id))
        });
        files
    }

    /// Live shared projects, newest update first.
    pub fn live_projects_list(&self) -> Vec<LiveProjectState> {
        let mut projects: Vec<_> = self.live_projects.values().cloned().collect();
        projects.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then(a.project_uid.cmp(&b.project_uid))
        });
        projects
    }

    /// Shared helpers and schedules, latest versions first, newest first.
    pub fn shared_templates(&self) -> Vec<super::template::SharedTemplate> {
        let mut templates: Vec<_> = self.templates.values().cloned().collect();
        templates.sort_by(|a, b| {
            b.is_latest()
                .cmp(&a.is_latest())
                .then(b.shared_at.cmp(&a.shared_at))
                .then(b.id.cmp(&a.id))
        });
        templates
    }

    /// Granular counts across every shared item kind in this view.
    pub fn shared_item_counts(&self) -> SharedCounts {
        SharedCounts {
            details: self.details.len(),
            artifacts: self.artifacts.len(),
            templates: self.templates.len(),
            files: self.files.len(),
            live_projects: self.live_projects.len(),
        }
    }

    /// How many shared details and other shared items (artifacts, templates, files,
    /// and live projects) this view holds, without copying or sorting anything.
    pub fn shared_counts(&self) -> (usize, usize) {
        (
            self.details.len(),
            self.artifacts.len()
                + self.templates.len()
                + self.files.len()
                + self.live_projects.len(),
        )
    }

    /// Shared artifacts, newest first: the latest version of each (both, when two
    /// were made at once), then older and withdrawn versions.
    pub fn shared_artifacts(&self) -> Vec<SharedArtifact> {
        let mut artifacts: Vec<SharedArtifact> = self.artifacts.values().cloned().collect();
        artifacts.sort_by(|a, b| {
            b.is_latest()
                .cmp(&a.is_latest())
                .then(b.shared_at.cmp(&a.shared_at))
                .then(b.id.cmp(&a.id))
        });
        artifacts
    }

    /// What a new version of `artifact` should replace: the latest versions that grew
    /// from it, so sharing an edit of an old copy never forks the history. Empty when
    /// the artifact is unknown here (then the edit is shared as a new artifact).
    pub fn latest_versions_of(&self, artifact: &OpHash) -> Vec<OpHash> {
        if !self.artifacts.contains_key(artifact) {
            return Vec::new();
        }
        let mut latest: Vec<OpHash> = self
            .artifacts
            .values()
            .filter(|candidate| {
                !matches!(
                    candidate.status,
                    DetailStatus::Replaced { .. } | DetailStatus::Redacted
                ) && candidate.lineage(&self.artifacts).contains(artifact)
            })
            .map(|candidate| candidate.id)
            .collect();
        if latest.is_empty() {
            latest.push(*artifact);
        }
        latest.sort();
        latest
    }

    /// The newest lane key that may encrypt new content in this view's space.
    pub fn usable_key(&self, roster: &GroupState) -> Option<OpHash> {
        super::lane_keys::usable_key(&self.keys, &self.space.audience(roster))
    }

    /// The key `me` should add with, and the computers that must hold it. A
    /// reader uses the space's newest usable key, held by the space's audience. A
    /// Contributor uses a key of its own (see [`super::contributor_key`]), held
    /// by the readers and its own person's computers.
    pub fn key_for(
        &self,
        roster: &GroupState,
        me: &DeviceId,
    ) -> (Option<OpHash>, BTreeSet<DeviceId>) {
        let audience = self.space.audience(roster);
        match self.space.contributor_devices(roster, me) {
            None => (
                super::lane_keys::usable_key(&self.keys, &audience),
                audience,
            ),
            Some(mine) => {
                let key = super::lane_keys::contributor_key(&self.keys, &audience, &mine);
                (key, audience.union(&mine).copied().collect())
            }
        }
    }

    /// The next operation this computer should sign in this lane.
    /// Returns `(seq, op_hash)` of `author`'s latest operation in this lane, if any.
    pub fn author_tip(&self, author: &DeviceId) -> Option<(u64, OpHash)> {
        self.tips.get(author).copied()
    }

    pub fn draft(
        &self,
        author: DeviceId,
        at: Timestamp,
        body: KnowledgeBody,
    ) -> Option<UnsignedKnowledge> {
        let (group, lane) = self.lane?;
        let (seq, prev) = match self.tips.get(&author) {
            Some(&(seq, hash)) => (seq + 1, Some(hash)),
            None => (1, None),
        };
        let deps = self
            .heads
            .iter()
            .copied()
            .filter(|head| Some(*head) != prev)
            .collect();
        Some(UnsignedKnowledge {
            group,
            lane,
            author,
            seq,
            prev,
            deps,
            at,
            membership_heads: Vec::new(),
            payload_hash: None,
            body,
        })
    }
}
