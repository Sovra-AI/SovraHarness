//! What computers in a group say to each other, and the ports that carry it.
//!
//! Three requests are enough for a working group:
//!
//! - **Join**: a computer holding an invite proves it (bound to both computers' keys,
//!   so a captured proof is useless elsewhere) and receives the group's history.
//! - **Sync**: "here is what I have"; the answer carries what the asker lacks and lists
//!   what the answerer lacks, which the asker then **Push**es. Sets of immutable,
//!   hash-addressed operations make this order-free and idempotent.
//! - **Push**: new operations, sent as soon as they are made.
//!
//! Only computers in the roster may sync or push; joining needs a live invite. The
//! transport authenticates who is speaking (the QUIC handshake proves the key), so
//! handlers receive a trusted [`DeviceId`] and decide everything else here, purely.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Work the transport needs run in the background (one task per connection). The
/// runtime provides this so every task has an owner and is cancelled on shutdown.
pub type Spawn = Arc<dyn Fn(Pin<Box<dyn Future<Output = ()> + Send>>) + Send + Sync>;

/// Runs a piece of plain computing (no waiting on the network) somewhere it does
/// not hold up the async threads, and finishes when it has run. The runtime
/// provides this; a transport uses it for work that takes a noticeable fraction
/// of a second, such as packing or unpacking a message of several megabytes.
pub type RunBlocking =
    Arc<dyn Fn(Box<dyn FnOnce() + Send>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::fold::GroupState;
use super::keys::{ContentHash, DeviceId, GroupId, OpHash, PersonId, Signature, SignatureVerifier};
use super::knowledge::KnowledgeOp;
use super::lane_keys::Bytes;
use super::membership::MembershipOp;

/// The application protocol name negotiated in the QUIC handshake. Versioned so
/// computers on different releases can be told apart.
pub const PEER_ALPN: &[u8] = b"sovra/group/1";
/// The same messages with every frame deflated. Shared documents travel as hex
/// inside JSON, twice their size; through a relay, which passes only tens of
/// kilobytes a second, halving that is the difference between seconds and
/// minutes. Computers offer both names and fall back to [`PEER_ALPN`] with a
/// computer that only knows the first.
pub const PEER_ALPN_DEFLATE: &[u8] = b"sovra/group/2";
/// Next-gen framing with chunked blob transfers, `CPace` PAKE, and head gossip.
pub const PEER_ALPN_V3: &[u8] = b"sovra/group/3";
/// Largest single message either way; a group's whole history fits comfortably.
pub const MAX_PEER_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

/// Most shared-knowledge bytes one message carries. Shared artifacts make a history
/// larger than one message; whatever does not fit follows on the next sync round.
/// Kept small so that on a slow relayed connection each round lands, is saved
/// and never has to be sent again, instead of one huge message that is lost
/// whole if the connection drops near its end.
pub const MAX_REPLY_KNOWLEDGE_BYTES: usize = 1024 * 1024;

/// Keeps operations, in order, until `budget` estimated wire bytes are used. The
/// first one is always kept so every round makes progress. Returns whether any were
/// left out. Uses an O(1) size estimate instead of JSON-encoding every probe.
pub fn within_budget(ops: Vec<KnowledgeOp>, budget: usize) -> (Vec<KnowledgeOp>, bool) {
    let mut used = 0usize;
    let mut kept = Vec::with_capacity(ops.len());
    let total = ops.len();
    for op in ops {
        let size = op.estimated_wire_bytes();
        if !kept.is_empty() && used.saturating_add(size) > budget {
            break;
        }
        used = used.saturating_add(size);
        kept.push(op);
    }
    let trimmed = kept.len() < total;
    (kept, trimmed)
}

/// [`within_budget`] over operations where they lie: only the ones kept are
/// copied, and looking stops at the first that does not fit. For answering a
/// catch-up from a long history without copying all of it to keep a megabyte.
pub fn take_within_budget<'a>(
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
    budget: usize,
) -> Vec<KnowledgeOp> {
    let mut used = 0usize;
    let mut kept = Vec::new();
    for op in ops {
        let size = op.estimated_wire_bytes();
        if !kept.is_empty() && used.saturating_add(size) > budget {
            break;
        }
        used = used.saturating_add(size);
        kept.push(op.clone());
    }
    kept
}

