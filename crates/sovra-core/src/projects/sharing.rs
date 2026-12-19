//! Sharing a project with a group.
//!
//! What travels is one document in words anyone can read: the instructions,
//! the notes, and the saved work and chats the person ticked. It uses the
//! group's shared documents, so it is sealed, kept and withdrawn like any
//! other. The person sees the exact text before it is sent. Files are named,
//! never sent, and what Sovra remembers is never part of it.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::{Project, SourceKind};
use crate::ChatThread;
use crate::agui::MessageRole;
use crate::group::{DeviceId, MAX_SHARED_ARTIFACT_BYTES, OpHash, SharedArtifact, lineage_ids};

/// The format name a shared project's document carries.
pub const SHARED_PROJECT: &str = "sovra-project";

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
        .map(|message| match message.role {
            MessageRole::User => format!("{person}: {}", message.text.trim()),
            MessageRole::Assistant => format!(
                "Sovra: {}",
                crate::hide_memory_citation_tokens(&message.text).trim()
            ),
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
            "This is too much to share at once (the limit is 512 KB). Untick some chats or saved work.".into(),
        ));
    }
    Ok(text)
}

/// Whether a chat with this title is in a text made by [`shared_text`].
pub fn has_shared_chat(text: &str, title: &str) -> bool {
    let heading = format!("## Chat: {}", title.trim());
    text.lines().any(|line| line == heading)
}

/// The newest version of `project` this computer shared with the group.
pub fn my_shared<'a>(
    project_id: &str,
    me: &DeviceId,
    shared: &'a [SharedArtifact],
) -> Option<&'a SharedArtifact> {
    shared
        .iter()
        .filter(|item| {
            item.language == SHARED_PROJECT
                && item.origin == project_id
                && item.author == *me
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
    let mut offered: Vec<_> = shared
        .iter()
        .filter(|item| item.language == SHARED_PROJECT && item.author != *me && item.is_latest())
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
    fn too_much_is_refused_with_a_way_out() {
        let big = "x".repeat(MAX_SHARED_ARTIFACT_BYTES);
        let error = shared_text(&project(), &[], &[], &[piece("Long", &big)]).unwrap_err();
        assert!(error.0.contains("Untick"), "{error}");
    }
}
