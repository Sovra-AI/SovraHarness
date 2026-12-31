//! Typed phone mutations and pure JSON builders for Sovra Groups.
//!
//! Pure formatting and validation only; the runtime owns IO, keys and syncing.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Timestamp;
use crate::group::{
    DeviceId, FeedFilter, GroupFeedKind, GroupId, GroupsView, MAX_ASK_CHARS, MAX_JOIN_LINK_CHARS,
    MAX_NAME_CHARS, MAX_SHARED_FILE_BYTES, MAX_SHARED_FILE_CAPTION_CHARS,
    MAX_SHARED_FILE_NAME_CHARS, MAX_SHARED_MIME_CHARS, OpHash, PersonId, Role, Space, check_share,
    normalise_code, valid_name,
};
use crate::swarm::department::DepartmentId;

use super::WireError;

/// Maximum base64 payload bytes allowed in one [`PhoneGroupAction::UploadFileChunk`].
pub const MAX_UPLOAD_CHUNK_BASE64_BYTES: usize = 256 * 1024;
const MAX_UPLOAD_ID_BYTES: usize = 128;
const MAX_CHAT_OR_MESSAGE_ID_BYTES: usize = 128;
const MAX_DETAIL_TARGETS: usize = 32;
const MAX_CIRCLE_MEMBERS: usize = 256;

/// One validated group mutation sent by a paired phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneGroupAction {
    Create {
        name: String,
        your_name: String,
        computer_name: String,
    },
    JoinLink {
        link: String,
        computer_name: String,
    },
    JoinCode {
        code: String,
        computer_name: String,
    },
    ConfirmSas {
        matches: bool,
    },
    CreateInvite {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default)]
        short_code: bool,
    },
    CancelInvite {
        group: String,
        invite_id: String,
    },
    ShareNote {
        group: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        about: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        department: Option<String>,
    },
    ShareChatMessage {
        group: String,
        chat: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        department: Option<String>,
    },
    UploadFileChunk {
        group: String,
        upload_id: String,
        file_name: String,
        mime_type: String,
        total_bytes: u64,
        chunk_index: u32,
        data_base64: String,
        #[serde(default)]
        final_chunk: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        caption: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        department: Option<String>,
    },
    Correct {
        group: String,
        details: Vec<String>,
        text: String,
    },
    Agree {
        group: String,
        detail: String,
    },
    Withdraw {
        group: String,
        detail: String,
    },
    Erase {
        group: String,
        detail: String,
    },
    SaveItemLocally {
        group: String,
        op: String,
    },
    ChangeRole {
        group: String,
        person: String,
        role: String,
    },
    SetCircle {
        group: String,
        slug: String,
        name: String,
        members: Vec<String>,
    },
    RemoveMember {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        person: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
    },
    SetAiToggles {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answer_questions: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ask_group: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lend_ai: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        borrow_ai: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        help_train: Option<bool>,
    },
    AskGroup {
        group: String,
        question: String,
    },
    MarkSeen {
        group: String,
    },
}

fn is_hex32(text: &str) -> bool {
    OpHash::from_hex(text).is_ok()
}

fn is_valid_id(text: &str, max_bytes: usize) -> bool {
    !text.is_empty() && text.len() <= max_bytes && !text.chars().any(char::is_control)
}

fn is_clean_name(text: &str) -> bool {
    valid_name(text) && !text.chars().any(char::is_control)
}

fn is_valid_role(text: &str) -> bool {
    matches!(text, "admin" | "member" | "viewer" | "contributor")
}

fn is_valid_file_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_SHARED_FILE_NAME_CHARS
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('\0')
        && !name.chars().any(char::is_control)
}