/// What a computer holds of one set of operations, in forty-odd bytes: how many,
/// and a hash over their hashes in order. Two computers whose digests agree hold
/// the same set, so a catch-up can start by comparing these instead of sending
/// every hash it has (see [`PeerRequest::SyncCheck`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDigest {
    pub count: u64,
    pub sum: ContentHash,
}

impl SetDigest {
    /// The digest of `hashes`. A cryptographic hash over the sorted hashes, not a
    /// sum or an exclusive-or of them: those can be made to collide on purpose.
    pub fn of(hashes: &BTreeSet<OpHash>) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"sovra-set-digest-v1");
        for hash in hashes {
            hasher.update(hash.as_bytes());
        }
        Self {
            count: u64::try_from(hashes.len()).unwrap_or(u64::MAX),
            sum: ContentHash(hasher.finalize().into()),
        }
    }
}

/// The digest of each lane's knowledge operations.
pub fn knowledge_digests<'a>(
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
) -> BTreeMap<super::knowledge::LaneId, SetDigest> {
    let mut lanes: BTreeMap<super::knowledge::LaneId, BTreeSet<OpHash>> = BTreeMap::new();
    for op in ops {
        lanes
            .entry(op.unsigned().lane)
            .or_default()
            .insert(op.hash());
    }
    lanes
        .iter()
        .map(|(lane, hashes)| (*lane, SetDigest::of(hashes)))
        .collect()
}

/// Whether two computers hold the same knowledge in every lane both may hold.
/// Two devices of the same person always compare their lanes (even for a
/// `Role::Contributor`), and a contributor holding unconfirmed ops in a group or
/// department lane forces `Sync` instead of falsely returning `true`.
pub fn same_knowledge(
    roster: &GroupState,
    (me, mine): (&DeviceId, &BTreeMap<super::knowledge::LaneId, SetDigest>),
    (them, theirs): (&DeviceId, &BTreeMap<super::knowledge::LaneId, SetDigest>),
) -> bool {
    let empty = BTreeMap::new();
    same_knowledge_checked(roster, (me, mine, &empty), (them, theirs, &empty))
}

/// [`same_knowledge`] with optional `contributor_lanes` digests so a reader can
/// confirm it already holds a contributor's authored ops without skipping delivery.
pub fn same_knowledge_checked(
    roster: &GroupState,
    (me, mine, my_contrib): (
        &DeviceId,
        &BTreeMap<super::knowledge::LaneId, SetDigest>,
        &BTreeMap<super::knowledge::LaneId, SetDigest>,
    ),
    (them, theirs, their_contrib): (
        &DeviceId,
        &BTreeMap<super::knowledge::LaneId, SetDigest>,
        &BTreeMap<super::knowledge::LaneId, SetDigest>,
    ),
) -> bool {
    let lanes = super::space::lane_map(roster);
    let is_contributor = |device: &DeviceId| {
        roster
            .role_of(device)
            .is_some_and(|role| role.writes() && !role.reads())
    };
    let same_person = matches!(
        (roster.owner_of(me), roster.owner_of(them)),
        (Some(a), Some(b)) if a.person == b.person
    );
    let all_lanes: BTreeSet<&super::knowledge::LaneId> = mine
        .keys()
        .chain(theirs.keys())
        .chain(my_contrib.keys())
        .chain(their_contrib.keys())
        .collect();
    for lane in all_lanes {
        let Some(space) = lanes.get(lane) else {
            continue;
        };
        if space.syncs_between(roster, me, them) {
            if mine.get(lane) != theirs.get(lane) {
                return false;
            }
            continue;
        }
        // Contributor -> reader (or reader -> contributor) on a group/department lane:
        // never skip catch-up when the contributor holds ops not yet confirmed here.
        if !same_person && (is_contributor(me) || is_contributor(them)) {
            let (sender_digests, sender_contrib, receiver_contrib) = if is_contributor(me) {
                (mine, my_contrib, their_contrib)
            } else {
                (theirs, their_contrib, my_contrib)
            };
            if let Some(sent) = sender_contrib.get(lane).filter(|d| d.count > 0) {
                if receiver_contrib.get(lane) != Some(sent) {
                    return false;
                }
            } else if sender_digests.get(lane).is_some_and(|d| d.count > 0) {
                return false;
            }
        }
    }
    true
}

