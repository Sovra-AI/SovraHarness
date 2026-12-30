//! The names workflows have under `/`.
//!
//! The desk gives them, because it is the only writer of what is kept with a workflow, and
//! tells the skills which workflows have one. The skills tell the desk which names are
//! theirs: a skill always wins, also one that comes later.

use std::collections::BTreeSet;
use std::sync::Arc;

use sovra_core::skills::{Naming, Shortcuts, Standing, WorkflowSkill, name_workflows};
use sovra_core::workflow_desk::{InUse, starts_by_itself, version_in_use};
use sovra_core::workflows::{DefinitionHash, WorkflowId, sentences};
use tokio::sync::watch;

use super::{Worker, read_working};

/// How many deleted workflows are remembered while Sovra is open, so that their name says
/// that they are gone.
const DELETED_REMEMBERED: usize = 50;

/// The desk's end of what it and the skills tell each other.
pub(crate) struct ShortcutLink {
    /// Every name and alias of a skill, once they have been read.
    taken: watch::Receiver<Option<BTreeSet<String>>>,
    shown: watch::Sender<Arc<Vec<WorkflowSkill>>>,
}

impl ShortcutLink {
    /// The two ends.
    pub(crate) fn pair() -> (crate::skills::Shortcuts, Self) {
        let (told, taken) = watch::channel(None);
        let (shown, workflows) = watch::channel(Arc::default());
        (
            crate::skills::Shortcuts {
                taken: told,
                workflows,
            },
            Self { taken, shown },
        )
    }

    /// Waits until the skills' names are others. Never, once there are no skills any more.
    pub(super) async fn others_taken(&mut self) {
        if self.taken.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// What a workflow that was put to use says of itself. It is read again only when it
/// became another one.
pub(super) struct Read {
    of: InUse,
    /// The workflow as it is now, which is what its name runs.
    now: Option<DefinitionHash>,
    /// The title it was last put to use with. A name does not follow a title while it is
    /// being typed.
    title: String,
    by_itself: bool,
    does: Vec<String>,
    more: usize,
    /// Why it cannot be run, when it cannot even be read.
    broken: Option<String>,
}

impl Worker {
    /// Gives every workflow that was ever put to use its name, and tells the skills when
    /// anything they show has changed. It looks at all of them, so it does so only when
    /// something may have changed.
    pub(super) async fn name_shortcuts(&mut self) {
        let others = self.shortcuts.taken.has_changed().unwrap_or(false);
        if !self.names_in_doubt && !others {
            return;
        }
        self.names_in_doubt = true;
        let Some(taken) = self.shortcuts.taken.borrow_and_update().clone() else {
            return;
        };
        // Tried again at the next message; whoever asked for the list was told.
        if self.load().await.is_err() {
            return;
        }
        let all_read = self.read_what_is_named().await;
        let changed = self.changed_names(&taken);
        let settled = changed.is_empty();
        for (id, shortcuts) in changed {
            self.keep_name(&id, shortcuts).await;
        }
        // One that could not be read is tried again at the next message.
        self.names_in_doubt = !(all_read && settled);
        let mut now = self.shown_workflows();
        let here: BTreeSet<WorkflowId> = now.iter().map(|workflow| workflow.id.clone()).collect();
        self.shortcuts.shown.send_if_modified(|shown| {
            let gone = shown
                .iter()
                .filter(|before| !here.contains(&before.id))
                .map(|before| WorkflowSkill {
                    standing: Standing::Deleted,
                    ..before.clone()
                });
            let gone: Vec<_> = gone.collect();
            let over = gone.len().saturating_sub(DELETED_REMEMBERED);
            now.extend(gone.into_iter().skip(over));
            let news = **shown != now;
            if news {
                tracing::debug!(workflows = now.len(), "the workflows' shortcuts changed");
                *shown = Arc::new(std::mem::take(&mut now));
            }
            news
        });
    }

    /// Reads the workflows that became others since they were last read. `false` when one
    /// of them could not be.
    async fn read_what_is_named(&mut self) -> bool {
        let unread: Vec<(WorkflowId, InUse, Option<DefinitionHash>)> = self
            .entries
            .iter()
            .flatten()
            .filter_map(|(id, entry)| Some((id, entry.record.in_use.as_ref()?, entry.row.hash)))
            .filter(|(id, in_use, now)| {
                self.read
                    .get(*id)
                    .is_none_or(|read| read.of != **in_use || read.now != *now)
            })
            .map(|(id, in_use, now)| (id.clone(), in_use.clone(), now))
            .collect();
        let mut all_read = true;
        for (id, of, now) in unread {
            let Ok(artifact) = self.saved(&id).await else {
                all_read = false;
                continue;
            };
            let Ok(entry) = self.entry(&id) else {
                all_read = false;
                continue;
            };
            let title = match version_in_use(&id, &entry.record, &artifact.versions) {
                Ok(Some(version)) => version.definition.title,
                Ok(None) | Err(_) => entry.row.title.clone(),
            };
            let mut read = Read {
                of,
                now,
                title,
                by_itself: false,
                does: Vec::new(),
                more: 0,
                broken: None,
            };
            match read_working(&id, &artifact) {
                Ok(working) => {
                    let all = sentences(&working, &self.catalogue, &crate::user_zone());
                    (read.does, read.more) = WorkflowSkill::sentences(&all);
                    read.by_itself = starts_by_itself(&working);
                }
                Err(why) => read.broken = Some(why),
            }
            self.read.insert(id, read);
        }
        all_read
    }

    fn changed_names(&self, taken: &BTreeSet<String>) -> Vec<(WorkflowId, Shortcuts)> {
        let named: Vec<Naming<'_>> = self
            .entries
            .iter()
            .flatten()
            .filter_map(|(id, entry)| {
                Some(Naming {
                    id,
                    title: &self.read.get(id)?.title,
                    created_at: entry.row.created_at,
                    shortcuts: &entry.record.shortcuts,
                })
            })
            .collect();
        name_workflows(&named, taken)
    }

    async fn keep_name(&mut self, id: &WorkflowId, shortcuts: Shortcuts) {
        let Ok(entry) = self.entry(id) else {
            return;
        };
        let mut record = entry.record.clone();
        record.shortcuts.clone_from(&shortcuts);
        if self.write_record(id, record).await.is_err()
            && let Ok(entry) = self.entry(id)
        {
            // It was logged. The name holds until Sovra closes, and is saved with the
            // next change of this record.
            entry.record.shortcuts = shortcuts;
        }
    }

    /// The workflows with a name, as the skills show them.
    fn shown_workflows(&self) -> Vec<WorkflowSkill> {
        self.entries
            .iter()
            .flatten()
            .filter_map(|(id, entry)| {
                let read = self.read.get(id)?;
                let shortcuts = &entry.record.shortcuts;
                Some(WorkflowSkill {
                    id: id.clone(),
                    name: shortcuts.now.as_ref()?.name.clone(),
                    former: shortcuts
                        .before
                        .iter()
                        .map(|before| before.name.clone())
                        .collect(),
                    // Two of one name are told apart as they are in the list.
                    title: self.titles.called(id, &read.title),
                    version: read.now.unwrap_or(read.of.hash),
                    standing: match &read.broken {
                        Some(why) => Standing::CannotRun(why.clone()),
                        None => Standing::On,
                    },
                    by_itself: read.by_itself,
                    does: read.does.clone(),
                    more: read.more,
                })
            })
            .collect()
    }
}