fn is_valid_base64(text: &str) -> bool {
    if text.len() > MAX_UPLOAD_CHUNK_BASE64_BYTES || !text.len().is_multiple_of(4) {
        return false;
    }
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

pub(super) fn parse_filter(filter: Option<&str>) -> Option<FeedFilter> {
    match filter {
        None | Some("all") => Some(FeedFilter::All),
        Some("notes") => Some(FeedFilter::Notes),
        Some("files" | "files_and_docs") => Some(FeedFilter::FilesAndDocs),
        Some("projects") => Some(FeedFilter::Projects),
        Some("helpers" | "helpers_and_skills") => Some(FeedFilter::HelpersAndSkills),
        Some(_) => None,
    }
}

fn validate_audience(with: Option<&String>, department: Option<&String>) -> Result<(), WireError> {
    if with.is_some() && department.is_some() {
        return Err(WireError);
    }
    if with.is_some_and(|p| PersonId::from_hex(p).is_err()) {
        return Err(WireError);
    }
    if department.is_some_and(|d| OpHash::from_hex(d).is_err()) {
        return Err(WireError);
    }
    Ok(())
}

impl PhoneGroupAction {
    pub fn validate(&self) -> Result<(), WireError> {
        match self {
            Self::Create {
                name,
                your_name,
                computer_name,
            } => {
                if !is_clean_name(name)
                    || !is_clean_name(your_name)
                    || !is_clean_name(computer_name)
                {
                    return Err(WireError);
                }
            }
            Self::JoinLink {
                link,
                computer_name,
            } => {
                if link.trim().is_empty()
                    || link.len() > MAX_JOIN_LINK_CHARS
                    || link.chars().any(char::is_control)
                    || !is_clean_name(computer_name)
                {
                    return Err(WireError);
                }
            }
            Self::JoinCode {
                code,
                computer_name,
            } => {
                if normalise_code(code).is_none() || !is_clean_name(computer_name) {
                    return Err(WireError);
                }
            }
            Self::ConfirmSas { .. } => {}
            Self::CreateInvite {
                group,
                kind,
                name,
                role,
                ..
            } => {
                if group
                    .as_deref()
                    .is_some_and(|g| GroupId::from_hex(g).is_err())
                {
                    return Err(WireError);
                }
                match kind.as_str() {
                    "own_device" => {}
                    "person" => {
                        if name.as_deref().is_none_or(|n| !is_clean_name(n))
                            || role.as_deref().is_none_or(|r| !is_valid_role(r))
                        {
                            return Err(WireError);
                        }
                    }
                    _ => return Err(WireError),
                }
            }
            Self::CancelInvite { group, invite_id } => {
                if GroupId::from_hex(group).is_err() || !is_hex32(invite_id) {
                    return Err(WireError);
                }
            }
            Self::ShareNote {
                group,
                text,
                about,
                with,
                department,
            } => {
                if GroupId::from_hex(group).is_err()
                    || check_share(text, about).is_err()
                    || about
                        .iter()
                        .any(|topic| topic.chars().count() > MAX_NAME_CHARS)
                {
                    return Err(WireError);
                }
                validate_audience(with.as_ref(), department.as_ref())?;
            }
            Self::ShareChatMessage {
                group,
                chat,
                message,
                with,
                department,
            } => {
                if GroupId::from_hex(group).is_err()
                    || !is_valid_id(chat, MAX_CHAT_OR_MESSAGE_ID_BYTES)
                    || !is_valid_id(message, MAX_CHAT_OR_MESSAGE_ID_BYTES)
                {
                    return Err(WireError);
                }
                validate_audience(with.as_ref(), department.as_ref())?;
            }
            Self::UploadFileChunk {
                group,
                upload_id,
                file_name,
                mime_type,
                total_bytes,
                data_base64,
                caption,
                with,
                department,
                ..
            } => {
                if GroupId::from_hex(group).is_err()
                    || !is_valid_id(upload_id, MAX_UPLOAD_ID_BYTES)
                    || !is_valid_file_name(file_name)
                    || mime_type.chars().count() > MAX_SHARED_MIME_CHARS
                    || mime_type.chars().any(char::is_control)
                    || *total_bytes > MAX_SHARED_FILE_BYTES
                    || !is_valid_base64(data_base64)
                    || caption.chars().count() > MAX_SHARED_FILE_CAPTION_CHARS
                {
                    return Err(WireError);
                }
                validate_audience(with.as_ref(), department.as_ref())?;
            }
            Self::Correct {
                group,
                details,
                text,
            } => {
                if GroupId::from_hex(group).is_err()
                    || details.is_empty()
                    || details.len() > MAX_DETAIL_TARGETS
                    || details.iter().any(|d| !is_hex32(d))
                    || check_share(text, &[]).is_err()
                {
                    return Err(WireError);
                }
            }
            Self::Agree { group, detail }
            | Self::Withdraw { group, detail }
            | Self::Erase { group, detail } => {
                if GroupId::from_hex(group).is_err() || !is_hex32(detail) {
                    return Err(WireError);
                }
            }
            Self::SaveItemLocally { group, op } => {
                if GroupId::from_hex(group).is_err() || !is_hex32(op) {
                    return Err(WireError);
                }
            }
            Self::ChangeRole {
                group,
                person,
                role,
            } => {
                if GroupId::from_hex(group).is_err()
                    || PersonId::from_hex(person).is_err()
                    || !is_valid_role(role)
                {
                    return Err(WireError);
                }
            }
            Self::SetCircle {
                group,
                slug,
                name,
                members,
            } => {
                if GroupId::from_hex(group).is_err()
                    || DepartmentId::new(slug).is_err()
                    || !is_clean_name(name)
                    || members.len() > MAX_CIRCLE_MEMBERS
                    || members.iter().any(|m| PersonId::from_hex(m).is_err())
                {
                    return Err(WireError);
                }
            }
            Self::RemoveMember {
                group,
                person,
                device,
            } => {
                if GroupId::from_hex(group).is_err() || (person.is_some() == device.is_some()) {
                    return Err(WireError);
                }
                if person
                    .as_deref()
                    .is_some_and(|p| PersonId::from_hex(p).is_err())
                    || device
                        .as_deref()
                        .is_some_and(|d| DeviceId::from_hex(d).is_err())
                {
                    return Err(WireError);
                }
            }
            Self::SetAiToggles { group, .. } | Self::MarkSeen { group } => {
                if GroupId::from_hex(group).is_err() {
                    return Err(WireError);
                }
            }
            Self::AskGroup { group, question } => {
                if GroupId::from_hex(group).is_err()
                    || question.trim().is_empty()
                    || question.chars().count() > MAX_ASK_CHARS
                    || question.chars().any(char::is_control)
                {
                    return Err(WireError);
                }
            }
        }
        Ok(())
    }
}

fn role_str(role: Role) -> &'static str {
    match role {
        Role::Admin => "admin",
        Role::Member => "member",
        Role::Viewer => "viewer",
        Role::Contributor => "contributor",
    }
}