/// Computes the per-lane digest of operations authored by `person` (for confirming
/// delivery from a `Role::Contributor` during `SyncCheck`).
pub fn authored_lane_digests<'a>(
    roster: &GroupState,
    person: &PersonId,
    ops: impl IntoIterator<Item = &'a KnowledgeOp>,
) -> BTreeMap<super::knowledge::LaneId, SetDigest> {
    let mut lanes: BTreeMap<super::knowledge::LaneId, BTreeSet<OpHash>> = BTreeMap::new();
    for op in ops {
        let owner = roster
            .owner_of(&op.unsigned().author)
            .map(|member| member.person)
            .or_else(|| {
                roster
                    .former_devices
                    .get(&op.unsigned().author)
                    .map(|(p, _)| *p)
            });
        if owner == Some(*person) {
            lanes
                .entry(op.unsigned().lane)
                .or_default()
                .insert(op.hash());
        }
    }
    lanes
        .iter()
        .map(|(lane, hashes)| (*lane, SetDigest::of(hashes)))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum PeerRequest {
    Join {
        group: GroupId,
        proof: [u8; 32],
        person: PersonId,
        person_name: String,
        computer_name: String,
        /// How to reach the joiner, so the group can sync with it.
        from: PeerAddress,
    },
    Sync {
        group: GroupId,
        membership: BTreeSet<OpHash>,
        knowledge: BTreeSet<OpHash>,
        from: PeerAddress,
    },
    /// "Do you hold what I hold?": asked before a [`Self::Sync`], which lists
    /// every hash and so grows with the group's history. Answered with
    /// [`PeerResponse::SyncChecked`]; when both hold the same there is nothing
    /// more to send. A computer on a Sovra from before this request cannot read
    /// it and answers [`Refusal::Malformed`]: the asker then sends the full
    /// `Sync`, as it always did.
    SyncCheck {
        group: GroupId,
        membership: SetDigest,
        /// Per lane, so two computers that share only some lanes can still agree.
        knowledge: BTreeMap<super::knowledge::LaneId, SetDigest>,
        /// Sent by a `Role::Contributor` with digests of ops it authored per lane so
        /// readers never falsely report `same: true` and skip delivery.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        contributor_lanes: BTreeMap<super::knowledge::LaneId, SetDigest>,
        from: PeerAddress,
    },
    Push {
        group: GroupId,
        membership: Vec<MembershipOp>,
        knowledge: Vec<KnowledgeOp>,
    },
    /// Federated recall: "search your memory for this", answered only by computers
    /// whose owner turned answering on (see `group::federated`).
    Ask { group: GroupId, question: String },
    /// Same room: "I typed your code". The proof binds the code to both computers;
    /// the inviting computer allows one guess, then both people compare pictures.
    JoinByCode {
        proof: [u8; 32],
        person: PersonId,
        computer_name: String,
        from: PeerAddress,
    },
    /// Same room: the joining person's answer to "do the pictures match?". The
    /// inviting computer answers only once its own person has answered too.
    ConfirmJoin { matches: bool },
    /// Work handoff: "start answering this chat turn with your AI" (no tools travel).
    Work {
        group: GroupId,
        id: super::work::JobId,
        job: super::work::ChatJob,
    },
    /// "The answer's words after byte `from`" (answered within about a second).
    WorkNext {
        group: GroupId,
        id: super::work::JobId,
        from: usize,
    },
    /// "Stop that job now."
    WorkCancel {
        group: GroupId,
        id: super::work::JobId,
    },
    /// "Send the audit-history entries I lack": how far the asker's copy of each
    /// computer's history goes (see `crate::swarm::audit::FleetAudit`).
    AuditSync {
        group: GroupId,
        have: BTreeMap<DeviceId, u64>,
    },
    /// Training between group computers: work packets for a shared run, finding
    /// such a run, and fetching finished models. Membership alone starts no work
    /// and shares no text: a run is served only after its owner explicitly started
    /// it with the group, and a computer helps only with its owner's permission.
    Training {
        group: GroupId,
        work: crate::training::TrainingPeerRequest,
    },
    /// Between admin computers only: "these are my invites, and these of yours I
    /// spent", so any admin who is online can let an invited person in while the
    /// inviting computer is off (see `group::may_hand_over_invites`).
    Invites {
        group: GroupId,
        mine: Vec<super::pairing::SavedInvite>,
        used: Vec<super::pairing::InviteId>,
    },
    /// Fetch a content-addressed encrypted blob or chunk (up to 256 KiB + AEAD tag).
    GetBlobChunk {
        group: GroupId,
        hash: ContentHash,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chunk_index: Option<u32>,
    },
    /// `CPace` same-room pairing start with an ephemeral share.
    PakeStart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<GroupId>,
        hint: u8,
        peer_share: Bytes,
        person: PersonId,
        computer_name: String,
        from: PeerAddress,
    },
    /// `CPace` confirmation MAC plus the human's answer to the matching-emoji check.
    PakeConfirm {
        client_confirm: [u8; 32],
        matches: bool,
    },
    /// Lightweight per-lane head digest notification to trigger immediate catch-up.
    HeadDigest {
        group: GroupId,
        lane: super::knowledge::LaneId,
        count: u64,
        head: Option<OpHash>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "response", rename_all = "snake_case")]
