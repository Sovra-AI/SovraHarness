//! Groups: people and their computers sharing helpers, memory and work.
//!
//! This module is the pure group domain (`docs/groups.md`):
//! identities, the signed membership log and the fold that turns it into a roster,
//! the pairing steps, and the code both screens show. It never touches the network,
//! a clock or a crypto library — the `sovra-mesh` adapter does, and reports here.
//!
//! "Group" is the user-facing word; "team" stays the AI helpers.

mod dag;
mod federated;
mod fold;
mod guide;
mod keys;
mod knowledge;
mod lane_keys;
mod link;
mod membership;
mod pairing;
mod relay;
mod sas;
mod session;
mod shared_artifact;
mod space;
mod template;
mod wire;
mod work;

pub use federated::{
    ASKS_PER_MINUTE, AskLimiter, AskRecord, FederatedItem, FederatedSettings, GroupAnswer,
    MAX_ASK_CHARS, MAX_ASK_LOG, MAX_FEDERATED_ITEMS, MAX_FEDERATED_STATEMENT_CHARS, check_ask,
    federated_items, log_ask,
};
pub use fold::{
    DeviceEntry, GroupDepartment, GroupState, MAX_NAME_CHARS, Member, Rejection, fold, valid_name,
};
pub use guide::{
    BENEFITS, Benefit, FirstStep, GroupPage, HOW_IT_WORKS, PRIVACY_PROMISE, WHAT_IS_A_GROUP,
    group_summary,
};
pub use keys::{
    ContentHash, DeviceId, GroupId, KeyParseError, OpHash, PersonId, Signature, SignatureVerifier,
};
pub use knowledge::{
    DetailStatus, KnowledgeBody, KnowledgeOp, KnowledgeRejection, KnowledgeView, LaneId,
    MAX_SHARED_DETAIL_CHARS, MAX_SHARED_TOPICS, ShareError, SharedDetail, SharedHit,
    UnsignedKnowledge, check_share, fold_knowledge, fold_knowledge_opened, fold_space,
};
pub use lane_keys::{
    Bytes, GroupCipher, LaneKey, MAX_GRANT_COPIES, MAX_KEY_GRANTS, MAX_SEALED_KEY_BYTES,
    contributor_key, current_devices, sealed_aad, usable_key,
};
pub use link::{
    FITTED_LINK_ADDRS, InvitePreview, JOIN_LINK_PREFIX, JoinLink, LinkError, MAX_JOIN_LINK_CHARS,
};
pub use membership::{MembershipBody, MembershipOp, Role, UnsignedOp};
pub use pairing::{
    INVITE_LIFETIME_MS, Invite, InviteBook, InviteHandover, InviteId, InviteKind, MAX_LINK_BACKUPS,
    PairingFailure, PairingStage, PairingStep, PendingInvite, RedeemError, Redeemed,
    SHORT_CODE_LIFETIME_MS, SavedInvite, ShortCodeWindow, backup_may_admit, code_hint,
    code_transcript, format_code, invite_proof, may_hand_over_invites, normalise_code,
    short_code_secret, time_left_label,
};
pub use relay::{GroupNetworkSettings, MAX_RELAY_CHARS, RelayProblem, check_relay, relay_summary};
pub use sas::{SAS_EMOJI, ShortAuthString, short_auth_string};
pub use session::{
    ComputerRow, FIND_NOTES_FROM, FIND_PEOPLE_FROM, GroupCommand, GroupEvent, GroupNetwork,
    GroupProblem, GroupSummary, GroupsView, JoinWaiting, NOTES_PAGE, ONLINE_WINDOW_MS, PersonRow,
    ROLE_CHOICES, correction_targets, presence_label, removal_warning, role_explained, role_label,
    role_name, share_from_chat, shareable_text, shareable_topics,
};
pub use shared_artifact::{
    ArtifactShareError, MAX_ORIGIN_CHARS, MAX_SHARED_ARTIFACT_BYTES, MAX_SHARED_LANGUAGE_CHARS,
    MAX_SHARED_TITLE_CHARS, SharedArtifact, SharingState, check_artifact, lineage_ids,
    sharing_state,
};
pub use space::{Space, department_ref, lane_map, lanes_of, space_of_lane, spaces_of};
pub use template::{
    MAX_TEMPLATE_INSTRUCTIONS_CHARS, MAX_TEMPLATE_LINE_CHARS, MAX_TEMPLATE_TOPICS, SharedTemplate,
    Template, TemplateError, check_template,
};
pub use wire::{
    GossipHandler, GroupRecord, GroupStore, GroupStoreError, GroupStores, GroupTransport,
    MAX_PEER_MESSAGE_BYTES, MAX_REPLY_KNOWLEDGE_BYTES, PEER_ALPN, PEER_ALPN_DEFLATE, PeerAddress,
    PeerHandler, PeerRequest, PeerResponse, Reachability, Refusal, Route, RunBlocking, SetDigest,
    Spawn, TransportError, admits_request, join_transcript, knowledge_digests, same_knowledge,
    take_within_budget, within_budget,
};
pub use work::{
    ChatJob, JOBS_PER_MINUTE, JobAnswer, JobBuffer, JobId, JobTurn, MAX_JOB_BYTES, MAX_JOB_TURNS,
    MAX_WORK_LOG, WorkError, WorkModel, WorkPeer, WorkProgress, WorkRecord, WorkSettings,
    WorkTicket, check_job, helper_order, log_work,
};

#[cfg(test)]
mod tests;
