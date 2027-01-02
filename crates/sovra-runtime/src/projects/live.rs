//! Carries changes of live projects to exactly the places they are shared with.
//!
//! Every change of a project is saved together with what of it still has to be shared
//! (`ProjectBook::mark_unshared`). One task here works that off. What a group took is
//! crossed out; what it did not take stays, with the reason, until it goes through.

use std::sync::Arc;
use std::time::Duration;

use sovra_core::file_index::IndexCommand;
use sovra_core::group::{GroupProblem, LiveProjectState};
use sovra_core::projects::{Project, ProjectBook, ProjectError, SharedPlace, live, note_file_name};

use super::{ProjectsRuntime, Shared, fingerprint, reason};
use crate::groups::GroupRuntime;
use crate::groups::live_projects::{GroupsNow, LiveShare, Membership};
use crate::projects_sync::{CopyNote, apply_live_project_to_book, live_project_summary_markdown};

/// How long changes wait for groups to open after Sovra starts before the person is told.
const GROUPS_WAIT: Duration = Duration::from_secs(20);
const GROUPS_CLOSED: &str =
    "Groups isn't ready on this computer. Open Groups to see why, then try again.";

pub(crate) struct LiveSharing {
    shared: Arc<Shared>,
    groups: GroupRuntime,
    /// One at a time, so a share and the changes after it keep their order.
    publishing: tokio::sync::Mutex<()>,
}

impl ProjectsRuntime {
    /// Starts sharing changes of live projects with the groups of this computer.
    pub(crate) fn share_live(&mut self, groups: GroupRuntime) {
        let sharing = Arc::new(LiveSharing {
            shared: self.shared.clone(),
            groups,
            publishing: tokio::sync::Mutex::new(()),
        });
        self.live = Some(sharing.clone());
        self.jobs.spawn_on(sharing.run(), &self.handle);
    }

    /// Shares a project live, or changes what goes to a place it is shared with.
    pub(crate) async fn share(&self, share: LiveShare) -> Result<(), GroupProblem> {
        match &self.live {
            Some(sharing) => sharing.share(share).await,
            None => Err(GroupProblem::Other(GROUPS_CLOSED.into())),
        }
    }

    /// Copies what is shared at `place` into this computer's projects, or brings the
    /// copy up to date.
    pub(crate) async fn join_live(&self, place: SharedPlace) -> Result<(), String> {
        match &self.live {
            Some(sharing) => sharing.join(place).await,
            None => Err(GROUPS_CLOSED.into()),
        }
    }
}

impl LiveSharing {
    async fn run(self: Arc<Self>) {
        let mut now = self.groups.now();
        let mut book = self.shared.gate.0.subscribe();
        loop {
            if book.wait_for(Option::is_some).await.is_err() {
                return;
            }
            let _ =
                tokio::time::timeout(GROUPS_WAIT, now.wait_for(|now| *now != GroupsNow::Starting))
                    .await;
            let open = matches!(*now.borrow_and_update(), GroupsNow::Open(_));
            self.work_off(open).await;
            tokio::select! {
                () = self.shared.unshared.notified() => {}
                changed = now.changed() => if changed.is_err() {
                    // Groups are closing, and nothing can be shared without them.
                    return;
                }
            }
        }
    }

    /// Shares everything that waits, wherever that is possible now.
    async fn work_off(&self, open: bool) {
        let _one = self.publishing.lock().await;
        if open {
            self.place_older_copies().await;
        }
        let Some(book) = self.shared.gate.current() else {
            return;
        };
        for project in book.all().iter().filter(|project| project.is_active()) {
            for place in &project.shared_places {
                // Saved before a second group was refused. The page says why nothing goes.
                let refused = project.cannot_take(place.group).is_some();
                if open && self.groups.membership(&place.group).await == Membership::Out {
                    self.write(|book| {
                        book.forget_shared_group(&project.id, place.group, crate::now())
                    })
                    .await;
                } else if !place.waiting.is_empty() && !refused {
                    self.share_waiting(&project.id, place, open).await;
                }
            }
        }
    }