pub enum PeerResponse {
    /// The joiner's history: everything it needs to fold the group itself.
    Joined {
        membership: Vec<MembershipOp>,
        knowledge: Vec<KnowledgeOp>,
    },
    /// Operations the asker lacked, and hashes the answerer lacks.
    Synced {
        membership: Vec<MembershipOp>,
        knowledge: Vec<KnowledgeOp>,
        want_membership: BTreeSet<OpHash>,
        want_knowledge: BTreeSet<OpHash>,
    },
    /// The answer to [`PeerRequest::SyncCheck`]: whether both computers hold the
    /// same membership history and the same knowledge in every lane they share.
    SyncChecked {
        same: bool,
    },
    Accepted,
    /// A few short answers from the asked computer's own memory.
    Answered {
        items: Vec<super::federated::FederatedItem>,
    },
    /// A helping computer accepted a chat job.
    WorkStarted,
    /// New words of a chat job's answer.
    WorkProgress {
        progress: super::work::WorkProgress,
    },
    /// The code was right: compare pictures now. Carries what the joiner needs to
    /// derive them and to know what it is joining.
    CodeCheck {
        group: GroupId,
        group_name: String,
        inviter_name: String,
        /// The name the joining computer's person will have in the group.
        person_name: String,
    },
    Refused {
        reason: Refusal,
    },
    /// Signed audit entries the asker lacked; it checks every one itself.
    AuditEntries {
        entries: Vec<crate::swarm::ledger::LedgerEntry>,
    },
    Training {
        work: crate::training::TrainingPeerResponse,
    },
    /// Encrypted blob or file chunk matching the requested [`ContentHash`].
    BlobChunk {
        hash: ContentHash,
        data: Bytes,
    },
    /// Server reply to [`PeerRequest::PakeStart`] carrying its ephemeral share and MAC.
    PakeChallenge {
        group: GroupId,
        group_name: String,
        inviter_name: String,
        person_name: String,
        server_share: Bytes,
        server_confirm: [u8; 32],
    },
}

