//! Keeps the count of what each session changed up to date: when it is asked for,
//! when the session's turn ends, after its work is saved or brought into the
//! project, and during a turn after a step changed a file (at most once every
//! settle gap). What the numbers mean is decided in `sovra_core::code::changes`; the
//! git calls are in [`super::git::changes`].

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use sovra_core::code::changes::due;
use sovra_core::code::{CodeEvent, board};
use sovra_core::{Event, Timestamp};

use super::{Actor, git};

/// One read under way.
struct Read {
    task: tokio::task::JoinHandle<()>,
    /// The person asked for it, so its failure is told.
    asked: bool,
}

/// The reads of what each session changed: at most one under way per session.
#[derive(Default)]
pub(super) struct Reads {
    running: HashMap<String, Read>,
    /// When each session's latest read started.
    started: HashMap<String, Timestamp>,
    /// Sessions where a step changed a file since their last read started.
    settling: BTreeSet<String>,
}

impl Reads {
    pub(super) fn stop_all(&mut self) {
        for (_, read) in self.running.drain() {
            read.task.abort();
        }
        self.settling.clear();
    }

    /// A step changed a file and its session's count is yet to be read again.
    pub(super) fn settling(&self) -> bool {
        !self.settling.is_empty()
    }

    fn under_way(&self, session_id: &str) -> Option<&Read> {
        self.running
            .get(session_id)
            .filter(|read| !read.task.is_finished())
    }

    /// Whether a read asked for at `now` would only repeat one that is about to
    /// answer: one under way that started less than the settle gap ago, and whose
    /// failure would be told to whoever is asking now.
    fn answers_soon(&self, session_id: &str, asked: bool, now: Timestamp) -> bool {
        self.under_way(session_id)
            .is_some_and(|read| read.asked || !asked)
            && !due(self.started.get(session_id).copied(), now)
    }

    /// The settling sessions whose next read may start at `now`: none read in the
    /// settle gap, and none still under way (a slow read is let finish; starting
    /// over on every edit would never answer).
    fn settled(&self, now: Timestamp) -> Vec<String> {
        self.settling
            .iter()
            .filter(|id| self.under_way(id).is_none() && due(self.started.get(*id).copied(), now))
            .cloned()
            .collect()
    }

    fn forget(&mut self, session_id: &str) {
        if let Some(read) = self.running.remove(session_id) {
            read.task.abort();
        }
        self.started.remove(session_id);
        self.settling.remove(session_id);
    }
}

/// Counts what the session in `folder` changed, as the events that say so.
/// `project` is the project's own folder when the session works in a copy of it.
/// When git cannot say, what was counted before is no longer known to be true and
/// the session goes back to not looked at ([`CodeEvent::ChangesUnread`]). The
/// reason is told only when the person `asked`: a read Sovra started by itself
/// must not put an error on a page nobody was looking at.
pub(super) async fn count(
    session_id: String,
    folder: &Path,
    project: Option<&Path>,
    asked: bool,
) -> Vec<CodeEvent> {
    match git::changes::changes(folder, project).await {
        Ok(read) => vec![CodeEvent::Changes {
            session_id,
            against: read.against,
            files: read.files,
            more: read.more,
            unsaved: read.unsaved,
        }],
        Err(message) => {
            tracing::debug!(error = %message, asked, "a session's changes could not be counted");
            let unread = CodeEvent::ChangesUnread {
                session_id: session_id.clone(),
            };
            if asked {
                vec![
                    unread,
                    CodeEvent::GitFailed {
                        session_id,
                        message,
                    },
                ]
            } else {
                vec![unread]
            }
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
    /// nothing for a session that is gone. A newer read replaces one under way
    /// (the folder may have changed since it started, and only the latest answer
    /// is wanted), except one the person asked for moments after another: that
    /// one's answer is theirs, so a page that asks often never starts git twice
    /// over, nor stops a slow read before it can answer.
    pub(super) fn read_changes(&mut self, session_id: &str, asked: bool) {
        let Some(session) = self.book.sessions.iter().find(|s| s.id == session_id) else {
            self.changes.forget(session_id);
            return;
        };
        let now = crate::now();
        if asked && self.changes.answers_soon(session_id, asked, now) {
            return;
        }
        let folder = PathBuf::from(&session.folder);
        let project = project_of_copy(session);
        let events = self.events.clone();
        let id = session_id.to_owned();
        let task = self.spawner.spawn(async move {
            for event in count(id, &folder, project.as_deref(), asked).await {
                let _ = events.send(Event::Code(event)).await;
            }
        });
        self.changes.settling.remove(session_id);
        self.changes.started.insert(session_id.to_owned(), now);
        let read = Read { task, asked };
        if let Some(earlier) = self.changes.running.insert(session_id.to_owned(), read) {
            earlier.task.abort();
        }
    }

    /// Counts again for the sessions where a step changed a file, each at most
    /// once every settle gap, so the counts follow a long turn without a read for
    /// every edit in a run of them. The end of the turn reads once more whatever
    /// this did.
    pub(super) fn settle_changes(&mut self) {
        self.changes.settling.extend(self.events.take_edited());
        for session_id in self.changes.settled(crate::now()) {
            self.read_changes(&session_id, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(asked: bool, finished: bool) -> Read {
        let spawner = tokio::runtime::Handle::current();
        let task = if finished {
            spawner.spawn(async {})
        } else {
            spawner.spawn(std::future::pending::<()>())
        };
        Read { task, asked }
    }

    async fn reads(asked: bool, finished: bool, started: i64) -> Reads {
        let mut reads = Reads::default();
        reads.running.insert("a".into(), read(asked, finished));
        reads.started.insert("a".into(), Timestamp(started));
        reads.settling.insert("a".into());
        // Lets a task that has nothing to do end.
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        reads
    }

    #[tokio::test]
    async fn asking_again_at_once_waits_for_the_read_under_way() {
        let young = reads(true, false, 10_000).await;
        assert!(young.answers_soon("a", true, Timestamp(11_000)));
        assert!(
            !young.answers_soon("a", true, Timestamp(13_000)),
            "the folder may have changed since: read again"
        );
        assert!(!young.answers_soon("b", true, Timestamp(11_000)));

        // One Sovra started would not tell the person why it failed.
        let quiet = reads(false, false, 10_000).await;
        assert!(!quiet.answers_soon("a", true, Timestamp(11_000)));
        assert!(quiet.answers_soon("a", false, Timestamp(11_000)));

        // One that has answered has no more to say: asking reads again.
        let over = reads(true, true, 10_000).await;
        assert!(!over.answers_soon("a", true, Timestamp(11_000)));
    }

    #[tokio::test]
    async fn a_settling_session_is_read_once_in_the_gap_and_never_over_a_read() {
        let over = reads(false, true, 10_000).await;
        assert_eq!(over.settled(Timestamp(12_999)), Vec::<String>::new());
        assert_eq!(over.settled(Timestamp(13_000)), ["a"]);

        let slow = reads(false, false, 10_000).await;
        assert_eq!(
            slow.settled(Timestamp(60_000)),
            Vec::<String>::new(),
            "a read still under way is let finish"
        );
        assert!(slow.settling(), "and the session is looked at again later");

        let mut never = Reads::default();
        never.settling.insert("new".into());
        assert_eq!(never.settled(Timestamp(5)), ["new"]);
        never.stop_all();
        assert!(!never.settling());
    }
}
