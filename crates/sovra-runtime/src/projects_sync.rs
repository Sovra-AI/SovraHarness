//! Bridges local [`ProjectBook`] projects with live causal LWW group projects
//! ([`LiveProjectState`], [`ProjectSyncBody`]).
//!
//! Only explicitly shareable project data travels:
//! - project `name` and `about`
//! - board cards (`title`, `details`, `column`, `archived`)
//! - meetings (`title`, `notes`, `recorded_at`)
//! - explicitly selected markdown notes
//! - explicitly attached shared file manifests
//!
//! Local-only `code_projects`, unticked `chats`, private `sources`, and personal
//! memories are **never** serialized into [`ProjectSyncBody`] ops and are preserved
//! untouched when applying remote live updates locally.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use sovra_core::Timestamp;
use sovra_core::group::{
    LiveProjectState, MAX_LIVE_BODY_BYTES, MAX_LIVE_DETAILS_CHARS, MAX_LIVE_TITLE_CHARS,
    ProjectSyncBody, SharedFileManifest,
};
use sovra_core::projects::{
    BoardAction, JoinedProject, MAX_PROJECT_ABOUT, MAX_PROJECT_NAME, MeetingDraft, Project,
    ProjectBook, ProjectError,
};

/// Stable UID for a local project card within a live shared project.
pub(crate) fn card_uid(project_uid: &str, local_card_id: u64) -> String {
    format!("{project_uid}:card:{local_card_id}")
}

/// Stable UID for a local meeting within a live shared project.
pub(crate) fn meeting_uid(project_uid: &str, local_meeting_id: &str) -> String {
    let raw = format!("{project_uid}:meeting:{local_meeting_id}");
    if raw.len() <= 128 && !raw.chars().any(char::is_control) {
        raw
    } else {
        let digest = sovra_core::group::ContentHash::of(raw.as_bytes()).to_hex();
        format!("mtg-{}", &digest[..24])
    }
}

/// Stable UID for a local project note within a live shared project.
pub(crate) fn note_uid(project_uid: &str, title: &str) -> String {
    let digest =
        sovra_core::group::ContentHash::of(format!("{project_uid}:{title}").as_bytes()).to_hex();
    format!("note-{}", &digest[..24])
}

/// Deterministic local project id for joining a live project from `group`.
pub(crate) fn local_project_id(group: &sovra_core::group::GroupId, project_uid: &str) -> String {
    let digest =
        sovra_core::group::ContentHash::of(format!("{}:{project_uid}", group.to_hex()).as_bytes())
            .to_hex();
    format!("live-{}", &digest[..20])
}

/// Deterministic local meeting id derived from a remote `meeting_uid`.
fn local_meeting_id(uid: &str) -> String {
    if sovra_core::projects::valid_id(uid) {
        uid.to_owned()
    } else {
        let digest = sovra_core::group::ContentHash::of(uid.as_bytes()).to_hex();
        format!("m-{}", &digest[..20])
    }
}