/// Largest serialized group head/presence gossip message in bytes.
pub const MAX_GROUP_GOSSIP_BYTES: usize = 4096;

/// Signed broadcast announcements for instant catch-up and live presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "gossip", rename_all = "snake_case")]
pub enum GroupGossip {
    Heads {
        group: GroupId,
        lane: super::knowledge::LaneId,
        count: u64,
        head: Option<OpHash>,
        sender: DeviceId,
        at: crate::Timestamp,
        sig: Signature,
    },
    Presence {
        group: GroupId,
        sender: DeviceId,
        at: crate::Timestamp,
        sig: Signature,
    },
}

impl GroupGossip {
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut bytes = b"sovra-group-gossip-v1\n".to_vec();
        match self {
            Self::Heads {
                group,
                lane,
                count,
                head,
                sender,
                at,
                ..
            } => {
                bytes.extend_from_slice(b"heads");
                bytes.extend_from_slice(group.as_bytes());
                bytes.extend_from_slice(lane.0.as_bytes());
                bytes.extend_from_slice(&count.to_le_bytes());
                match head {
                    Some(h) => {
                        bytes.push(1);
                        bytes.extend_from_slice(h.as_bytes());
                    }
                    None => bytes.push(0),
                }
                bytes.extend_from_slice(sender.as_bytes());
                bytes.extend_from_slice(&at.0.to_le_bytes());
            }
            Self::Presence {
                group, sender, at, ..
            } => {
                bytes.extend_from_slice(b"presence");
                bytes.extend_from_slice(group.as_bytes());
                bytes.extend_from_slice(sender.as_bytes());
                bytes.extend_from_slice(&at.0.to_le_bytes());
            }
        }
        bytes
    }

    pub const fn sender(&self) -> DeviceId {
        match self {
            Self::Heads { sender, .. } | Self::Presence { sender, .. } => *sender,
        }
    }

    pub fn verify(&self, verifier: &dyn SignatureVerifier) -> bool {
        let (sender, sig) = match self {
            Self::Heads { sender, sig, .. } | Self::Presence { sender, sig, .. } => (sender, sig),
        };
        verifier.verify(sender, &self.signing_bytes(), sig)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("group gossip is plain data")
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        (bytes.len() <= MAX_GROUP_GOSSIP_BYTES)
            .then(|| serde_json::from_slice(bytes).ok())
            .flatten()
    }
}

/// Why a request was turned down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    NotAMember,
    WrongGroup,
    InviteUnknown,
    InviteExpired,
    InviteUsed,
    Malformed,
    /// This computer's owner has not turned on answering, or it is asked too often.
    NotAnswering,
    /// This computer is not helping with work now (off, no AI, or busy).
    NotHelping,
    /// Sent by computers on the first training release when their training switch
    /// was off. Newer computers answer a training request they cannot serve with
    /// `TrainingPeerResponse::Unavailable` instead, and still understand this.
    NotTraining,
}

/// The bytes a join proof is bound to: both computers and the group.
pub fn join_transcript(inviter: &DeviceId, joiner: &DeviceId, group: &GroupId) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(b"sovra-join-v1");
    hasher.update(inviter.as_bytes());
    hasher.update(joiner.as_bytes());
    hasher.update(group.as_bytes());
    hasher.finalize().to_vec()
}

