//! Direct runtime API backing paired-phone `DataQuery::{GroupsOverview, GroupDetail,
//! GroupMutate, GroupFileChunk}` without depending on the desktop UI window.

use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use serde_json::{Value, json};
use sovra_core::group::{
    DeviceId, GroupId, GroupNetwork, GroupsView, InviteKind, KnowledgeBody, MAX_SHARED_FILE_BYTES,
    MembershipBody, OpHash, PersonId, Role, Space,
};
use sovra_core::remote_control::groups::{
    PhoneGroupAction, group_detail, group_mutate_result, groups_overview,
};
use sovra_core::swarm::department::DepartmentId;

use super::{GroupRuntime, Groups, Host, now};

/// Chunk size returned by `DataQuery::GroupFileChunk` (matches `DataQuery::Attachment`).
const PHONE_FILE_CHUNK_BYTES: usize = 64 * 1024;
/// Maximum in-flight phone uploads buffered per runtime.
const MAX_PENDING_UPLOADS: usize = 8;

/// Buffered chunks for one phone `UploadFileChunk` upload.
pub(super) struct PendingUpload {
    file_name: String,
    mime_type: String,
    total_bytes: u64,
    caption: String,
    space: Space,
    chunks: BTreeMap<u32, Vec<u8>>,
    received_bytes: u64,
}

fn parse_role(text: &str) -> Result<Role, String> {
    match text {
        "admin" => Ok(Role::Admin),
        "member" => Ok(Role::Member),
        "viewer" => Ok(Role::Viewer),
        "contributor" => Ok(Role::Contributor),
        _ => Err("Unknown role.".into()),
    }
}

fn resolve_space(
    roster: &sovra_core::group::GroupState,
    me: &DeviceId,
    with: Option<&str>,
    department: Option<&str>,
) -> Result<Space, String> {
    let my_person = roster
        .owner_of(me)
        .map(|member| member.person)
        .ok_or_else(|| "This computer isn't in that group.".to_owned())?;
    if let Some(dept_hex) = department {
        let id = OpHash::from_hex(dept_hex).map_err(|_| "Invalid circle id.".to_owned())?;
        let space = Space::Department { id };
        if !roster.departments.contains_key(&id) || !space.includes_now(roster, &my_person) {
            return Err("You aren't in that circle.".into());
        }
        return Ok(space);
    }
    if let Some(person_hex) = with {
        let other = PersonId::from_hex(person_hex).map_err(|_| "Invalid person id.".to_owned())?;
        if other == my_person || !roster.people.contains_key(&other) {
            return Err("That person isn't in this group.".into());
        }
        return Ok(Space::pair(my_person, other));
    }
    Ok(Space::Group)
}

async fn find_group(host: &Arc<Host>, group_hex: &str) -> Result<Arc<Groups>, String> {
    let group_id = GroupId::from_hex(group_hex).map_err(|_| "Invalid group id.".to_owned())?;
    let groups = host.state.lock().await.groups.clone();
    for entry in groups {
        if entry.group().await == Some(group_id) {
            return Ok(entry);
        }
    }
    Err("This computer isn't in that group.".into())
}

/// The group of a request that names none: the only one this computer is in. With more,
/// the one on the window's screen says nothing about which one the person meant.
fn the_only<T>(mut joined: Vec<T>) -> Result<T, String> {
    match (joined.pop(), joined.is_empty()) {
        (Some(only), true) => Ok(only),
        (Some(_), false) => {
            Err("This computer is in more than one group. Choose one first.".into())
        }
        (None, _) => Err("Create or join a group first.".into()),
    }
}

