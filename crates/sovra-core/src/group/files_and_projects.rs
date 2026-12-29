//! Chunked shared files and live causal LWW-element-set projects for groups.
//!
//! Large files keep only their manifest in the signed knowledge DAG; encrypted
//! 256 KiB chunks live in content-addressed blob storage so DAG headers stay tiny
//! and `Redact` can erase payloads cleanly. Live projects fold concurrent edits
//! with `(causal_rank, timestamp, op_hash)` LWW stamps so every computer converges
//! to the exact same state regardless of delivery order.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::keys::{ContentHash, DeviceId, OpHash, PersonId};
use super::knowledge::{DetailStatus, ShareError};
use super::space::Space;
use crate::Timestamp;
use crate::projects::BoardColumn;

/// Default maximum shared file size (256 MiB).
pub const MAX_SHARED_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// Plaintext chunk size (256 KiB).
pub const FILE_CHUNK_BYTES: usize = 256 * 1024;
/// Longest file name in characters.
pub const MAX_SHARED_FILE_NAME_CHARS: usize = 200;
/// Longest MIME type string in characters.
pub const MAX_SHARED_MIME_CHARS: usize = 120;
/// Longest optional caption in characters.
pub const MAX_SHARED_FILE_CAPTION_CHARS: usize = 1_000;
/// Longest UID for live project items.
pub const MAX_PROJECT_UID_BYTES: usize = 128;
/// Longest project or item title in characters.
pub const MAX_LIVE_TITLE_CHARS: usize = 200;
/// Longest project description / card details in characters.
pub const MAX_LIVE_DETAILS_CHARS: usize = 8_000;
/// Longest live note or meeting text in bytes.
pub const MAX_LIVE_BODY_BYTES: usize = 512 * 1024;

/// Content-addressed manifest for a chunked file shared with a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedFileManifest {
    pub file_name: String,
    pub mime_type: String,
    pub total_bytes: u64,
    pub root_hash: ContentHash,
    pub chunks: Vec<ContentHash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_blob: Option<ContentHash>,
}

/// One shared file version as folded into a [`super::knowledge::KnowledgeView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedFile {
    pub id: OpHash,
    pub manifest: SharedFileManifest,
    pub caption: String,
    pub author: DeviceId,
    pub person: Option<PersonId>,
    pub shared_by: String,
    pub computer: String,
    pub shared_at: Timestamp,
    pub replaces: Vec<OpHash>,
    pub status: DetailStatus,
    pub from_former_member: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default)]
    pub space: Space,
}

impl SharedFile {
    /// Whether this is one of the latest visible versions.
    pub fn is_latest(&self) -> bool {
        !self.from_former_member
            && matches!(
                self.status,
                DetailStatus::Current | DetailStatus::Disputed { .. }
            )
    }

    /// Clears display metadata and thumbnail reference on redaction.
    pub(super) fn erase(&mut self) {
        self.manifest.file_name.clear();
        self.manifest.mime_type.clear();
        self.manifest.preview_blob = None;
        self.caption.clear();
    }
}

/// Validates a shared file name so it cannot contain path separators or traversal.
pub(crate) fn valid_shared_file_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_SHARED_FILE_NAME_CHARS
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('\0')
        && !name.chars().any(char::is_control)
}

/// Validates a shared file manifest and caption before signing and again on fold.
pub fn check_file_manifest(manifest: &SharedFileManifest, caption: &str) -> Result<(), ShareError> {
    if manifest.file_name.trim().is_empty() {
        return Err(ShareError::Empty);
    }
    if !valid_shared_file_name(&manifest.file_name) {
        return Err(ShareError::InvalidFile);
    }
    if manifest.mime_type.chars().count() > MAX_SHARED_MIME_CHARS
        || manifest.mime_type.chars().any(char::is_control)
    {
        return Err(ShareError::InvalidFile);
    }
    if caption.chars().count() > MAX_SHARED_FILE_CAPTION_CHARS {
        return Err(ShareError::TooLong);
    }
    if manifest.total_bytes > MAX_SHARED_FILE_BYTES {
        return Err(ShareError::InvalidFile);
    }
    let expected_chunks = if manifest.total_bytes == 0 {
        0
    } else {
        manifest.total_bytes.div_ceil(FILE_CHUNK_BYTES as u64)
    };
    if manifest.chunks.len() as u64 != expected_chunks {
        return Err(ShareError::InvalidFile);
    }
    Ok(())
}