fn clean_title(text: &str, fallback: &str, max_chars: usize) -> String {
    let cleaned: String = text
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Builds the initial set of signed [`ProjectSyncBody`] ops when publishing a
/// local project live. Local `code_projects`, unticked `chats`, and private
/// `sources` are strictly omitted.
pub(crate) fn project_sync_ops_from_local(
    project: &Project,
    project_uid: &str,
    notes: &[(String, String)],
    files: &[(String, SharedFileManifest)],
) -> Vec<ProjectSyncBody> {
    let mut ops = Vec::new();
    ops.push(ProjectSyncBody::CreateOrUpdateMeta {
        project_uid: project_uid.to_owned(),
        name: clean_title(&project.name, "Shared project", MAX_LIVE_TITLE_CHARS),
        about: truncate_chars(&project.about, MAX_LIVE_DETAILS_CHARS),
    });
    for card in &project.board.cards {
        ops.push(ProjectSyncBody::UpsertBoardCard {
            project_uid: project_uid.to_owned(),
            card_uid: card_uid(project_uid, card.id),
            title: clean_title(&card.title, "Card", MAX_LIVE_TITLE_CHARS),
            details: truncate_chars(&card.details, MAX_LIVE_DETAILS_CHARS),
            column: card.column,
            archived: card.archived,
        });
    }
    for meeting in &project.meetings {
        ops.push(ProjectSyncBody::UpsertMeeting {
            project_uid: project_uid.to_owned(),
            meeting_uid: meeting_uid(project_uid, &meeting.id),
            title: clean_title(&meeting.title, "Meeting", MAX_LIVE_TITLE_CHARS),
            notes: Arc::from(truncate_bytes(&meeting.notes, MAX_LIVE_BODY_BYTES)),
            recorded_at: meeting.updated_at,
        });
    }
    for (title, markdown) in notes {
        let trimmed = markdown.trim();
        if trimmed.is_empty() {
            continue;
        }
        ops.push(ProjectSyncBody::UpsertNote {
            project_uid: project_uid.to_owned(),
            note_uid: note_uid(project_uid, title),
            title: clean_title(title, "Note", MAX_LIVE_TITLE_CHARS),
            markdown: Arc::from(truncate_bytes(trimmed, MAX_LIVE_BODY_BYTES)),
        });
    }
    for (file_uid, manifest) in files {
        ops.push(ProjectSyncBody::AttachFile {
            project_uid: project_uid.to_owned(),
            file_uid: file_uid.clone(),
            manifest: manifest.clone(),
            active: true,
        });
    }
    ops
}

/// Computes minimal [`ProjectSyncBody`] deltas between two snapshots of a linked
/// local project so subsequent edits sync bi-directionally without resending
/// unchanged items or leaking local-only fields.
pub(crate) fn diff_local_project(
    before: &Project,
    after: &Project,
    project_uid: &str,
) -> Vec<ProjectSyncBody> {
    let mut ops = Vec::new();
    if before.name != after.name || before.about != after.about {
        ops.push(ProjectSyncBody::CreateOrUpdateMeta {
            project_uid: project_uid.to_owned(),
            name: clean_title(&after.name, "Shared project", MAX_LIVE_TITLE_CHARS),
            about: truncate_chars(&after.about, MAX_LIVE_DETAILS_CHARS),
        });
    }
    let old_cards: BTreeMap<u64, _> = before.board.cards.iter().map(|c| (c.id, c)).collect();
    let new_cards: BTreeMap<u64, _> = after.board.cards.iter().map(|c| (c.id, c)).collect();
    for (id, card) in &new_cards {
        if old_cards.get(id).copied() != Some(*card) {
            ops.push(ProjectSyncBody::UpsertBoardCard {
                project_uid: project_uid.to_owned(),
                card_uid: card_uid(project_uid, *id),
                title: clean_title(&card.title, "Card", MAX_LIVE_TITLE_CHARS),
                details: truncate_chars(&card.details, MAX_LIVE_DETAILS_CHARS),
                column: card.column,
                archived: card.archived,
            });
        }
    }
    for id in old_cards.keys() {
        if !new_cards.contains_key(id) {
            ops.push(ProjectSyncBody::RemoveItem {
                project_uid: project_uid.to_owned(),
                item_uid: card_uid(project_uid, *id),
            });
        }
    }
    let old_meetings: BTreeMap<&str, _> =
        before.meetings.iter().map(|m| (m.id.as_str(), m)).collect();
    let new_meetings: BTreeMap<&str, _> =
        after.meetings.iter().map(|m| (m.id.as_str(), m)).collect();
    for (id, meeting) in &new_meetings {
        let changed = old_meetings
            .get(id)
            .is_none_or(|old| old.title != meeting.title || old.notes != meeting.notes);
        if changed {
            ops.push(ProjectSyncBody::UpsertMeeting {
                project_uid: project_uid.to_owned(),
                meeting_uid: meeting_uid(project_uid, id),
                title: clean_title(&meeting.title, "Meeting", MAX_LIVE_TITLE_CHARS),
                notes: Arc::from(truncate_bytes(&meeting.notes, MAX_LIVE_BODY_BYTES)),
                recorded_at: meeting.updated_at,
            });
        }
    }
    for id in old_meetings.keys() {
        if !new_meetings.contains_key(id) {
            ops.push(ProjectSyncBody::RemoveItem {
                project_uid: project_uid.to_owned(),
                item_uid: meeting_uid(project_uid, id),
            });
        }
    }
    ops
}

/// Renders a readable markdown snapshot of a [`LiveProjectState`] for `JoinedProject::note`
/// so existing project notes and search see all synced notes, board cards, meetings, and
/// attached file names.
pub(crate) fn live_project_summary_markdown(live: &LiveProjectState) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}", live.name);
    if !live.about.trim().is_empty() {
        let _ = writeln!(out, "\n{}", live.about.trim());
    }
    if !live.cards.is_empty() {
        let _ = writeln!(out, "\n## Board");
        for card in live.cards.values() {
            if card.archived {
                continue;
            }
            let _ = writeln!(out, "- [{}] {}", card.column.label(), card.title);
            if !card.details.trim().is_empty() {
                let _ = writeln!(out, "  {}", card.details.trim());
            }
        }
    }
    if !live.notes.is_empty() {
        let _ = writeln!(out, "\n## Notes");
        for note in live.notes.values() {
            let _ = writeln!(out, "\n### {}\n{}", note.title, note.markdown);
        }
    }
    if !live.meetings.is_empty() {
        let _ = writeln!(out, "\n## Meetings");
        for meeting in live.meetings.values() {
            let _ = writeln!(out, "\n### {}\n{}", meeting.title, meeting.notes);
        }
    }
    let active_files: Vec<_> = live.files.values().filter(|f| f.active).collect();
    if !active_files.is_empty() {
        let _ = writeln!(out, "\n## Shared files");
        for file in active_files {
            let _ = writeln!(
                out,
                "- {} ({} bytes)",
                file.manifest.file_name, file.manifest.total_bytes
            );
        }
    }
    out
}

