//! Keeps the count of what each session changed up to date: when it is asked for,
//! when the session's turn ends, and after its work is saved or brought into the
//! project. What the numbers mean is decided in `sovra_core::code::changes`; the
//! git calls are in [`super::git::changes`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sovra_core::Event;
use sovra_core::code::{CodeEvent, board};

use super::{Actor, git};

/// The read under way for each session. A newer request replaces it: the folder
/// may have changed since it started, and only the latest answer is wanted.
#[derive(Default)]
pub(super) struct Reads(HashMap<String, tokio::task::JoinHandle<()>>);

impl Reads {
    pub(super) fn stop_all(&mut self) {
        for (_, read) in self.0.drain() {
            read.abort();
        }
    }
}

/// Counts what the session in `folder` changed, as the event that says so.
/// `project` is the project's own folder when the session works in a copy of it.
/// A failure is told only when the person `asked`: a read Sovra started by itself
/// must not put an error on a page nobody was looking at.
pub(super) async fn count(
    session_id: String,
    folder: &Path,
    project: Option<&Path>,
    asked: bool,
) -> Option<CodeEvent> {
    match git::changes::changes(folder, project).await {
        Ok(read) => Some(CodeEvent::Changes {
            session_id,
            against: read.against,
            files: read.files,
            more: read.more,
            unsaved: read.unsaved,
        }),
        Err(message) if asked => Some(CodeEvent::GitFailed {
            session_id,
            message,
        }),
        Err(error) => {
            tracing::debug!(%error, "a session's changes could not be counted");
            None
        }
    }
}

/// The project folder of a session that works in its own copy of it.
pub(super) fn project_of_copy(session: &sovra_core::code::CodeSessionSummary) -> Option<PathBuf> {
    let project = board::project_of(session);
    (project != session.folder).then(|| PathBuf::from(project))
}

impl Actor {
    /// Counts a session's changes off the actor, as git status is read. Does
    /// nothing for a session that is gone.
    pub(super) fn read_changes(&mut self, session_id: &str, asked: bool) {
        let Some(session) = self.book.sessions.iter().find(|s| s.id == session_id) else {
            return;
        };
        let folder = PathBuf::from(&session.folder);
        let project = project_of_copy(session);
        let events = self.events.clone();
        let id = session_id.to_owned();
        let read = self.spawner.spawn(async move {
            if let Some(event) = count(id, &folder, project.as_deref(), asked).await {
                let _ = events.send(Event::Code(event)).await;
            }
        });
        if let Some(earlier) = self.changes.0.insert(session_id.to_owned(), read) {
            earlier.abort();
        }
    }
}