/// Whether a request from `from` may be served at all. Joining is the only request a
/// computer outside the roster may make.
pub fn admits_request(
    roster: Option<&GroupState>,
    from: &DeviceId,
    request: &PeerRequest,
) -> Result<(), Refusal> {
    let group = match request {
        // Anyone nearby may try a same-room code; the code and pictures decide.
        PeerRequest::JoinByCode { .. }
        | PeerRequest::ConfirmJoin { .. }
        | PeerRequest::PakeStart { .. }
        | PeerRequest::PakeConfirm { .. } => {
            return roster.map(|_| ()).ok_or(Refusal::WrongGroup);
        }
        PeerRequest::Join { group, .. } => {
            return match roster {
                Some(state) if state.group == *group => Ok(()),
                _ => Err(Refusal::WrongGroup),
            };
        }
        PeerRequest::Sync { group, .. }
        | PeerRequest::SyncCheck { group, .. }
        | PeerRequest::Push { group, .. }
        | PeerRequest::Ask { group, .. }
        | PeerRequest::Work { group, .. }
        | PeerRequest::WorkNext { group, .. }
        | PeerRequest::WorkCancel { group, .. }
        | PeerRequest::AuditSync { group, .. }
        | PeerRequest::Training { group, .. }
        | PeerRequest::Invites { group, .. }
        | PeerRequest::GetBlobChunk { group, .. }
        | PeerRequest::HeadDigest { group, .. } => group,
    };
    match roster {
        Some(state) if state.group != *group => Err(Refusal::WrongGroup),
        Some(state) if state.admits(from) => Ok(()),
        Some(_) => Err(Refusal::NotAMember),
        None => Err(Refusal::WrongGroup),
    }
}

/// Where to reach a computer: its key plus hints. Hints are optional; with relays and
/// address lookup the key alone is enough once a computer is online.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerAddress {
    pub device: DeviceId,
    pub relay: Option<String>,
    pub addrs: Vec<String>,
}

/// How far this computer's group connection reaches right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reachability {
    /// Still finding its way onto the internet after starting.
    #[default]
    Connecting,
    /// Computers in the group can find this one from anywhere on the internet.
    Anywhere,
    /// Started for the same network only: no relays and no lookups.
    SameNetworkOnly,
    /// Meant to reach the internet, but it cannot right now.
    Offline,
}

impl Reachability {
    /// A short heading for the Groups page.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Connecting => "Getting connected…",
            Self::Anywhere => "Works anywhere with internet",
            Self::SameNetworkOnly => "Same network only",
            Self::Offline => "No internet right now",
        }
    }

    /// One plain sentence: what this means for the person.
    pub const fn detail(self) -> &'static str {
        match self {
            Self::Connecting => {
                "Sovra is finding its way onto the internet. This takes a few seconds."
            }
            Self::Anywhere => {
                "People in your group can be at home, at work or in another country. Their computers find this one over the internet."
            }
            Self::SameNetworkOnly => {
                "This computer was started in same-network mode, so it only reaches computers on the same Wi-Fi or office network."
            }
            Self::Offline => {
                "Sovra keeps trying on its own. Anything you share is saved here and sent as soon as the internet is back."
            }
        }
    }
}

/// How messages travel between this computer and another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Straight between the two computers.
    Direct,
    /// Passed along, still locked, by a relay because no straight way was found.
    Relayed,
}

impl Route {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Direct => "direct connection",
            Self::Relayed => "connected through a relay (still private, a little slower)",
        }
    }
}

/// Why a request could not be delivered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("couldn't reach that computer: {0}")]
    Unreachable(String),
    #[error("the other computer answered something unexpected: {0}")]
    Protocol(String),
    #[error("the transport has shut down")]
    Closed,
}

/// Serves requests from other computers. Implemented by the runtime.
#[async_trait::async_trait]
pub trait PeerHandler: Send + Sync {
    async fn handle(&self, from: DeviceId, request: PeerRequest) -> PeerResponse;
    /// Whether `from` is a computer this one already knows (in one of its
    /// groups). The transport holds far less for a computer that is not: the
    /// only thing a stranger may send is a small request to join. The default
    /// knows everyone, which keeps the full allowance.
    async fn knows(&self, _from: DeviceId) -> bool {
        true
    }
}

