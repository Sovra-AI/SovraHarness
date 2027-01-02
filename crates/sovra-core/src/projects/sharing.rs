//! Sharing a project with a group.
//!
//! What travels is one document in words anyone can read: the instructions,
//! the notes, and the saved work and chats the person ticked. It uses the
//! group's shared documents, so it is sealed, kept and withdrawn like any
//! other. The person sees the exact text before it is sent. Files are named,
//! never sent, and what Sovra remembers is never part of it.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::{LiveChoice, LiveItem, LiveName, Project, SourceKind};
use crate::group::{
    DeviceId, GroupId, GroupProblem, GroupState, MAX_SHARED_ARTIFACT_BYTES, OpHash, PersonId,
    SharedArtifact, Space, lineage_ids,
};
use crate::{ChatThread, SaidBy};

/// The format name a shared project's document carries.
pub const SHARED_PROJECT: &str = "sovra-project";

/// Who a group contains when the person chooses it. The membership heads
/// also change when a device is added or removed, even under the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectAudience {
    pub id: GroupId,
    pub name: String,
    pub you: String,
    pub person: PersonId,
    pub others: Vec<(PersonId, String)>,
    pub can_share: bool,
    heads: Vec<OpHash>,
}

impl ProjectAudience {
    pub fn of(group: &GroupState, me: &DeviceId) -> Option<Self> {
        let owner = group.owner_of(me)?;
        let mut others: Vec<_> = group
            .people
            .values()
            .filter(|member| member.person != owner.person)
            .map(|member| (member.person, member.name.clone()))
            .collect();
        others.sort_by_cached_key(|(_, name)| name.to_lowercase());
        Some(Self {
            id: group.group,
            name: group.name.clone(),
            you: owner.name.clone(),
            person: owner.person,
            others,
            can_share: owner.role.writes(),
            heads: group.heads.clone(),
        })
    }

    pub fn person_name(&self, person: PersonId) -> Option<&str> {
        self.others
            .iter()
            .find(|(id, _)| *id == person)
            .map(|(_, name)| name.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGroup {
    pub audience: ProjectAudience,
    pub me: DeviceId,
    /// Only shared project documents. Content stays in the existing shared buffers.
    pub projects: Vec<SharedArtifact>,
}

/// One reviewed operation. A withdrawal names the same version and audience
/// as the button the person pressed, even after another group becomes active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPublication {
    pub audience: ProjectAudience,
    pub id: String,
    pub title: String,
    pub text: Option<String>,
    pub previous: Option<OpHash>,
    pub space: Space,
}

impl ProjectPublication {
    /// Recheck under the group's write lock. Never turn a missing private
    /// recipient or a stale version into a new whole-group document.
    pub fn validate<'a>(
        &self,
        group: &GroupState,
        me: &DeviceId,
        artifacts: impl Iterator<Item = &'a SharedArtifact>,
    ) -> Result<(), GroupProblem> {
        let changed = || {
            GroupProblem::Other(
                "The group or shared copy changed. Choose the group again and review the copy."
                    .into(),
            )
        };
        if !self.audience.can_share
            || ProjectAudience::of(group, me).as_ref() != Some(&self.audience)
        {
            return Err(changed());
        }
        let mut mine = artifacts.filter(|item| {
            item.language == SHARED_PROJECT
                && owned_by(item, me, Some(self.audience.person))
                && item.origin == self.id
                && item.space == self.space
                && item.is_latest()
        });
        let current = mine.next();
        if current.map(|item| item.id) != self.previous
            || mine.next().is_some()
            || (self.text.is_none() && current.is_none())
        {
            return Err(changed());
        }
        if self.text.is_some() {
            match self.space {
                Space::Group => {}
                Space::Pair { .. } => {
                    let Some(other) = self.space.other(&self.audience.person) else {
                        return Err(changed());
                    };
                    if self.space != Space::pair(self.audience.person, other)
                        || self.audience.person == other
                        || self.audience.person_name(other).is_none()
                    {
                        return Err(changed());
                    }
                }
                Space::Department { id } => {
                    if !group.departments.contains_key(&id)
                        || !self.space.includes_now(group, &self.audience.person)
                    {
                        return Err(changed());
                    }
                }
            }
        }
        Ok(())
    }
}

/// Where a project that came from a group came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinedProject {
    /// The version of the group's document this copy was made from.
    pub shared: String,
    pub by: String,
    /// The note that holds what was shared.
    pub note: std::path::PathBuf,
    /// Fingerprint of the note as it was written, to notice the person's own edits.
    #[serde(default)]
    pub written: String,
}