fn valid_uid(uid: &str) -> bool {
    !uid.is_empty() && uid.len() <= MAX_PROJECT_UID_BYTES && !uid.chars().any(char::is_control)
}

/// One signed causal edit to a live shared project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum ProjectSyncBody {
    CreateOrUpdateMeta {
        project_uid: String,
        name: String,
        about: String,
    },
    UpsertBoardCard {
        project_uid: String,
        card_uid: String,
        title: String,
        details: String,
        column: BoardColumn,
        archived: bool,
    },
    UpsertNote {
        project_uid: String,
        note_uid: String,
        title: String,
        #[serde(with = "super::shared_artifact::shared_text")]
        markdown: Arc<str>,
    },
    UpsertMeeting {
        project_uid: String,
        meeting_uid: String,
        title: String,
        #[serde(with = "super::shared_artifact::shared_text")]
        notes: Arc<str>,
        recorded_at: Timestamp,
    },
    AttachFile {
        project_uid: String,
        file_uid: String,
        manifest: SharedFileManifest,
        active: bool,
    },
    RemoveItem {
        project_uid: String,
        item_uid: String,
    },
}

impl ProjectSyncBody {
    pub fn project_uid(&self) -> &str {
        match self {
            Self::CreateOrUpdateMeta { project_uid, .. }
            | Self::UpsertBoardCard { project_uid, .. }
            | Self::UpsertNote { project_uid, .. }
            | Self::UpsertMeeting { project_uid, .. }
            | Self::AttachFile { project_uid, .. }
            | Self::RemoveItem { project_uid, .. } => project_uid,
        }
    }

    pub fn validate(&self) -> Result<(), ShareError> {
        if !valid_uid(self.project_uid()) {
            return Err(ShareError::InvalidFile);
        }
        match self {
            Self::CreateOrUpdateMeta { name, about, .. } => {
                if name.trim().is_empty() {
                    return Err(ShareError::Empty);
                }
                if name.chars().count() > MAX_LIVE_TITLE_CHARS
                    || name.chars().any(char::is_control)
                    || about.chars().count() > MAX_LIVE_DETAILS_CHARS
                {
                    return Err(ShareError::TooLong);
                }
            }
            Self::UpsertBoardCard {
                card_uid,
                title,
                details,
                ..
            } => {
                if !valid_uid(card_uid) {
                    return Err(ShareError::InvalidFile);
                }
                if title.trim().is_empty() {
                    return Err(ShareError::Empty);
                }
                if title.chars().count() > MAX_LIVE_TITLE_CHARS
                    || details.chars().count() > MAX_LIVE_DETAILS_CHARS
                {
                    return Err(ShareError::TooLong);
                }
            }
            Self::UpsertNote {
                note_uid,
                title,
                markdown,
                ..
            } => {
                if !valid_uid(note_uid) {
                    return Err(ShareError::InvalidFile);
                }
                if title.trim().is_empty() {
                    return Err(ShareError::Empty);
                }
                if title.chars().count() > MAX_LIVE_TITLE_CHARS
                    || markdown.len() > MAX_LIVE_BODY_BYTES
                {
                    return Err(ShareError::TooLong);
                }
            }
            Self::UpsertMeeting {
                meeting_uid,
                title,
                notes,
                ..
            } => {
                if !valid_uid(meeting_uid) {
                    return Err(ShareError::InvalidFile);
                }
                if title.trim().is_empty() {
                    return Err(ShareError::Empty);
                }
                if title.chars().count() > MAX_LIVE_TITLE_CHARS || notes.len() > MAX_LIVE_BODY_BYTES
                {
                    return Err(ShareError::TooLong);
                }
            }
            Self::AttachFile {
                file_uid, manifest, ..
            } => {
                if !valid_uid(file_uid) {
                    return Err(ShareError::InvalidFile);
                }
                check_file_manifest(manifest, "")?;
            }
            Self::RemoveItem { item_uid, .. } => {
                if !valid_uid(item_uid) {
                    return Err(ShareError::InvalidFile);
                }
            }
        }
        Ok(())
    }