/// Receives broadcasts on a topic. Broadcasts carry no trusted sender: handlers
/// accept only self-verifying, signed content. Implemented by the runtime.
#[async_trait::async_trait]
pub trait GossipHandler: Send + Sync {
    async fn received(&self, message: Vec<u8>);
}

/// The network as the runtime sees it. Implemented by the mesh adapter, which owns
/// this computer's device key and never lets it out.
#[async_trait::async_trait]
pub trait GroupTransport: Send + Sync {
    /// Joins (or refreshes) broadcast `topic` with these `peers`; messages go to
    /// `handler` on tasks from `spawn`. Transports without broadcast keep the default,
    /// which does nothing: the audit history still syncs computer to computer.
    async fn gossip_join(
        &self,
        _topic: [u8; 32],
        _peers: Vec<PeerAddress>,
        _handler: Arc<dyn GossipHandler>,
        _spawn: Spawn,
    ) {
    }
    /// Broadcasts `message` on `topic`, if joined. Best effort.
    async fn gossip_send(&self, _topic: [u8; 32], _message: Vec<u8>) {}
    fn this_device(&self) -> DeviceId;
    fn sign(&self, message: &[u8]) -> Signature;
    fn verifier(&self) -> Arc<dyn SignatureVerifier + Send + Sync>;
    /// Lane encryption with this computer's device key (see `group::lane_keys`).
    fn cipher(&self) -> Arc<dyn super::lane_keys::GroupCipher>;
    /// Whether discovery could start. A network can still drop announcements.
    fn supports_nearby_pairing(&self) -> bool {
        true
    }
    /// Same room: tell computers on this network a code with this `hint` is showing
    /// here (`None` stops). See `group::code_hint`.
    fn set_pairing_open(&self, hint: Option<u8>);
    /// Same room: computers on this network showing a code with `hint`, heard
    /// within `listen_ms`.
    async fn nearby_pairing(&self, hint: u8, listen_ms: u64) -> Vec<PeerAddress>;
    /// How others can reach this computer right now (for join links).
    fn address(&self) -> PeerAddress;
    /// How far this computer reaches right now. Transports with nothing to wait
    /// for (tests) are always reachable.
    fn reachability(&self) -> Reachability {
        Reachability::Anywhere
    }
    /// Waits, for at most `wait_ms`, until [`Self::address`] is one a computer
    /// far away can use, so a link made straight after starting still works.
    async fn wait_until_reachable(&self, _wait_ms: u64) {}
    /// How messages to `device` travel right now, when a connection to it is open.
    fn route_to(&self, _device: &DeviceId) -> Option<Route> {
        None
    }
    /// Moves this computer onto `relay` (checked by `group::check_relay`), or back
    /// to the standard relays with `None`, without restarting. Fails, in words for
    /// the log, when that can only happen on the next start. Transports without
    /// relays (tests) have nothing to move.
    async fn use_relay(&self, _relay: Option<String>) -> Result<(), String> {
        Ok(())
    }
    /// Gives the transport somewhere to do heavy computing off the async threads
    /// (see [`RunBlocking`]). Optional: without it, or for a transport with
    /// nothing heavy to do, the work is done where it arises.
    fn offload_with(&self, _run: RunBlocking) {}
    /// Accepts connections and hands each request to `handler`, until [`Self::close`].
    /// Each connection runs on `spawn`.
    async fn serve(&self, handler: Arc<dyn PeerHandler>, spawn: Spawn);
    async fn request(
        &self,
        to: &PeerAddress,
        request: PeerRequest,
    ) -> Result<PeerResponse, TransportError>;
    async fn close(&self);
}