fn feed_kind_str(kind: GroupFeedKind) -> &'static str {
    match kind {
        GroupFeedKind::Note => "note",
        GroupFeedKind::File => "file",
        GroupFeedKind::Artifact => "artifact",
        GroupFeedKind::Project => "project",
        GroupFeedKind::Helper => "helper",
        GroupFeedKind::Skill => "skill",
        GroupFeedKind::Schedule => "schedule",
        GroupFeedKind::Model => "model",
    }
}

fn space_json(view: &GroupsView, space: &Space) -> Value {
    match space {
        Space::Group => json!({ "kind": "group" }),
        Space::Pair { people } => json!({
            "kind": "pair",
            "people": [people[0].to_hex(), people[1].to_hex()],
            "label": view.space_label(space),
        }),
        Space::Department { id } => json!({
            "kind": "department",
            "id": id.to_hex(),
            "label": view.space_label(space),
        }),
    }
}

/// Overview JSON for every group this computer belongs to, plus reachability.
pub fn groups_overview(view: &GroupsView, now: Timestamp) -> Value {
    let groups: Vec<Value> = view
        .memberships
        .iter()
        .map(|summary| {
            let circles: Vec<Value> = summary
                .circles
                .iter()
                .map(|(id, name)| json!({ "id": id.to_hex(), "name": name }))
                .collect();
            let others: Vec<Value> = summary
                .others
                .iter()
                .map(|(id, name)| json!({ "person": id.to_hex(), "name": name }))
                .collect();
            json!({
                "group": summary.group.to_hex(),
                "name": summary.name,
                "people": summary.people,
                "you": summary.you,
                "role": role_str(summary.role),
                "can_share": summary.can_share,
                "shown": summary.shown,
                "new": summary.new,
                "online_peers": summary.online_peers,
                "total_peers": summary.total_peers,
                "circles": circles,
                "others": others,
            })
        })
        .collect();
    let reach = match view.network.reach {
        crate::group::Reachability::Connecting => "connecting",
        crate::group::Reachability::Anywhere => "anywhere",
        crate::group::Reachability::SameNetworkOnly => "same_network_only",
        crate::group::Reachability::Offline => "offline",
    };
    json!({
        "groups": groups,
        "reachability": reach,
        "reachability_title": view.network.reach.title(),
        "checked_label": view.network.checked_label(now),
        "unavailable": view.unavailable.as_ref().map(crate::group::GroupProblem::message),
    })
}