    async fn share_waiting(&self, id: &str, place: &SharedPlace, open: bool) {
        // As it is now: it may have changed while another place was busy.
        let Some(book) = self.shared.gate.current() else {
            return;
        };
        let Some(project) = book.get(id) else { return };
        let Some(place) = project.place(place) else {
            return;
        };
        let taken = if open {
            let there = self.groups.live_project(place).await;
            let changes = live::changes(project, place, &place.waiting, there.as_ref());
            (self.groups.publish_live_project(place, changes, None)).await
        } else {
            Err(GroupProblem::Other(GROUPS_CLOSED.into()))
        };
        match taken {
            Ok(()) => {
                self.write(|book| book.set_shared(place, project, crate::now()))
                    .await;
            }
            Err(problem) => {
                tracing::debug!(problem = problem.message(), "a live change was not shared");
                self.write(|book| book.set_not_shared(id, place, problem.message(), crate::now()))
                    .await;
            }
        }
    }

    /// Copies added by an older Sovra did not say which group they came from. For a live
    /// one its ID does: it was made from the group and the project's name there. For a
    /// one-time copy it is the group that has the document.
    async fn place_older_copies(&self) {
        let Some(book) = self.shared.gate.current() else {
            return;
        };
        for project in book.all().iter().filter(|project| project.is_active()) {
            if let Some(document) = project.copied_from_unknown() {
                if let Some((group, space)) = self.groups.document_place(&document).await {
                    self.write(|book| {
                        book.set_copied_from(&project.id, group, space, crate::now())
                    })
                    .await;
                }
                continue;
            }
            let Some(uid) = project.unplaced_uid() else {
                continue;
            };
            let held = self.groups.live_places(uid).await;
            let Some((place, there)) = live::exact_place(project, held.iter().map(|(p, _)| p))
                .and_then(|exact| held.iter().find(|(place, _)| place.same(exact)))
            else {
                continue;
            };
            let mut place = place.clone();
            place.computer = self.groups.computer_in(&place.group).unwrap_or_default();
            live::name_by_title(&mut place, project, there);
            self.write(|book| book.set_found_place(&project.id, place, crate::now()))
                .await;
        }
    }

    async fn share(&self, share: LiveShare) -> Result<(), GroupProblem> {
        let refuse = |words: &str| Err(GroupProblem::Other(words.to_owned()));
        let _one = self.publishing.lock().await;
        let group = match share.group {
            Some(group) => group,
            None => match self.groups.only_group().await {
                Some(group) => group,
                None => return refuse("Choose which group to share this project with."),
            },
        };
        let Some(computer) = self.groups.computer_in(&group) else {
            return refuse("This computer isn't in that group any more.");
        };
        // Until this is over the project stays as it was read through, and nothing else
        // can make it a project for another group.
        let _in_order = self.shared.telling.lock().await;
        let book = (self.shared.gate.book().await).map_err(GroupProblem::Other)?;
        let Some(project) = (book.get(&share.project_id)).filter(|project| project.is_active())
        else {
            return refuse("This project is no longer here.");
        };
        // Before anything is sent: what one group wrote is in it, and would go along.
        if let Some(why) = project.not_for(group) {
            return refuse(why.words());
        }
        if (share.reviewed).is_some_and(|revision| revision != project.revision) {
            return refuse(
                "This project just changed. Check what will be sent, then press Share again.",
            );
        }
        let before = project.place_in(&group, &share.space);
        let mut place = before.map_or_else(
            || project.new_place(group, share.space, &computer),
            Clone::clone,
        );
        place.choice = share.choice;
        let there = self.groups.live_project(&place).await;
        let items = live::newly_shared(project, before, share.choice, there.as_ref());
        let changes = live::changes(project, &place, &items, there.as_ref());
        self.groups
            .publish_live_project(&place, changes, share.request_id)
            .await?;
        // Only now: a place the group did not accept would get every later change.
        if !self
            .write_in_order(|book| book.start_sharing(project, place, crate::now()))
            .await
        {
            let words = "The group has this project now, but later changes stay here. Share it again to send those too.";
            self.shared.failed(Some(&project.id), words.into()).await;
        }
        self.shared.unshared.notify_one();
        Ok(())
    }