/// Everything this computer keeps about its group.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GroupRecord {
    /// This computer's person, once it has founded or joined a group.
    pub person: Option<PersonId>,
    pub person_name: String,
    pub computer_name: String,
    pub group: Option<GroupId>,
    pub membership: Vec<MembershipOp>,
    pub knowledge: Vec<KnowledgeOp>,
    /// Last known way to reach each computer, learned from links and sync.
    pub addresses: Vec<PeerAddress>,
    /// When the Groups page last showed this group, so a computer in several
    /// groups opens on the one its person looked at last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_at: Option<crate::Timestamp>,
    /// Invites this computer made that have not expired, so a link sent to
    /// someone far away still works after this computer restarts. The file is
    /// owner-only; a cancelled or expired invite is removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invites: Vec<super::pairing::SavedInvite>,
    /// Whether this computer answers and asks the group's memories (both off at first).
    #[serde(default)]
    pub federated: super::federated::FederatedSettings,
    /// Recent federated recall questions other computers asked this one, kept
    /// up to `MAX_ASK_LOG` so the owner's audit log survives restarts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<super::federated::AskRecord>,
    /// Whether this computer helps with, and hands off, chat work (both off at first).
    #[serde(default)]
    pub work: super::work::WorkSettings,
    /// Left over from the first training release, where it meant "serve the run I
    /// started" and was cleared on every launch. Nothing reads it now: serving a
    /// run needs an explicit start with the group in this app session, which is
    /// never saved. Kept so older records still load; see `help_train`.
    #[serde(default)]
    pub training_help: bool,
    /// "Help the group train": whether this computer may, on its own, help a run
    /// that someone in the group started with the group. Off until the owner turns
    /// it on, and it stays as set across restarts. It only ever lends processor
    /// time: this computer's own text and files are never sent. Answering and
    /// chat help do not imply it. A separate field from `training_help` so a
    /// value saved by the first release is never read as this permission.
    #[serde(default)]
    pub help_train: bool,
    /// This computer's signed audit history (`crate::swarm::audit`). Re-checked
    /// entry by entry on every start; never trusted as saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audit: Vec<crate::swarm::ledger::LedgerEntry>,
    /// Checked copies of the other computers' audit histories, re-checked on start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peer_audit: Vec<crate::swarm::ledger::LedgerEntry>,
    /// Other computers' signed word for this computer's history, re-checked on start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audit_witnesses: Vec<crate::swarm::audit::WitnessMark>,
    /// Computers caught rewriting their audit history from a signed checkpoint
    /// alone, which leaves no entry behind as proof. Saved so the warning is
    /// still shown after a restart.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub audit_forked: BTreeSet<DeviceId>,
    /// The keys to the group's shared items that this computer holds, each
    /// sealed to this computer's own device key, by key id. Kept so a restart
    /// does not depend on opening the copies in the history again.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub lane_keys: BTreeMap<OpHash, Bytes>,
}

/// Why the group record could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GroupStoreError {
    #[error("couldn't read saved group details: {0}")]
    Read(String),
    #[error("couldn't save group details: {0}")]
    Write(String),
}

/// Durable storage for [`GroupRecord`]. Implemented by an adapter.
#[async_trait::async_trait]
pub trait GroupStore: Send + Sync {
    async fn load(&self) -> Result<GroupRecord, GroupStoreError>;
    async fn save(&self, record: &GroupRecord) -> Result<(), GroupStoreError>;
    /// Forgets the record for good, when this computer has left its group and
    /// the place is not needed again. Stores that cannot remove keep an empty one.
    async fn remove(&self) -> Result<(), GroupStoreError> {
        self.save(&GroupRecord::default()).await
    }
}

/// Where the records of further groups live: a computer can be in several
/// groups, each with its own [`GroupStore`]. Implemented by an adapter.
#[async_trait::async_trait]
pub trait GroupStores: Send + Sync {
    /// The stores saved earlier, besides the first one the runtime was given.
    async fn existing(&self) -> Vec<Arc<dyn GroupStore>>;
    /// A new, empty place for one more group; `None` when none can be made.
    fn fresh(&self) -> Option<Arc<dyn GroupStore>>;
}