/// Detailed JSON for the active group in `view`: unified feed page, people,
/// circles, pending invites, AI toggles, and audit summary.
pub fn group_detail(
    view: &GroupsView,
    filter: Option<&str>,
    limit: Option<usize>,
    before: Option<usize>,
    now: Timestamp,
) -> Value {
    let parsed_filter = parse_filter(filter).unwrap_or(FeedFilter::All);
    let all_items = view.unified_feed(parsed_filter, "");
    let total = all_items.len();
    let end = before.unwrap_or(total).min(total);
    let page_size = limit
        .unwrap_or(super::data::DEFAULT_PAGE)
        .clamp(1, super::data::MAX_PAGE);
    let start = end.saturating_sub(page_size);
    let items: Vec<Value> = all_items[start..end]
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "op": item.op.map(|h| h.to_hex()),
                "kind": feed_kind_str(item.kind),
                "title": item.title,
                "preview": item.preview,
                "shared_by": item.shared_by,
                "shared_at_ms": item.shared_at.0,
                "space": space_json(view, &item.space),
                "disputed": item.disputed,
                "agreed_count": item.agreed_count,
                "from_former_member": item.from_former_member,
                "file_progress": item.file_progress,
            })
        })
        .collect();
    let people: Vec<Value> = view
        .rows()
        .into_iter()
        .map(|person| {
            let computers: Vec<Value> = person
                .computers
                .iter()
                .map(|c| {
                    json!({
                        "device": c.device.to_hex(),
                        "name": c.name,
                        "fingerprint": c.fingerprint,
                        "is_this_computer": c.is_this_computer,
                        "online": c.is_online(now),
                        "last_seen_ms": c.last_seen.map(|t| t.0),
                    })
                })
                .collect();
            json!({
                "person": person.person.to_hex(),
                "name": person.name,
                "role": role_str(person.role),
                "computers": computers,
            })
        })
        .collect();
    let circles: Vec<Value> = view
        .group
        .iter()
        .flat_map(|g| g.departments.iter())
        .map(|(id, dept)| {
            json!({
                "id": id.to_hex(),
                "slug": dept.slug.as_str(),
                "name": dept.name,
                "members": dept.members.iter().map(PersonId::to_hex).collect::<Vec<_>>(),
            })
        })
        .collect();
    let pending_invites: Vec<Value> = view
        .pending_invites
        .iter()
        .map(|invite| {
            json!({
                "id": OpHash(invite.id.0).to_hex(),
                "who": invite.who(),
                "expires_at_ms": invite.expires_at.0,
            })
        })
        .collect();
    let group_id = view.group.as_ref().map(|g| g.group.to_hex());
    let group_name = view.group.as_ref().map_or("", |g| g.name.as_str());
    let my_role = view.my_role().map(role_str);
    json!({
        "group": group_id,
        "name": group_name,
        "my_role": my_role,
        "can_manage": view.can_manage(),
        "can_share": view.can_add(),
        "filter": filter.unwrap_or("all"),
        "items": items,
        "total": total,
        "before": (start > 0).then_some(start),
        "people": people,
        "circles": circles,
        "pending_invites": pending_invites,
        "ai": {
            "answer_questions": view.federated.answer,
            "ask_group": view.federated.ask,
            "lend_ai": view.work.help_others,
            "borrow_ai": view.work.use_group,
            "help_train": view.training_help,
        },
        "audit": {
            "records": view.audit.records,
            "checked": view.audit.checked,
            "fingerprint": view.audit.fingerprint,
            "headline": view.audit.headline(),
        },
    })
}