    pub(super) fn estimated_wire_bytes(&self) -> usize {
        match self {
            Self::CreateOrUpdateMeta {
                project_uid,
                name,
                about,
            } => 128 + project_uid.len() + name.len() + about.len(),
            Self::UpsertBoardCard {
                project_uid,
                card_uid,
                title,
                details,
                ..
            } => 160 + project_uid.len() + card_uid.len() + title.len() + details.len(),
            Self::UpsertNote {
                project_uid,
                note_uid,
                title,
                markdown,
            } => 140 + project_uid.len() + note_uid.len() + title.len() + markdown.len(),
            Self::UpsertMeeting {
                project_uid,
                meeting_uid,
                title,
                notes,
                ..
            } => 160 + project_uid.len() + meeting_uid.len() + title.len() + notes.len(),
            Self::AttachFile {
                project_uid,
                file_uid,
                manifest,
                ..
            } => 160 + project_uid.len() + file_uid.len() + manifest_wire_bytes(manifest),
            Self::RemoveItem {
                project_uid,
                item_uid,
            } => 100 + project_uid.len() + item_uid.len(),
        }
    }
}

pub(super) fn manifest_wire_bytes(manifest: &SharedFileManifest) -> usize {
    180 + manifest.file_name.len()
        + manifest.mime_type.len()
        + manifest.chunks.len() * 67
        + if manifest.preview_blob.is_some() {
            67
        } else {
            0
        }
}