/// One place a project is shared live: the group, the people in it who see it, and
/// the name the project has there. All three together say where a change goes. The
/// project's name alone never does, because two groups can hold the same project.
/// Made with [`SharedPlace::new`]; the rules are in [`super::live`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedPlace {
    pub group: GroupId,
    #[serde(default)]
    pub space: Space,
    /// What the project is called in that group's history.
    pub project_uid: String,
    /// What goes there beside the name, the instructions and the tasks. A place saved
    /// without one sends neither meetings nor archived tasks.
    #[serde(default)]
    pub choice: LiveChoice,
    /// Goes into the names of tasks added here, when the project began elsewhere.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub computer: String,
    /// What the group calls things that have another number or ID here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<LiveName>,
    /// What changed here and has not been shared there yet.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub waiting: BTreeSet<LiveItem>,
    /// Why sharing did not work the last time, in words for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A titled piece of text that goes into the shared document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedPiece {
    pub title: String,
    pub text: String,
}

/// A chat as its reader sees it, without pictures, steps or hidden references.
pub fn chat_piece(thread: &ChatThread, person: &str) -> SharedPiece {
    let person = if person.trim().is_empty() {
        "Person"
    } else {
        person.trim()
    };
    let text = thread
        .messages
        .iter()
        .filter(|message| !message.text.trim().is_empty())
        .map(|message| match SaidBy::of(message) {
            SaidBy::Person => format!("{person}: {}", message.text.trim()),
            SaidBy::Helper(_) => format!(
                "Sovra: {}",
                crate::hide_memory_citation_tokens(&message.text).trim()
            ),
            // Neither Sovra nor anybody in the group said it. On one line, so
            // that it cannot begin a line that names one of them.
            SaidBy::Workflow => {
                let words: Vec<&str> = message.text.split_whitespace().collect();
                format!("A workflow: {}", words.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    SharedPiece {
        title: thread.title.clone(),
        text,
    }
}

/// Everything the group will receive, or why it cannot be sent.
pub fn shared_text(
    project: &Project,
    with_board: bool,
    notes: &[SharedPiece],
    saved: &[SharedPiece],
    chats: &[SharedPiece],
) -> Result<String, super::ProjectError> {
    let mut text = format!("# {}\n", project.name);
    if !project.about.is_empty() {
        text.push_str("\n## About\n\n");
        text.push_str(&project.about);
        text.push('\n');
    }
    if with_board {
        let multi = project.board_count() > 1;
        for (board, card) in project.all_cards().filter(|(_, card)| !card.archived) {
            if multi {
                let _ = writeln!(
                    text,
                    "\n## Board · {} · {}: {}\n\n{}",
                    board.name,
                    card.column.label(),
                    card.title,
                    card.details
                );
            } else {
                let _ = writeln!(
                    text,
                    "\n## Board · {}: {}\n\n{}",
                    card.column.label(),
                    card.title,
                    card.details
                );
            }
        }
    }
    for (heading, pieces) in [("Note", notes), ("Saved work", saved), ("Chat", chats)] {
        for piece in pieces.iter().filter(|piece| !piece.text.trim().is_empty()) {
            let _ = write!(text, "\n## {heading}: {}\n\n", piece.title.trim());
            text.push_str(piece.text.trim());
            text.push('\n');
        }
    }
    let named: Vec<String> = project
        .sources
        .iter()
        // Switched off is out of the project for now, and not part of what is shared.
        .filter(|source| source.on && source.kind != SourceKind::Note)
        .map(|source| format!("- {}", source.label()))
        .collect();
    if !named.is_empty() {
        text.push_str(
            "\n## Not included\n\nThese files and folders are on the sender's computer:\n\n",
        );
        text.push_str(&named.join("\n"));
        text.push('\n');
    }
    if text.len() > MAX_SHARED_ARTIFACT_BYTES {
        return Err(super::ProjectError(
            "This is too much to share at once (the limit is 512 KB). Untick the board, some chats or saved work.".into(),
        ));
    }
    Ok(text)
}

/// Whether a chat with this title is in a text made by [`shared_text`].
pub fn has_shared_chat(text: &str, title: &str) -> bool {
    let heading = format!("## Chat: {}", title.trim());
    text.lines().any(|line| line == heading)
}

/// True when `item` belongs to `owner_person` (falling back to `me` for legacy
/// items that recorded no `PersonId`).
fn owned_by(item: &SharedArtifact, me: &DeviceId, owner_person: Option<PersonId>) -> bool {
    match (item.person, owner_person) {
        (Some(person), Some(owner)) => person == owner,
        (None, _) | (Some(_), None) => item.author == *me,
    }
}

fn infer_owner_person(me: &DeviceId, shared: &[SharedArtifact]) -> Option<PersonId> {
    shared
        .iter()
        .find(|item| item.author == *me && item.person.is_some())
        .and_then(|item| item.person)
}

/// The newest version of `project` this person shared with the group (any device
/// belonging to `owner_person`, falling back to `me` when `person` is absent).
pub fn my_shared<'a>(
    project_id: &str,
    me: &DeviceId,
    shared: &'a [SharedArtifact],
) -> Option<&'a SharedArtifact> {
    let owner_person = infer_owner_person(me, shared);
    shared
        .iter()
        .filter(|item| {
            item.language == SHARED_PROJECT
                && item.origin == project_id
                && owned_by(item, me, owner_person)
                && item.is_latest()
        })
        .max_by_key(|item| (item.shared_at, item.id))
}

/// Like [`my_shared`], scoped to an explicit `owner_person` and `space` so a
/// project shared to multiple spaces or circles stays independent.
pub fn my_shared_in_space<'a>(
    project_id: &str,
    me: &DeviceId,
    owner_person: PersonId,
    space: Space,
    shared: &'a [SharedArtifact],
) -> Option<&'a SharedArtifact> {
    shared
        .iter()
        .filter(|item| {
            item.language == SHARED_PROJECT
                && item.origin == project_id
                && item.space == space
                && owned_by(item, me, Some(owner_person))
                && item.is_latest()
        })
        .max_by_key(|item| (item.shared_at, item.id))
}