async fn build_view(host: &Host, target: Option<&Arc<Groups>>) -> GroupsView {
    let state = host.state.lock().await;
    let memberships = host.summaries(&state).await;
    drop(state);
    let mut view = GroupsView {
        memberships,
        ..GroupsView::default()
    };
    let Some(groups) = target else {
        view.network = GroupNetwork {
            reach: host.shared.transport.reachability(),
            ..GroupNetwork::default()
        };
        return view;
    };
    let inner = groups.inner.lock().await;
    let shared = Groups::shared(&inner);
    view.this_computer = Some(groups.me());
    view.group.clone_from(&inner.roster);
    view.knowledge = shared.details;
    view.artifacts = shared.artifacts;
    view.templates = shared.templates;
    view.files = shared.files;
    view.live_projects = shared.live_projects;
    view.file_progress.clone_from(&inner.file_progress);
    view.last_seen.clone_from(&inner.last_seen);
    view.federated = inner.record.federated.clone();
    view.work = inner.record.work;
    view.training_help = inner.record.help_train;
    view.pending_invites = inner.invites.pending(now());
    view.audit = inner.fleet.summarize(
        &inner.audit,
        inner.audit_checked,
        &inner.record.audit_witnesses,
    );
    view.network = GroupNetwork {
        reach: groups.transport.reachability(),
        routes: groups
            .peers(&inner)
            .iter()
            .filter_map(|peer| Some((peer.device, groups.transport.route_to(&peer.device)?)))
            .collect(),
        checked_at: inner.checked_at,
        checking: false,
    };
    view
}

impl GroupRuntime {
    /// Returns `sovra_core::remote_control::groups::groups_overview` JSON for paired phones.
    pub(crate) async fn overview(&self) -> Result<Value, String> {
        let Some(host) = self.knowledge.host() else {
            return Err("Groups are unavailable on this computer.".into());
        };
        let view = build_view(&host, None).await;
        Ok(groups_overview(&view, now()))
    }

    /// Returns `sovra_core::remote_control::groups::group_detail` JSON for paired phones.
    pub(crate) async fn detail(
        &self,
        group: GroupId,
        filter: Option<&str>,
        limit: Option<usize>,
        before: Option<usize>,
    ) -> Result<Value, String> {
        let Some(host) = self.knowledge.host() else {
            return Err("Groups are unavailable on this computer.".into());
        };
        let groups = find_group(&host, &group.to_hex()).await?;
        let view = build_view(&host, Some(&groups)).await;
        Ok(group_detail(&view, filter, limit, before, now()))
    }

    /// Returns one decrypted chunk matching `DataQuery::Attachment`'s wire shape.
    /// Fetches and decrypts only the 256 KiB chunk(s) covering `[offset, offset + 64 KiB)`.
    pub(crate) async fn file_chunk(
        &self,
        group: GroupId,
        op: OpHash,
        offset: u64,
    ) -> Result<Value, String> {
        let Some(host) = self.knowledge.host() else {
            return Err("Groups are unavailable on this computer.".into());
        };
        let groups = find_group(&host, &group.to_hex()).await?;
        let (file_name, slice, more) = groups
            .read_file_slice(op, offset, PHONE_FILE_CHUNK_BYTES)
            .await?;
        let data = base64::engine::general_purpose::STANDARD.encode(&slice);
        Ok(json!({
            "op": op.to_hex(),
            "name": file_name,
            "offset": offset,
            "next": more.then_some(offset.saturating_add(slice.len() as u64)),
            "data": data,
        }))
    }