/// Deterministic causal last-write-wins stamp: DAG depth first, then author
/// timestamp, then op hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LwwStamp {
    pub rank: u64,
    pub at: Timestamp,
    pub op: OpHash,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveProjectCard {
    pub card_uid: String,
    pub title: String,
    pub details: String,
    pub column: BoardColumn,
    pub archived: bool,
    pub stamp: LwwStamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveProjectNote {
    pub note_uid: String,
    pub title: String,
    #[serde(with = "super::shared_artifact::shared_text")]
    pub markdown: Arc<str>,
    pub stamp: LwwStamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveProjectMeeting {
    pub meeting_uid: String,
    pub title: String,
    #[serde(with = "super::shared_artifact::shared_text")]
    pub notes: Arc<str>,
    pub recorded_at: Timestamp,
    pub stamp: LwwStamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveProjectFile {
    pub file_uid: String,
    pub manifest: SharedFileManifest,
    pub active: bool,
    pub stamp: LwwStamp,
}

/// Folded state of a live shared project, converged by causal LWW-element-set rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveProjectState {
    pub project_uid: String,
    pub name: String,
    pub about: String,
    pub cards: BTreeMap<String, LiveProjectCard>,
    pub notes: BTreeMap<String, LiveProjectNote>,
    pub meetings: BTreeMap<String, LiveProjectMeeting>,
    pub files: BTreeMap<String, LiveProjectFile>,
    pub space: Space,
    pub shared_by: String,
    pub person: Option<PersonId>,
    pub latest_op: OpHash,
    pub updated_at: Timestamp,
    pub from_former_member: bool,
    pub removed_items: BTreeMap<String, LwwStamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    meta_stamp: Option<LwwStamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest_stamp: Option<LwwStamp>,
}

impl LiveProjectState {
    pub(super) fn new(
        project_uid: String,
        space: Space,
        shared_by: String,
        person: Option<PersonId>,
        stamp: LwwStamp,
        from_former_member: bool,
    ) -> Self {
        Self {
            project_uid,
            name: String::new(),
            about: String::new(),
            cards: BTreeMap::new(),
            notes: BTreeMap::new(),
            meetings: BTreeMap::new(),
            files: BTreeMap::new(),
            space,
            shared_by,
            person,
            latest_op: stamp.op,
            updated_at: stamp.at,
            from_former_member,
            removed_items: BTreeMap::new(),
            meta_stamp: None,
            latest_stamp: Some(stamp),
        }
    }

    fn is_removed_at_or_after(&self, item_uid: &str, stamp: LwwStamp) -> bool {
        self.removed_items
            .get(item_uid)
            .is_some_and(|removed| *removed >= stamp)
    }

    /// Applies one validated project change deterministically under LWW rules.
    pub fn apply_change(
        &mut self,
        stamp: LwwStamp,
        person: PersonId,
        shared_by: &str,
        former: bool,
        change: &ProjectSyncBody,
    ) {
        if self.latest_stamp.is_none_or(|cur| stamp > cur) {
            self.latest_stamp = Some(stamp);
            self.latest_op = stamp.op;
            self.updated_at = stamp.at;
            if !former {
                self.from_former_member = false;
            }
        }
        match change {
            ProjectSyncBody::CreateOrUpdateMeta { name, about, .. } => {
                if self.meta_stamp.is_none_or(|cur| stamp > cur) {
                    self.meta_stamp = Some(stamp);
                    name.trim().clone_into(&mut self.name);
                    self.about.clone_from(about);
                    self.person = Some(person);
                    self.shared_by.clear();
                    self.shared_by.push_str(shared_by);
                    if self.latest_stamp.is_none_or(|cur| stamp >= cur) {
                        self.from_former_member = former;
                    }
                }
            }
            ProjectSyncBody::UpsertBoardCard {
                card_uid,
                title,
                details,
                column,
                archived,
                ..
            } => {
                if self.is_removed_at_or_after(card_uid, stamp) {
                    return;
                }
                if self.cards.get(card_uid).is_none_or(|cur| stamp > cur.stamp) {
                    self.cards.insert(
                        card_uid.clone(),
                        LiveProjectCard {
                            card_uid: card_uid.clone(),
                            title: title.trim().to_owned(),
                            details: details.clone(),
                            column: *column,
                            archived: *archived,
                            stamp,
                        },
                    );
                }
            }
            ProjectSyncBody::UpsertNote {
                note_uid,
                title,
                markdown,
                ..
            } => {
                if self.is_removed_at_or_after(note_uid, stamp) {
                    return;
                }
                if self.notes.get(note_uid).is_none_or(|cur| stamp > cur.stamp) {
                    self.notes.insert(
                        note_uid.clone(),
                        LiveProjectNote {
                            note_uid: note_uid.clone(),
                            title: title.trim().to_owned(),
                            markdown: markdown.clone(),
                            stamp,
                        },
                    );
                }
            }
            ProjectSyncBody::UpsertMeeting {
                meeting_uid,
                title,
                notes,
                recorded_at,
                ..
            } => {
                if self.is_removed_at_or_after(meeting_uid, stamp) {
                    return;
                }
                if self
                    .meetings
                    .get(meeting_uid)
                    .is_none_or(|cur| stamp > cur.stamp)
                {
                    self.meetings.insert(
                        meeting_uid.clone(),
                        LiveProjectMeeting {
                            meeting_uid: meeting_uid.clone(),
                            title: title.trim().to_owned(),
                            notes: notes.clone(),
                            recorded_at: *recorded_at,
                            stamp,
                        },
                    );
                }
            }
            ProjectSyncBody::AttachFile {
                file_uid,
                manifest,
                active,
                ..
            } => {
                if self.is_removed_at_or_after(file_uid, stamp) {
                    return;
                }
                if self.files.get(file_uid).is_none_or(|cur| stamp > cur.stamp) {
                    self.files.insert(
                        file_uid.clone(),
                        LiveProjectFile {
                            file_uid: file_uid.clone(),
                            manifest: manifest.clone(),
                            active: *active,
                            stamp,
                        },
                    );
                }
            }
            ProjectSyncBody::RemoveItem { item_uid, .. } => {
                let recorded = self.removed_items.entry(item_uid.clone()).or_insert(stamp);
                if stamp > *recorded {
                    *recorded = stamp;
                }
                if self
                    .cards
                    .get(item_uid)
                    .is_some_and(|cur| stamp >= cur.stamp)
                {
                    self.cards.remove(item_uid);
                }
                if self
                    .notes
                    .get(item_uid)
                    .is_some_and(|cur| stamp >= cur.stamp)
                {
                    self.notes.remove(item_uid);
                }
                if self
                    .meetings
                    .get(item_uid)
                    .is_some_and(|cur| stamp >= cur.stamp)
                {
                    self.meetings.remove(item_uid);
                }
                if self
                    .files
                    .get(item_uid)
                    .is_some_and(|cur| stamp >= cur.stamp)
                {
                    self.files.remove(item_uid);
                }
            }
        }
    }

    /// Applies an erasure/redaction tombstone so a redacted project edit never
    /// resurrects an earlier version or keeps its file chunks alive.
    pub fn redact_item(&mut self, stamp: LwwStamp, change: &ProjectSyncBody) {
        let item_uid = match change {
            ProjectSyncBody::CreateOrUpdateMeta { .. } => {
                if self.meta_stamp.is_none_or(|cur| stamp >= cur) {
                    self.meta_stamp = Some(stamp);
                    self.name.clear();
                    self.about.clear();
                }
                return;
            }
            ProjectSyncBody::UpsertBoardCard { card_uid, .. } => card_uid.as_str(),
            ProjectSyncBody::UpsertNote { note_uid, .. } => note_uid.as_str(),
            ProjectSyncBody::UpsertMeeting { meeting_uid, .. } => meeting_uid.as_str(),
            ProjectSyncBody::AttachFile { file_uid, .. } => file_uid.as_str(),
            ProjectSyncBody::RemoveItem { .. } => return,
        };
        let recorded = self
            .removed_items
            .entry(item_uid.to_owned())
            .or_insert(stamp);
        if stamp > *recorded {
            *recorded = stamp;
        }
        if self
            .cards
            .get(item_uid)
            .is_some_and(|cur| stamp >= cur.stamp)
        {
            self.cards.remove(item_uid);
        }
        if self
            .notes
            .get(item_uid)
            .is_some_and(|cur| stamp >= cur.stamp)
        {
            self.notes.remove(item_uid);
        }
        if self
            .meetings
            .get(item_uid)
            .is_some_and(|cur| stamp >= cur.stamp)
        {
            self.meetings.remove(item_uid);
        }
        if self
            .files
            .get(item_uid)
            .is_some_and(|cur| stamp >= cur.stamp)
        {
            self.files.remove(item_uid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(rank: u64, at_ms: i64, op_byte: u8) -> LwwStamp {
        LwwStamp {
            rank,
            at: Timestamp(at_ms),
            op: OpHash([op_byte; 32]),
        }
    }

    #[test]
    fn redacting_newer_note_or_file_prevents_earlier_version_resurrection() {
        let person = PersonId([1; 32]);
        let mut state = LiveProjectState::new(
            "proj-1".into(),
            Space::Group,
            "Alice".into(),
            Some(person),
            stamp(1, 100, 1),
            false,
        );
        let note_v1 = ProjectSyncBody::UpsertNote {
            project_uid: "proj-1".into(),
            note_uid: "note-1".into(),
            title: "Draft".into(),
            markdown: Arc::from("old secret"),
        };
        let note_v2 = ProjectSyncBody::UpsertNote {
            project_uid: "proj-1".into(),
            note_uid: "note-1".into(),
            title: "Final".into(),
            markdown: Arc::from("redacted secret"),
        };
        state.apply_change(stamp(1, 100, 1), person, "Alice", false, &note_v1);
        state.redact_item(stamp(2, 200, 2), &note_v2);
        assert!(state.notes.is_empty());
        // Replaying v1 out-of-order must NOT resurrect it.
        state.apply_change(stamp(1, 100, 1), person, "Alice", false, &note_v1);
        assert!(state.notes.is_empty());
        // A newer v3 strictly after the redaction still applies.
        state.apply_change(stamp(3, 300, 3), person, "Alice", false, &note_v1);
        assert_eq!(state.notes.len(), 1);

        let chunk = ContentHash([9; 32]);
        let file_v1 = ProjectSyncBody::AttachFile {
            project_uid: "proj-1".into(),
            file_uid: "file-1".into(),
            manifest: SharedFileManifest {
                file_name: "a.bin".into(),
                mime_type: "application/octet-stream".into(),
                total_bytes: 10,
                root_hash: ContentHash([8; 32]),
                chunks: vec![chunk],
                preview_blob: None,
            },
            active: true,
        };
        state.apply_change(stamp(1, 100, 10), person, "Alice", false, &file_v1);
        state.redact_item(stamp(2, 200, 11), &file_v1);
        assert!(state.files.is_empty());
        state.apply_change(stamp(1, 100, 10), person, "Alice", false, &file_v1);
        assert!(state.files.is_empty());
    }

    #[test]
    fn older_former_member_meta_does_not_overwrite_latest_from_former_flag() {
        let current = PersonId([1; 32]);
        let former = PersonId([2; 32]);
        let mut state = LiveProjectState::new(
            "proj-2".into(),
            Space::Group,
            "Current".into(),
            Some(current),
            stamp(5, 500, 5),
            false,
        );
        let note = ProjectSyncBody::UpsertNote {
            project_uid: "proj-2".into(),
            note_uid: "n1".into(),
            title: "Active".into(),
            markdown: Arc::from("hello"),
        };
        state.apply_change(stamp(5, 500, 5), current, "Current", false, &note);
        assert!(!state.from_former_member);

        let old_meta = ProjectSyncBody::CreateOrUpdateMeta {
            project_uid: "proj-2".into(),
            name: "Old Name".into(),
            about: "Old About".into(),
        };
        state.apply_change(stamp(2, 200, 2), former, "Former", true, &old_meta);
        assert_eq!(state.name, "Old Name");
        assert!(
            !state.from_former_member,
            "older meta from former member must not flip from_former_member when latest_stamp is newer"
        );
    }
}