    async fn join(&self, mut place: SharedPlace) -> Result<(), String> {
        let _one = self.publishing.lock().await;
        let Some(there) = self.groups.live_project(&place).await else {
            return Err("That live project isn't synced yet.".into());
        };
        place.computer = self.groups.computer_in(&place.group).unwrap_or_default();
        self.place_older_copies().await;
        let book = self.shared.gate.book().await?;
        let id = book.id_for_copy(&place);
        let known = book.get(&id);
        if known.is_some_and(|project| !project.is_active()) {
            return Err(
                "This project was deleted. Restore it under Recently deleted first.".into(),
            );
        }
        if let Some(why) = known.and_then(|project| project.cannot_take(place.group)) {
            return Err(why.words().into());
        }
        // A project that began here has no note that says what somebody else shared.
        let note = if known.is_some_and(|project| project.joined.is_none()) {
            None
        } else {
            Some(self.write_note(&id, known, &there).await?)
        };
        let home = note.as_ref().map(|note| note.home.clone());
        let in_order = self.shared.telling.lock().await;
        let changed = self.shared.apply_from_group(|book| {
            apply_live_project_to_book(book, &id, &there, place, note, crate::now())
                .map(|project| vec![project])
        })?;
        self.shared.report_change(Some(&id), Ok(changed)).await;
        drop(in_order);
        if let Some(home) = home
            && let Some(index) = &self.shared.services.index_commands
        {
            let _ = index.send(IndexCommand::AddRoot { path: home }).await;
        }
        Ok(())
    }

    /// Puts what the group shared into the copy's own note, for its chats to read.
    async fn write_note(
        &self,
        id: &str,
        known: Option<&Project>,
        there: &LiveProjectState,
    ) -> Result<CopyNote, String> {
        let home = self.shared.home(id)?;
        let path = known
            .and_then(|project| project.joined.as_ref())
            .map(|joined| joined.note.clone())
            .filter(|note| note.parent() == Some(home.as_path()))
            .unwrap_or_else(|| home.join(note_file_name(&format!("Live - {}", there.name))));
        let words = live_project_summary_markdown(there);
        let written = fingerprint(words.as_bytes());
        let target = path.clone();
        tokio::task::spawn_blocking(move || std::fs::write(&target, words))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| reason(&error))?;
        Ok(CopyNote {
            home,
            path,
            written,
        })
    }

    /// Writes down how sharing went. Whether the project was there to write it on.
    async fn write(
        &self,
        change: impl FnOnce(&mut ProjectBook) -> Result<Project, ProjectError>,
    ) -> bool {
        let _in_order = self.shared.telling.lock().await;
        self.write_in_order(change).await
    }

    /// As [`LiveSharing::write`], for whoever holds the order already.
    async fn write_in_order(
        &self,
        change: impl FnOnce(&mut ProjectBook) -> Result<Project, ProjectError>,
    ) -> bool {
        match self.shared.apply(|book| change(book).map(|p| vec![p])) {
            Ok(changed) => self.shared.report_change(None, Ok(changed)).await,
            Err(problem) => {
                tracing::debug!(%problem, "a live project changed while it was shared");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::Timestamp;
    use sovra_core::group::{GroupId, Space};
    use sovra_core::projects::LiveItem;

    use super::*;
    use crate::projects::Meetings;

    /// Regression: the one who shares a change was woken before the change could be read.
    /// On a busy computer it then found nothing and slept, and the change stayed here.
    #[tokio::test]
    async fn nobody_is_woken_before_the_change_can_be_read() {
        let mut book = ProjectBook::default();
        book.create("garden", "Garden", Timestamp(1)).unwrap();
        let place = SharedPlace::new(GroupId([3; 32]), Space::Group, "garden");
        book.add_shared_place("garden", place, Timestamp(2))
            .unwrap();
        let shared = Meetings::for_test(std::path::Path::new("/unused"), book).0;

        // Nothing new can be published while somebody reads.
        let reading = shared.gate.0.borrow();
        let changing = std::thread::spawn({
            let shared = shared.clone();
            move || {
                shared.apply(|book| Ok(vec![book.set_about("garden", "Roses", Timestamp(3))?]))
            }
        });
        let soon = Duration::from_millis(200);
        let early = tokio::time::timeout(soon, shared.unshared.notified()).await;
        assert!(early.is_err(), "woken while the book is still the old one");
        drop(reading);
        changing.join().unwrap().unwrap();
        tokio::time::timeout(soon, shared.unshared.notified())
            .await
            .expect("woken once the change is there");
        let book = shared.gate.current().unwrap();
        let place = &book.get("garden").unwrap().shared_places[0];
        assert!(place.waiting.contains(&LiveItem::About));
    }
}