    /// Applies one validated [`PhoneGroupAction`] and returns the exact wire result
    /// envelope specified by `group_mutate_result`.
    pub(crate) async fn mutate(&self, action: PhoneGroupAction) -> Result<Value, String> {
        let Some(host) = self.knowledge.host() else {
            return Err("Groups are unavailable on this computer.".into());
        };
        match action {
            PhoneGroupAction::Create {
                name,
                your_name,
                computer_name,
            } => {
                let target = {
                    let mut state = host.state.lock().await;
                    let slot = host
                        .setup_place(&mut state)
                        .await
                        .ok_or_else(|| "This computer can't start another group.".to_owned())?;
                    host.show(&mut state, slot).await;
                    state.at(slot)
                };
                let Some(groups) = target else {
                    return Err("Couldn't start a group slot.".into());
                };
                groups.create(name, your_name, computer_name).await;
                host.tidy().await;
                let group = groups.group().await;
                Ok(group_mutate_result(
                    group.is_some(),
                    group.as_ref(),
                    if group.is_some() {
                        "Group created."
                    } else {
                        "Couldn't create group."
                    },
                    None,
                ))
            }
            PhoneGroupAction::JoinLink {
                link,
                computer_name,
            } => {
                let parsed = sovra_core::group::JoinLink::parse(&link, now())
                    .map_err(|error| error.to_string())?;
                if host.has_group(&parsed.group).await {
                    return Ok(group_mutate_result(
                        false,
                        Some(&parsed.group),
                        "This computer is already in that group.",
                        None,
                    ));
                }
                let target = {
                    let mut state = host.state.lock().await;
                    let slot = host
                        .setup_place(&mut state)
                        .await
                        .ok_or_else(|| "This computer can't join another group.".to_owned())?;
                    host.show(&mut state, slot).await;
                    state.at(slot)
                };
                let Some(groups) = target else {
                    return Err("Couldn't prepare a join slot.".into());
                };
                let run = {
                    let mut inner = groups.inner.lock().await;
                    inner.join_run = inner.join_run.wrapping_add(1);
                    inner.join_run
                };
                let spawned = groups.clone();
                let link_owned = link.clone();
                (host.shared.spawn)(Box::pin(async move {
                    spawned.join(&link_owned, computer_name, run).await;
                    spawned.sync_all().await;
                }));
                Ok(group_mutate_result(
                    true,
                    Some(&parsed.group),
                    "Joining in the background.",
                    None,
                ))
            }
            PhoneGroupAction::JoinCode {
                code,
                computer_name,
            } => {
                let target = {
                    let mut state = host.state.lock().await;
                    let slot = host
                        .setup_place(&mut state)
                        .await
                        .ok_or_else(|| "This computer can't join another group.".to_owned())?;
                    host.show(&mut state, slot).await;
                    state.at(slot)
                };
                let Some(groups) = target else {
                    return Err("Couldn't prepare a join slot.".into());
                };
                let sas = groups
                    .join_with_code_returning_sas(&code, computer_name)
                    .await;
                let mut result = group_mutate_result(
                    sas.is_some(),
                    None,
                    if sas.is_some() {
                        "Compare these pictures on both screens."
                    } else {
                        "No computer nearby accepted that code."
                    },
                    None,
                );
                if let Some(sas) = sas {
                    let sas_text = sas
                        .emoji
                        .iter()
                        .map(|(emoji, label)| format!("{emoji} {label}"))
                        .collect::<Vec<_>>()
                        .join("  ");
                    result["sas"] = json!(sas_text);
                }
                Ok(result)
            }
            PhoneGroupAction::ConfirmSas { matches } => {
                let slot = *host
                    .shared
                    .active_pairing
                    .lock()
                    .expect("active pairing lock");
                let target = {
                    let state = host.state.lock().await;
                    slot.and_then(|s| state.at(s))
                        .or_else(|| state.at(state.shown))
                };
                let Some(groups) = target else {
                    return Ok(group_mutate_result(
                        false,
                        None,
                        "No pairing in progress.",
                        None,
                    ));
                };
                groups.confirm_code(matches).await;
                let group = groups.group().await;
                Ok(group_mutate_result(
                    true,
                    group.as_ref(),
                    if matches {
                        "Confirmed."
                    } else {
                        "Pairing cancelled."
                    },
                    None,
                ))
            }
            PhoneGroupAction::CreateInvite {
                group,
                kind,
                name,
                role,
                short_code,
            } => {
                let target = if let Some(hex) = group.as_deref() {
                    find_group(&host, hex).await?
                } else {
                    let groups = host.state.lock().await.groups.clone();
                    let mut joined = Vec::new();
                    for entry in groups {
                        if entry.group().await.is_some() {
                            joined.push(entry);
                        }
                    }
                    the_only(joined)?
                };
                let invite_kind = if kind == "own_device" {
                    InviteKind::OwnDevice
                } else {
                    let role = parse_role(role.as_deref().unwrap_or("member"))?;
                    InviteKind::Person {
                        name: name.unwrap_or_default(),
                        role,
                    }
                };
                let group_id = target.group().await;
                if short_code {
                    let (code, expires_at) = target.create_short_code_direct(invite_kind).await?;
                    let mut result =
                        group_mutate_result(true, group_id.as_ref(), "Code ready.", None);
                    result["short_code"] = json!(code);
                    result["expires_at_ms"] = json!(expires_at.0);
                    Ok(result)
                } else {
                    let (invite_id, link, expires_at) =
                        target.create_invite_direct(invite_kind).await?;
                    let mut result = group_mutate_result(
                        true,
                        group_id.as_ref(),
                        "Invite link ready.",
                        Some(&OpHash(invite_id.0).to_hex()),
                    );
                    result["invite_link"] = json!(link);
                    result["expires_at_ms"] = json!(expires_at.0);
                    Ok(result)
                }
            }
            PhoneGroupAction::CancelInvite { group, invite_id } => {
                let target = find_group(&host, &group).await?;
                let hash =
                    OpHash::from_hex(&invite_id).map_err(|_| "Invalid invite id.".to_owned())?;
                target
                    .cancel_invite(sovra_core::group::InviteId(hash.0))
                    .await;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Invite cancelled.",
                    Some(&invite_id),
                ))
            }
            PhoneGroupAction::ShareNote {
                group,
                text,
                about,
                with,
                department,
            } => {
                let target = find_group(&host, &group).await?;
                let space = {
                    let inner = target.inner.lock().await;
                    let roster = inner
                        .roster
                        .as_ref()
                        .ok_or_else(|| "Not in a group.".to_owned())?;
                    resolve_space(roster, &target.me(), with.as_deref(), department.as_deref())?
                };
                let op = target
                    .save_knowledge_returning_id(
                        space,
                        KnowledgeBody::Share {
                            text,
                            about,
                            valid_at: None,
                            replaces: Vec::new(),
                        },
                        None,
                        None,
                        None,
                    )
                    .await
                    .map_err(|p| p.message().to_owned())?;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Shared with the group.",
                    Some(&op.to_hex()),
                ))
            }
            PhoneGroupAction::ShareChatMessage { group, .. } => {
                let target = find_group(&host, &group).await?;
                Ok(group_mutate_result(
                    false,
                    target.group().await.as_ref(),
                    "Share chat messages from the chat window or pass the text as a note.",
                    None,
                ))
            }
            PhoneGroupAction::UploadFileChunk {
                group,
                upload_id,
                file_name,
                mime_type,
                total_bytes,
                chunk_index,
                data_base64,
                final_chunk,
                caption,
                with,
                department,
            } => {
                let target = find_group(&host, &group).await?;
                let group_id = target
                    .group()
                    .await
                    .ok_or_else(|| "Not in a group.".to_owned())?;
                let space = {
                    let inner = target.inner.lock().await;
                    let roster = inner
                        .roster
                        .as_ref()
                        .ok_or_else(|| "Not in a group.".to_owned())?;
                    resolve_space(roster, &target.me(), with.as_deref(), department.as_deref())?
                };
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(data_base64.as_bytes())
                    .map_err(|_| "Invalid base64 file chunk.".to_owned())?;
                let ready = {
                    let mut uploads = host.shared.uploads.lock().await;
                    let key = (group_id, upload_id.clone());
                    if !uploads.contains_key(&key) && uploads.len() >= MAX_PENDING_UPLOADS {
                        return Err("Too many uploads in progress. Try again shortly.".into());
                    }
                    let entry = uploads.entry(key.clone()).or_insert_with(|| PendingUpload {
                        file_name: file_name.clone(),
                        mime_type: mime_type.clone(),
                        total_bytes,
                        caption: caption.clone(),
                        space,
                        chunks: BTreeMap::new(),
                        received_bytes: 0,
                    });
                    let next_total = entry.received_bytes.saturating_add(decoded.len() as u64);
                    if next_total > MAX_SHARED_FILE_BYTES || next_total > entry.total_bytes {
                        uploads.remove(&key);
                        return Err("Upload exceeded declared file size.".into());
                    }
                    if let Some(prev) = entry.chunks.insert(chunk_index, decoded) {
                        entry.received_bytes =
                            entry.received_bytes.saturating_sub(prev.len() as u64);
                    }
                    entry.received_bytes = entry
                        .received_bytes
                        .saturating_add(entry.chunks[&chunk_index].len() as u64);
                    if final_chunk {
                        uploads.remove(&key)
                    } else {
                        None
                    }
                };
                let Some(upload) = ready else {
                    return Ok(group_mutate_result(
                        true,
                        Some(&group_id),
                        "Chunk received.",
                        Some(&upload_id),
                    ));
                };
                let mut assembled =
                    Vec::with_capacity(usize::try_from(upload.received_bytes).unwrap_or(0));
                for piece in upload.chunks.into_values() {
                    assembled.extend_from_slice(&piece);
                }
                let op = target
                    .share_file_bytes(
                        assembled,
                        upload.file_name,
                        upload.mime_type,
                        upload.caption,
                        upload.space,
                    )
                    .await
                    .map_err(|p| p.message().to_owned())?;
                Ok(group_mutate_result(
                    true,
                    Some(&group_id),
                    "File shared.",
                    Some(&op.to_hex()),
                ))
            }
            PhoneGroupAction::Correct {
                group,
                details,
                text,
            } => {
                let target = find_group(&host, &group).await?;
                let hashes = (details.iter())
                    .map(|h| OpHash::from_hex(h))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| "Invalid item id.".to_owned())?;
                let space = (target.space_of(&hashes).await).map_err(|p| p.message().to_owned())?;
                let op = target
                    .save_knowledge_returning_id(
                        space,
                        KnowledgeBody::Share {
                            text,
                            about: Vec::new(),
                            valid_at: None,
                            replaces: hashes,
                        },
                        None,
                        None,
                        None,
                    )
                    .await
                    .map_err(|p| p.message().to_owned())?;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Correction saved.",
                    Some(&op.to_hex()),
                ))
            }
            PhoneGroupAction::Agree { group, detail } => {
                let target = find_group(&host, &group).await?;
                let hash = OpHash::from_hex(&detail).map_err(|_| "Invalid item id.".to_owned())?;
                let space = (target.space_of(&[hash]).await).map_err(|p| p.message().to_owned())?;
                target
                    .save_knowledge_returning_id(
                        space,
                        KnowledgeBody::Corroborate { detail: hash },
                        None,
                        None,
                        None,
                    )
                    .await
                    .map_err(|p| p.message().to_owned())?;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Agreed.",
                    Some(&detail),
                ))
            }
            PhoneGroupAction::Withdraw { group, detail } => {
                let target = find_group(&host, &group).await?;
                let hash = OpHash::from_hex(&detail).map_err(|_| "Invalid item id.".to_owned())?;
                let space = (target.space_of(&[hash]).await).map_err(|p| p.message().to_owned())?;
                target
                    .save_knowledge_returning_id(
                        space,
                        KnowledgeBody::Withdraw { detail: hash },
                        None,
                        None,
                        None,
                    )
                    .await
                    .map_err(|p| p.message().to_owned())?;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Withdrawn.",
                    Some(&detail),
                ))
            }
            PhoneGroupAction::Erase { group, detail } => {
                let target = find_group(&host, &group).await?;
                let hash = OpHash::from_hex(&detail).map_err(|_| "Invalid item id.".to_owned())?;
                let space = (target.space_of(&[hash]).await).map_err(|p| p.message().to_owned())?;
                target
                    .save_knowledge_returning_id(
                        space,
                        KnowledgeBody::Redact { detail: hash },
                        None,
                        None,
                        None,
                    )
                    .await
                    .map_err(|p| p.message().to_owned())?;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Erased.",
                    Some(&detail),
                ))
            }
            PhoneGroupAction::SaveItemLocally { group, op } => {
                let target = find_group(&host, &group).await?;
                let hash = OpHash::from_hex(&op).map_err(|_| "Invalid item id.".to_owned())?;
                let saved = target.save_file_locally(hash, None).await?;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    &format!(
                        "{} It is on the computer, not on this phone.",
                        saved.sentence()
                    ),
                    Some(&op),
                ))
            }
            PhoneGroupAction::ChangeRole {
                group,
                person,
                role,
            } => {
                let target = find_group(&host, &group).await?;
                let person =
                    PersonId::from_hex(&person).map_err(|_| "Invalid person id.".to_owned())?;
                let role = parse_role(&role)?;
                target
                    .membership(MembershipBody::ChangeRole { person, role })
                    .await;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Role updated.",
                    None,
                ))
            }
            PhoneGroupAction::SetCircle {
                group,
                slug,
                name,
                members,
            } => {
                let target = find_group(&host, &group).await?;
                let slug =
                    DepartmentId::new(&slug).map_err(|_| "Invalid circle slug.".to_owned())?;
                let members = members
                    .iter()
                    .filter_map(|p| PersonId::from_hex(p).ok())
                    .collect();
                target
                    .membership(MembershipBody::SetDepartment {
                        slug,
                        name,
                        members,
                    })
                    .await;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Circle saved.",
                    None,
                ))
            }
            PhoneGroupAction::RemoveMember {
                group,
                person,
                device,
            } => {
                let target = find_group(&host, &group).await?;
                if let Some(person_hex) = person {
                    let person = PersonId::from_hex(&person_hex)
                        .map_err(|_| "Invalid person id.".to_owned())?;
                    target
                        .membership(MembershipBody::RemovePerson { person })
                        .await;
                } else if let Some(device_hex) = device {
                    let device = DeviceId::from_hex(&device_hex)
                        .map_err(|_| "Invalid device id.".to_owned())?;
                    target
                        .membership(MembershipBody::RemoveDevice { device })
                        .await;
                }
                host.tidy().await;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Removed.",
                    None,
                ))
            }
            PhoneGroupAction::SetAiToggles {
                group,
                answer_questions,
                ask_group,
                lend_ai,
                borrow_ai,
                help_train,
            } => {
                let target = find_group(&host, &group).await?;
                {
                    let mut inner = target.inner.lock().await;
                    let mut wanted = inner.record.federated.clone();
                    wanted.answer = answer_questions.unwrap_or(wanted.answer);
                    wanted.ask = ask_group.unwrap_or(wanted.ask);
                    inner.record.federated.switch(wanted);
                    if let Some(v) = lend_ai {
                        inner.record.work.help_others = v;
                    }
                    if let Some(v) = borrow_ai {
                        inner.record.work.use_group = v;
                    }
                    if let Some(v) = help_train {
                        if v && !inner.record.help_train {
                            inner.help_turned_on = inner.help_turned_on.wrapping_add(1);
                        }
                        inner.record.help_train = v;
                    }
                    target.persist(&inner).await;
                }
                target.publish_loaded().await;
                // The phone cannot tick details yet, so it says where that is done.
                let nothing_ticked = answer_questions == Some(true)
                    && target
                        .answer_ready()
                        .await
                        .is_some_and(|(_, ready)| ready.details == 0);
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    if nothing_ticked {
                        "Saved, but Sovra has nothing to answer with yet. On your computer, open Groups, then AI & Settings, and choose what this group may ask about."
                    } else {
                        "AI settings saved."
                    },
                    None,
                ))
            }
            PhoneGroupAction::AskGroup { group, question } => {
                let target = find_group(&host, &group).await?;
                let answers: Vec<Value> = target
                    .ask_peers(&question, true)
                    .await
                    .into_iter()
                    .map(|(_, answer)| {
                        json!({
                            "statement": answer.statement,
                            "from": answer.from,
                            "computer": answer.computer,
                        })
                    })
                    .collect();
                let mut result = group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    if answers.is_empty() {
                        "No answers yet."
                    } else {
                        "Answers ready."
                    },
                    None,
                );
                result["answers"] = json!(answers);
                Ok(result)
            }
            PhoneGroupAction::MarkSeen { group } => {
                let target = find_group(&host, &group).await?;
                let now_holds: usize = {
                    let inner = target.inner.lock().await;
                    std::iter::once(&inner.view)
                        .chain(inner.pairs.values())
                        .map(|view| {
                            let (d, o) = view.shared_counts();
                            d + o
                        })
                        .sum()
                };
                target
                    .seen
                    .store(now_holds, std::sync::atomic::Ordering::SeqCst);
                let state = host.state.lock().await;
                host.memberships(&state).await;
                Ok(group_mutate_result(
                    true,
                    target.group().await.as_ref(),
                    "Marked as seen.",
                    None,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::the_only;

    /// Regression: an invitation that named no group was made for the one that the window
    /// showed last.
    #[test]
    fn a_request_without_a_group_is_for_the_only_one_or_for_none() {
        assert_eq!(the_only(vec!["Family"]), Ok("Family"));
        let said = the_only(vec!["Family", "Work"]).expect_err("nobody said which");
        assert!(said.contains("Choose one first"), "{said}");
        let said = the_only(Vec::<&str>::new()).expect_err("there is none");
        assert_eq!(said, "Create or join a group first.");
    }
}