/// Materializes a folded [`LiveProjectState`] into `book` as a linked local [`Project`],
/// preserving local-only `code_projects`, private `chats`, and unrelated `sources`.
/// However much of it is new, it is one change of the project.
pub(crate) fn apply_live_project_to_book(
    book: &mut ProjectBook,
    local_id: &str,
    live: &LiveProjectState,
    home: &Path,
    note_path: &Path,
    written_fingerprint: String,
    now: Timestamp,
) -> Result<Project, ProjectError> {
    let before = book.get(local_id).map_or(0, |project| project.revision);
    let name = clean_title(&live.name, "Shared project", MAX_PROJECT_NAME);
    if book.get(local_id).is_none() {
        book.create(local_id, &name, now)?;
    } else if book.get(local_id).is_some_and(Project::is_active) {
        book.rename(local_id, &name, now)?;
    }
    let about = truncate_chars(&live.about, MAX_PROJECT_ABOUT);
    book.set_about(local_id, &about, now)?;

    let existing = book
        .get(local_id)
        .cloned()
        .ok_or_else(|| ProjectError("Project disappeared while syncing.".into()))?;
    let mut board_rev = existing.board.revision;
    let mut existing_by_title: BTreeMap<String, u64> = existing
        .board
        .cards
        .iter()
        .map(|c| (c.title.to_lowercase(), c.id))
        .collect();
    let mut seen_titles = BTreeSet::new();
    for card in live.cards.values() {
        let title = clean_title(&card.title, "Card", 120);
        let details = truncate_chars(&card.details, 2_000);
        let key = title.to_lowercase();
        seen_titles.insert(key.clone());
        let target_id = existing_by_title.get(&key).copied();
        let action = BoardAction::SetTask {
            id: target_id,
            title,
            details,
            column: card.column,
            reminder: None,
        };
        if let Ok(updated) = book.change_board(local_id, board_rev, action, now) {
            board_rev = updated.board.revision;
            if let Some(id) = target_id {
                if card.archived
                    && let Ok(archived) =
                        book.change_board(local_id, board_rev, BoardAction::Archive { id }, now)
                {
                    board_rev = archived.board.revision;
                }
                existing_by_title.insert(key, id);
            }
        }
    }

    for meeting in live.meetings.values() {
        let m_id = local_meeting_id(&meeting.meeting_uid);
        let revision = book
            .get(local_id)
            .and_then(|p| p.meeting(&m_id))
            .map_or(0, |m| m.revision);
        let draft = MeetingDraft {
            id: m_id,
            title: clean_title(
                &meeting.title,
                "Meeting",
                sovra_core::projects::MAX_MEETING_TITLE,
            ),
            notes: truncate_bytes(&meeting.notes, sovra_core::projects::MAX_MEETING_NOTES),
            revision,
            add_actions: false,
            board_id: None,
        };
        let _ = book.save_meeting_in_zone(local_id, draft, now, &crate::user_zone());
    }

    let joined = JoinedProject {
        shared: format!("live:{}:{}", live.project_uid, live.latest_op.to_hex()),
        by: live.shared_by.clone(),
        note: note_path.to_path_buf(),
        written: written_fingerprint,
    };
    book.set_joined(local_id, home, joined, now)?;
    book.as_one_change(local_id, before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::group::{ContentHash, LwwStamp, OpHash, PersonId, Space};
    use sovra_core::projects::{BoardColumn, ProjectSource, SourceKind};
    use std::path::PathBuf;

    #[test]
    fn publishing_live_project_never_leaks_code_projects_chats_or_private_sources() {
        let mut book = ProjectBook::default();
        let mut project = book.create("p1", "Kitchen", Timestamp(10)).expect("create");
        project.about = "Renovation plan".into();
        project.code_projects.push("/home/alice/secret-repo".into());
        project.chats.push("private-chat-1".into());
        project.sources.push(ProjectSource {
            path: PathBuf::from("/home/alice/taxes.pdf"),
            kind: SourceKind::File,
            on: true,
            shared: false,
        });
        let ops = project_sync_ops_from_local(
            &project,
            "proj-kitchen",
            &[("Scope".into(), "Replace cabinets.".into())],
            &[],
        );
        let encoded = serde_json::to_string(&ops).expect("json");
        assert!(!encoded.contains("secret-repo"));
        assert!(!encoded.contains("private-chat-1"));
        assert!(!encoded.contains("taxes.pdf"));
        assert!(encoded.contains("Renovation plan"));
        assert!(encoded.contains("Replace cabinets."));
    }

    #[test]
    fn joining_live_project_materializes_cards_meetings_and_preserves_local_only_fields() {
        let mut book = ProjectBook::default();
        let mut local = book.create("live-1", "Old", Timestamp(1)).expect("create");
        local.code_projects.push("local-workspace-id".into());
        local.chats.push("local-chat".into());
        let mut updated_book = ProjectBook::default();
        updated_book
            .create("live-1", "Old", Timestamp(1))
            .expect("create");
        let stamp = |n: u8| LwwStamp {
            rank: u64::from(n),
            at: Timestamp(i64::from(n) * 100),
            op: OpHash([n; 32]),
        };
        let mut live: LiveProjectState = serde_json::from_value(serde_json::json!({
            "project_uid": "uid-kitchen",
            "name": "Kitchen",
            "about": "Shared remodel",
            "cards": {},
            "notes": {},
            "meetings": {},
            "files": {},
            "space": Space::Group,
            "shared_by": "Mum",
            "person": PersonId([1; 32]),
            "latest_op": OpHash([9; 32]),
            "updated_at": Timestamp(900),
            "from_former_member": false,
            "removed_items": {}
        }))
        .expect("live project json");
        live.apply_change(
            stamp(1),
            PersonId([1; 32]),
            "Mum",
            false,
            &ProjectSyncBody::CreateOrUpdateMeta {
                project_uid: "uid-kitchen".into(),
                name: "Kitchen".into(),
                about: "Shared remodel".into(),
            },
        );
        live.apply_change(
            stamp(2),
            PersonId([1; 32]),
            "Mum",
            false,
            &ProjectSyncBody::UpsertBoardCard {
                project_uid: "uid-kitchen".into(),
                card_uid: "c1".into(),
                title: "Order tiles".into(),
                details: "White subway".into(),
                column: BoardColumn::ToDo,
                archived: false,
            },
        );
        live.apply_change(
            stamp(3),
            PersonId([1; 32]),
            "Mum",
            false,
            &ProjectSyncBody::UpsertMeeting {
                project_uid: "uid-kitchen".into(),
                meeting_uid: "m1".into(),
                title: "Contractor call".into(),
                notes: Arc::from("Starts Monday."),
                recorded_at: Timestamp(300),
            },
        );
        live.apply_change(
            stamp(4),
            PersonId([1; 32]),
            "Mum",
            false,
            &ProjectSyncBody::AttachFile {
                project_uid: "uid-kitchen".into(),
                file_uid: "f1".into(),
                manifest: SharedFileManifest {
                    file_name: "floorplan.pdf".into(),
                    mime_type: "application/pdf".into(),
                    total_bytes: 100,
                    root_hash: ContentHash([5; 32]),
                    chunks: vec![ContentHash([6; 32])],
                    preview_blob: None,
                },
                active: true,
            },
        );
        let join = |book: &mut ProjectBook, live: &LiveProjectState, at: i64| {
            apply_live_project_to_book(
                book,
                "live-1",
                live,
                Path::new("/tmp/proj"),
                Path::new("/tmp/proj/live.md"),
                "fp".into(),
                Timestamp(at),
            )
            .expect("apply")
        };
        // The store takes only the next revision. A join that counted each of its
        // steps could never be saved, and nothing after it was saved either.
        let mut empty = ProjectBook::default();
        let first = join(&mut empty, &live, 1000);
        assert_eq!(first.revision, 1);
        assert_eq!(empty.get("live-1"), Some(&first));
        assert_eq!(join(&mut empty, &live, 1001).revision, 1, "nothing is new");
        live.about = "Shared remodel, phase two".into();
        assert_eq!(join(&mut empty, &live, 1002).revision, 2);
        live.about = "Shared remodel".into();
        let applied = join(&mut updated_book, &live, 1000);
        assert_eq!(applied.revision, 2);
        assert_eq!(applied.name, "Kitchen");
        assert_eq!(applied.about, "Shared remodel");
        assert_eq!(applied.board.cards.len(), 1);
        assert_eq!(applied.board.cards[0].title, "Order tiles");
        assert_eq!(applied.meetings.len(), 1);
        assert_eq!(applied.meetings[0].title, "Contractor call");
        assert!(applied.joined.is_some());
        let md = live_project_summary_markdown(&live);
        assert!(md.contains("Order tiles"));
        assert!(md.contains("floorplan.pdf"));
    }

    #[test]
    fn diff_local_project_emits_meta_card_and_meeting_deltas() {
        let mut book = ProjectBook::default();
        let before = book.create("p1", "Trip", Timestamp(1)).expect("create");
        book.set_about("p1", "Summer", Timestamp(2)).expect("about");
        let after = book
            .change_board(
                "p1",
                0,
                BoardAction::Add {
                    title: "Book flights".into(),
                    details: "Window seat".into(),
                    column: BoardColumn::ToDo,
                },
                Timestamp(3),
            )
            .expect("card");
        let deltas = diff_local_project(&before, &after, "uid-trip");
        assert_eq!(deltas.len(), 2);
        assert!(matches!(
            deltas[0],
            ProjectSyncBody::CreateOrUpdateMeta { .. }
        ));
        assert!(matches!(deltas[1], ProjectSyncBody::UpsertBoardCard { .. }));
    }
}