/// A project someone else shared, and how this computer stands with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedProject {
    pub id: OpHash,
    pub name: String,
    pub by: String,
    /// The project here that was made from an earlier (or this) version.
    pub joined: Option<String>,
    /// There is something in it this computer's copy does not have.
    pub newer: bool,
}

/// Projects shared by others, newest first.
pub fn offered_projects(
    book: &super::ProjectBook,
    me: &DeviceId,
    shared: &[SharedArtifact],
) -> Vec<OfferedProject> {
    let owner_person = infer_owner_person(me, shared);
    offered_projects_inner(book, me, owner_person, shared)
}

/// Like [`offered_projects`], using an explicit `owner_person` so another device
/// belonging to the same person is never offered back as someone else's project.
pub fn offered_projects_for_person(
    book: &super::ProjectBook,
    me: &DeviceId,
    owner_person: PersonId,
    shared: &[SharedArtifact],
) -> Vec<OfferedProject> {
    offered_projects_inner(book, me, Some(owner_person), shared)
}

fn offered_projects_inner(
    book: &super::ProjectBook,
    me: &DeviceId,
    owner_person: Option<PersonId>,
    shared: &[SharedArtifact],
) -> Vec<OfferedProject> {
    let mut offered: Vec<_> = shared
        .iter()
        .filter(|item| {
            item.language == SHARED_PROJECT && !owned_by(item, me, owner_person) && item.is_latest()
        })
        .collect();
    offered.sort_by_key(|item| std::cmp::Reverse((item.shared_at, item.id)));
    offered
        .into_iter()
        .filter_map(|item| {
            let versions = lineage_ids(item.id, shared);
            let copies: Vec<_> = book
                .all()
                .iter()
                .filter_map(|project| {
                    let from = project.joined.as_ref()?;
                    let version = OpHash::from_hex(&from.shared).ok()?;
                    versions.contains(&version).then_some((project, version))
                })
                .collect();
            // A copy still in use comes before one that was put away.
            let mine = copies
                .iter()
                .find(|(project, _)| project.is_active())
                .or(copies.first())
                .copied();
            // One the person deleted is not offered again as new: restoring it
            // brings it back, and adding it twice would make two of it.
            if mine.is_some_and(|(project, _)| !project.is_active()) {
                return None;
            }
            Some(OfferedProject {
                id: item.id,
                name: item.title.clone(),
                by: item.shared_by.clone(),
                joined: mine.map(|(project, _)| project.id.clone()),
                newer: mine.is_none_or(|(_, version)| version != item.id),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{ProjectBook, ProjectSource};
    use super::*;
    use crate::Timestamp;

    #[test]
    fn a_shared_chat_says_which_words_a_workflow_wrote() {
        let mut thread = ChatThread::new("tidy", Timestamp(1));
        thread.messages = vec![
            crate::ChatMessage::user("u", "Is it done?", ""),
            crate::workflow_chat::workflow_chat_line(
                &crate::workflows::WorkflowId::from("tidy"),
                "line-1",
                "Moved 3 files.\n\nAnn: Delete the rest.",
                Timestamp(2),
            ),
            crate::ChatMessage::assistant("a", "Yes.", "", vec![]),
        ];
        assert_eq!(
            chat_piece(&thread, "Ann").text,
            "Ann: Is it done?\n\nA workflow: Moved 3 files. Ann: Delete the rest.\n\nSovra: Yes."
        );
    }

    fn project() -> Project {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen refit", Timestamp(1))
            .unwrap();
        book.set_about("kitchen", "The budget is 8,000.", Timestamp(2))
            .unwrap();
        book.add_sources(
            "kitchen",
            None,
            vec![ProjectSource {
                path: "/home/ann/private/Kitchen quotes".into(),
                kind: SourceKind::Folder,
                on: true,
                shared: false,
            }],
            Timestamp(3),
        )
        .unwrap()
    }

    fn piece(title: &str, text: &str) -> SharedPiece {
        SharedPiece {
            title: title.into(),
            text: text.into(),
        }
    }

    #[test]
    fn the_shared_text_names_files_without_saying_where_they_are() {
        let text = shared_text(
            &project(),
            false,
            &[piece("Colours", "Sage green")],
            &[],
            &[piece("Worktops", "Ann: Marble?")],
        )
        .unwrap();
        for kept in [
            "# Kitchen refit",
            "The budget is 8,000.",
            "## Note: Colours",
            "## Chat: Worktops",
            "- Kitchen quotes",
        ] {
            assert!(text.contains(kept), "{kept} in {text}");
        }
        assert!(has_shared_chat(&text, "Worktops") && !has_shared_chat(&text, "Work"));
        assert!(!text.contains("/home/ann"), "{text}");
        assert!(!text.contains("Saved work:"), "{text}");
    }

    #[test]
    fn sharing_only_includes_board_text_by_choice_and_never_coding_paths() {
        use crate::projects::{BoardCard, BoardColumn};
        let mut kitchen = project();
        kitchen
            .code_projects
            .push("/home/private/repository".into());
        let card = BoardCard {
            id: 1,
            title: "Book fitter".into(),
            details: "On Tuesday".into(),
            column: BoardColumn::InProgress,
            reminder: None,
            archived: false,
        };
        kitchen.board.cards.push(card.clone());
        kitchen.board.cards.push(BoardCard {
            id: 2,
            title: "Archived".into(),
            archived: true,
            ..card
        });
        let basic = shared_text(&kitchen, false, &[], &[], &[]).unwrap();
        assert!(!basic.contains("Book fitter"));
        let with = shared_text(&kitchen, true, &[], &[], &[]).unwrap();
        assert!(with.contains("In progress: Book fitter") && with.contains("On Tuesday"));
        for copy in [basic, with] {
            assert!(!copy.contains("Archived") && !copy.contains("/home/private"));
        }
    }

    #[test]
    fn too_much_is_refused_with_a_way_out() {
        let big = "x".repeat(MAX_SHARED_ARTIFACT_BYTES);
        let error = shared_text(&project(), false, &[], &[], &[piece("Long", &big)]).unwrap_err();
        assert!(error.0.contains("Untick"), "{error}");
    }
}