/// Result envelope for [`super::DataQuery::GroupMutate`].
pub fn group_mutate_result(
    ok: bool,
    group: Option<&GroupId>,
    message: &str,
    id: Option<&str>,
) -> Value {
    json!({
        "ok": ok,
        "group": group.map(GroupId::to_hex),
        "message": message,
        "id": id,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::group::{
        ContentHash, DetailStatus, GroupEvent, GroupNetwork, GroupSummary, MembershipBody,
        MembershipOp, Reachability, SharedDetail, SharedFile, SharedFileManifest, Signature,
        SignatureVerifier, UnsignedOp,
    };
    use crate::remote_control::{DataQuery, RemoteOperation, RemoteRequest};
    use crate::swarm::audit::AuditSummary;

    struct AcceptAll;
    impl SignatureVerifier for AcceptAll {
        fn verify(&self, _: &DeviceId, _: &[u8], _: &Signature) -> bool {
            true
        }
    }

    fn fixture_view() -> (GroupId, GroupsView) {
        let mum = PersonId([0x11; 32]);
        let dad = PersonId([0x22; 32]);
        let mum_dev = DeviceId([0xd1; 32]);
        let dad_dev = DeviceId([0xd2; 32]);
        let dept_id = OpHash([0xcc; 32]);
        let nonce = [0x01; 16];
        let real_group = GroupId::derive(&mum_dev, &nonce);
        let ops = [
            UnsignedOp {
                group: real_group,
                author: mum_dev,
                seq: 1,
                prev: None,
                deps: Vec::new(),
                at: Timestamp(1_765_399_900_000),
                body: MembershipBody::Genesis {
                    name: "Family".into(),
                    nonce,
                    founder: mum,
                    founder_name: "Mum".into(),
                    device_name: "Mum's laptop".into(),
                },
            }
            .sign(Signature([0; 64])),
            UnsignedOp {
                group: real_group,
                author: mum_dev,
                seq: 2,
                prev: None,
                deps: Vec::new(),
                at: Timestamp(1_765_399_901_000),
                body: MembershipBody::AddPerson {
                    person: dad,
                    name: "Dad".into(),
                    role: Role::Member,
                    invite: None,
                },
            }
            .sign(Signature([0; 64])),
        ];
        // Build properly chained ops for the fixture group.
        let mut chain: Vec<MembershipOp> = Vec::new();
        let g = ops[0].clone();
        let h1 = g.hash();
        chain.push(g);
        let add_dad = UnsignedOp {
            group: real_group,
            author: mum_dev,
            seq: 2,
            prev: Some(h1),
            deps: Vec::new(),
            at: Timestamp(1_765_399_901_000),
            body: MembershipBody::AddPerson {
                person: dad,
                name: "Dad".into(),
                role: Role::Member,
                invite: None,
            },
        }
        .sign(Signature([0; 64]));
        let h2 = add_dad.hash();
        chain.push(add_dad);
        let add_dad_dev = UnsignedOp {
            group: real_group,
            author: mum_dev,
            seq: 3,
            prev: Some(h2),
            deps: Vec::new(),
            at: Timestamp(1_765_399_902_000),
            body: MembershipBody::AddDevice {
                person: dad,
                device: dad_dev,
                name: "Dad's PC".into(),
                invite: None,
            },
        }
        .sign(Signature([0; 64]));
        chain.push(add_dad_dev);
        let mut state = crate::group::fold(real_group, &chain, &AcceptAll);
        let display_group = GroupId([0xaa; 32]);
        state.group = display_group;

        let mut view = GroupsView::default();
        view.apply(GroupEvent::Loaded {
            this_computer: mum_dev,
            group: Some(state),
        });
        view.apply(GroupEvent::Presence(BTreeMap::from([(
            dad_dev,
            Timestamp(1_765_399_990_000),
        )])));
        view.apply(GroupEvent::Network(GroupNetwork {
            reach: Reachability::Anywhere,
            routes: BTreeMap::new(),
            checked_at: Some(Timestamp(1_765_400_000_000)),
            checking: false,
        }));
        view.apply(GroupEvent::Memberships(vec![GroupSummary {
            group: display_group,
            name: "Family".into(),
            people: 2,
            you: "Mum".into(),
            shown: true,
            new: 1,
            role: Role::Admin,
            can_share: true,
            can_borrow_ai: false,
            online_peers: 1,
            total_peers: 1,
            circles: vec![(dept_id, "Household".into())],
            others: vec![(dad, "Dad".into())],
        }]));
        view.apply(GroupEvent::Knowledge(vec![SharedDetail {
            id: OpHash([0xee; 32]),
            text: "The boiler service is on 12 March.".into(),
            about: Vec::new(),
            author: dad_dev,
            person: Some(dad),
            shared_by: "Dad".into(),
            computer: "Dad's PC".into(),
            shared_at: Timestamp(1_765_399_950_000),
            valid_at: None,
            replaces: Vec::new(),
            status: DetailStatus::Current,
            agreed_by: BTreeSet::from([mum]),
            from_former_member: false,
            space: Space::Group,
        }]));
        let file_id = OpHash([0xff; 32]);
        view.apply(GroupEvent::Files(vec![SharedFile {
            id: file_id,
            manifest: SharedFileManifest {
                file_name: "boiler-receipt.pdf".into(),
                mime_type: "application/pdf".into(),
                total_bytes: 1024,
                root_hash: ContentHash([0x12; 32]),
                chunks: vec![ContentHash([0x13; 32])],
                preview_blob: None,
            },
            caption: "Paid invoice".into(),
            author: mum_dev,
            person: Some(mum),
            shared_by: "Mum".into(),
            computer: "Mum's laptop".into(),
            shared_at: Timestamp(1_765_399_980_000),
            replaces: Vec::new(),
            status: DetailStatus::Current,
            from_former_member: false,
            origin: String::new(),
            space: Space::Group,
        }]));
        view.apply(GroupEvent::FileProgress {
            id: file_id,
            percent: 100,
        });
        view.apply(GroupEvent::Federated {
            settings: crate::group::FederatedSettings {
                answer: true,
                ask: false,
                ..crate::group::FederatedSettings::default()
            },
            recent: Vec::new(),
        });
        view.apply(GroupEvent::Audit(AuditSummary {
            records: 2,
            checked: true,
            fingerprint: "abcd1234".into(),
            ..AuditSummary::default()
        }));
        (display_group, view)
    }

    #[test]
    fn group_fixtures_round_trip_and_match_builders() {
        let now = Timestamp(1_765_400_000_000);
        let (group, view) = fixture_view();

        let overview_doc: Value =
            serde_json::from_str(include_str!("fixtures/groups-overview.json")).unwrap();
        let req: RemoteRequest = serde_json::from_value(overview_doc["request"].clone()).unwrap();
        let RemoteOperation::Data { query, .. } = req.operation else {
            panic!("expected data op");
        };
        assert_eq!(query, DataQuery::GroupsOverview {});
        assert!(query.validate().is_ok());
        assert_eq!(groups_overview(&view, now), overview_doc["response"]);

        let detail_doc: Value =
            serde_json::from_str(include_str!("fixtures/group-detail.json")).unwrap();
        let req: RemoteRequest = serde_json::from_value(detail_doc["request"].clone()).unwrap();
        let RemoteOperation::Data { query, .. } = req.operation else {
            panic!("expected data op");
        };
        assert!(query.validate().is_ok());
        assert_eq!(
            group_detail(&view, Some("all"), Some(20), None, now),
            detail_doc["response"]
        );

        let mutate_doc: Value =
            serde_json::from_str(include_str!("fixtures/group-mutate.json")).unwrap();
        let req: RemoteRequest = serde_json::from_value(mutate_doc["request"].clone()).unwrap();
        let RemoteOperation::Data { query, .. } = req.operation else {
            panic!("expected data op");
        };
        assert!(query.validate().is_ok());
        assert_eq!(
            group_mutate_result(
                true,
                Some(&group),
                "Shared with Family.",
                Some(&OpHash([0xee; 32]).to_hex()),
            ),
            mutate_doc["response"]
        );
    }

    #[test]
    fn phone_group_actions_reject_unsafe_or_malformed_inputs() {
        let g = GroupId([0xaa; 32]).to_hex();
        let p = PersonId([0x11; 32]).to_hex();
        let d = DeviceId([0xd1; 32]).to_hex();
        let bad_cases = [
            DataQuery::GroupDetail {
                group: "not-hex".into(),
                filter: None,
                limit: None,
                before: None,
            },
            DataQuery::GroupDetail {
                group: g.clone(),
                filter: Some("bogus".into()),
                limit: None,
                before: None,
            },
            DataQuery::GroupFileChunk {
                group: g.clone(),
                op: "short".into(),
                offset: 0,
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::UploadFileChunk {
                    group: g.clone(),
                    upload_id: "u1".into(),
                    file_name: "../secret.txt".into(),
                    mime_type: "text/plain".into(),
                    total_bytes: 10,
                    chunk_index: 0,
                    data_base64: "AAAA".into(),
                    final_chunk: true,
                    caption: String::new(),
                    with: None,
                    department: None,
                },
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::UploadFileChunk {
                    group: g.clone(),
                    upload_id: "u1".into(),
                    file_name: "ok.bin".into(),
                    mime_type: "application/octet-stream".into(),
                    total_bytes: MAX_SHARED_FILE_BYTES + 1,
                    chunk_index: 0,
                    data_base64: "AAAA".into(),
                    final_chunk: true,
                    caption: String::new(),
                    with: None,
                    department: None,
                },
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::UploadFileChunk {
                    group: g.clone(),
                    upload_id: "u1".into(),
                    file_name: "ok.bin".into(),
                    mime_type: "application/octet-stream".into(),
                    total_bytes: 1024,
                    chunk_index: 0,
                    data_base64: "A".repeat(MAX_UPLOAD_CHUNK_BASE64_BYTES + 4),
                    final_chunk: false,
                    caption: String::new(),
                    with: None,
                    department: None,
                },
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::RemoveMember {
                    group: g.clone(),
                    person: Some(p.clone()),
                    device: Some(d.clone()),
                },
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::RemoveMember {
                    group: g.clone(),
                    person: None,
                    device: None,
                },
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::Create {
                    name: "Bad\nName".into(),
                    your_name: "Mum".into(),
                    computer_name: "Laptop".into(),
                },
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::ShareNote {
                    group: g.clone(),
                    text: "Hi".into(),
                    about: Vec::new(),
                    with: Some(p),
                    department: Some(d),
                },
            },
            DataQuery::GroupMutate {
                action: PhoneGroupAction::AskGroup {
                    group: g,
                    question: "   ".into(),
                },
            },
        ];
        for case in bad_cases {
            assert!(case.validate().is_err(), "expected invalid: {case:?}");
        }
    }
}
