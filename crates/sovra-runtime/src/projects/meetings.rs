//! Desktop and paired phones submit the same revision-checked edit. The owner
//! of the project write queue persists notes and cards before acknowledging.
use super::{
    CHANGED_ELSEWHERE, NOT_OPEN, Project, ProjectBook, ProjectEvent, ProjectsRuntime, Saved,
    Shared, open, save,
};
use sovra_core::group::GroupId;
use sovra_core::projects::{MeetingDraft, NoteRequest};
use std::sync::{Arc, Weak};
use tokio::sync::{OwnedMutexGuard, oneshot};

#[derive(Clone)]
pub(crate) struct Meetings(pub(super) Arc<Shared>);

pub(super) enum Write {
    Project(Box<Project>),
    Edit(Pending),
}

pub(super) struct Pending {
    project: String,
    edit: Edit,
    // A stalled queue must not block other edits after the caller times out.
    order: Weak<OwnedMutexGuard<()>>,
}

enum Edit {
    Link {
        link: super::phone::Link,
        reply: oneshot::Sender<Result<u64, String>>,
    },
    Meeting {
        draft: MeetingDraft,
        reply: oneshot::Sender<Result<(Project, usize), String>>,
    },
    BoardMutate {
        action: sovra_core::remote_control::PhoneBoardAction,
        reply: oneshot::Sender<Result<Project, String>>,
    },
    Chat {
        chat: String,
        seen: Box<Project>,
        request: NoteRequest,
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// The project is this group's from now on.
    ForGroup {
        group: GroupId,
        reply: oneshot::Sender<Result<(), String>>,
    },
}

/// How long a message waits for its project to be written down as its group's. It is
/// answered without the group's notes when that takes longer.
const FOR_GROUP: std::time::Duration = std::time::Duration::from_secs(3);

impl ProjectsRuntime {
    pub(crate) fn meetings(&self) -> Meetings {
        Meetings(self.shared.clone())
    }
}

impl Meetings {
    #[cfg(test)]
    pub(crate) fn for_test(root: &std::path::Path, book: ProjectBook) -> Self {
        let (commands, _) = async_channel::unbounded();
        let (events, _) = async_channel::unbounded();
        let (saves, _) = async_channel::unbounded();
        let gate = super::ProjectGate::default();
        gate.set(book);
        Self(Arc::new(Shared {
            gate,
            services: super::Services {
                store: None,
                index: None,
                index_commands: None,
                commands,
                directory: Some(root.to_owned()),
            },
            events,
            saves,
            writing: std::sync::Mutex::new(()),
            telling: Arc::new(tokio::sync::Mutex::new(())),
            asked: std::sync::atomic::AtomicBool::new(true),
            wake: tokio::sync::Notify::new(),
            unshared: tokio::sync::Notify::new(),
        }))
    }

    pub(crate) async fn link(
        &self,
        project: String,
        link: super::phone::Link,
    ) -> Result<u64, String> {
        self.0
            .enqueue(project, |reply| Edit::Link { link, reply })
            .await
    }

    pub(crate) async fn book(&self) -> Result<Arc<ProjectBook>, String> {
        self.0.gate.book().await
    }

    pub(crate) fn directory(&self) -> Option<std::path::PathBuf> {
        self.0.services.directory.clone()
    }

    pub(crate) async fn note_text(
        &self,
        project: &Project,
        source: &sovra_core::projects::ProjectSource,
    ) -> Result<String, String> {
        self.0.note_text(project, source).await
    }

    pub(crate) async fn list_recordings(
        &self,
        only_project: Option<&str>,
    ) -> Result<(Vec<sovra_core::projects::SavedRecording>, Option<String>), String> {
        let book = self.book().await?;
        let Some(root) = self.directory() else {
            return Ok((Vec::new(), None));
        };
        let scope = only_project.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            super::recording::library::scan_scoped(&root, &book, scope.as_deref())
        })
        .await
        .map_err(|_| "Could not list recordings right now.".to_owned())
    }

    pub(crate) fn open_recording(
        &self,
        project_id: &str,
        name: &str,
    ) -> Result<
        (
            std::fs::File,
            sovra_core::projects::RecordingSource,
            u64,
            std::path::PathBuf,
        ),
        String,
    > {
        let root = self
            .0
            .services
            .directory
            .as_deref()
            .ok_or("Recordings are unavailable on this computer.")?;
        super::recording::library::open_media_file(root, project_id, name)
    }

    pub(crate) async fn save(
        &self,
        project: String,
        draft: MeetingDraft,
    ) -> Result<(Project, usize), String> {
        self.0
            .enqueue(project, |reply| Edit::Meeting { draft, reply })
            .await
    }

    /// Writes down that `project` is for `group`, and comes back once that is saved. It
    /// goes through the one queue of changes, so of two groups at once the first is
    /// kept and the second refused.
    pub(crate) async fn set_for_group(
        &self,
        project: String,
        group: GroupId,
    ) -> Result<(), String> {
        let saving = (self.0).enqueue(project, |reply| Edit::ForGroup { group, reply });
        tokio::time::timeout(FOR_GROUP, saving)
            .await
            .map_err(|_| "The project could not be saved in time.".to_owned())?
    }

    pub(crate) async fn mutate_board(
        &self,
        project: String,
        action: sovra_core::remote_control::PhoneBoardAction,
    ) -> Result<Project, String> {
        self.0
            .enqueue(project, |reply| Edit::BoardMutate { action, reply })
            .await
    }
}

impl Shared {
    pub(super) async fn edit_from_chat(
        &self,
        chat: String,
        project: &Project,
        request: NoteRequest,
    ) -> Result<String, String> {
        self.enqueue(project.id.clone(), |reply| Edit::Chat {
            chat,
            seen: Box::new(project.clone()),
            request,
            reply,
        })
        .await
    }

    async fn enqueue<T>(
        &self,
        project: String,
        make: impl FnOnce(oneshot::Sender<Result<T, String>>) -> Edit,
    ) -> Result<T, String> {
        let _ = self.gate.book().await?;
        let (reply, answer) = oneshot::channel();
        let order = Arc::new(self.telling.clone().lock_owned().await);
        let pending = Pending {
            project,
            edit: make(reply),
            order: Arc::downgrade(&order),
        };
        self.saves
            .try_send(Write::Edit(pending))
            .map_err(|_| NOT_OPEN.to_owned())?;
        tokio::time::timeout(std::time::Duration::from_secs(8), answer)
            .await
            .map_err(|_| super::phone::OUTCOME_UNKNOWN.to_owned())?
            .map_err(|_| CHANGED_ELSEWHERE.to_owned())?
    }
}

impl Pending {
    pub(super) async fn complete(self, shared: &Arc<Shared>) {
        // Once persistence starts, keep the lock through publication even
        // if the phone disconnects while the store is writing.
        let Some(_order) = self.order.upgrade() else {
            return;
        };
        match self.edit {
            Edit::Link { link, reply } => {
                let _ = reply.send(link.apply(shared, &self.project).await);
            }
            Edit::Meeting { draft, reply } => {
                let result = Self::persist(shared, &self.project, draft).await;
                let _ = reply.send(result);
            }
            Edit::BoardMutate { action, reply } => {
                let result = Self::persist_board(shared, &self.project, action).await;
                let _ = reply.send(result);
            }
            Edit::Chat {
                chat,
                seen,
                request,
                reply,
            } => {
                let result = shared
                    .write_chat_note(&self.project, &chat, &seen, request)
                    .await;
                let _ = reply.send(result);
            }
            Edit::ForGroup { group, reply } => {
                let _ = reply.send(Self::persist_group(shared, &self.project, group).await);
            }
        }
    }

    async fn persist_group(shared: &Shared, id: &str, group: GroupId) -> Result<(), String> {
        let current = shared.gate.book().await?;
        let mut next = (*current).clone();
        match next.set_for_group(id, group, crate::now()) {
            // It was known, and every earlier change in this queue is saved.
            Ok(None) => Ok(()),
            Ok(Some(saved)) => Self::publish(shared, next, &saved).await,
            Err(error) => Err(error.0),
        }
    }

    pub(super) async fn persist(
        shared: &Shared,
        id: &str,
        draft: MeetingDraft,
    ) -> Result<(Project, usize), String> {
        let current = shared.gate.book().await?;
        let mut next = (*current).clone();
        let meeting_id = draft.id.clone();
        let previous = current.get(id);
        let count = |p: &Project| p.meeting(&meeting_id).map_or(0, |m| m.actions.len());
        let saved = next
            .save_meeting_in_zone(id, draft, crate::now(), &crate::user_zone())
            .map_err(|e| e.0)?;
        if previous == Some(&saved) {
            return Ok((saved, 0));
        }
        let added = count(&saved).saturating_sub(previous.map_or(0, count));
        Self::publish(shared, next, &saved).await.map_err(|msg| {
            if msg == CHANGED_ELSEWHERE {
                sovra_core::projects::STALE_MEETING.into()
            } else {
                msg
            }
        })?;
        Ok((saved, added))
    }

    pub(super) async fn persist_board(
        shared: &Shared,
        id: &str,
        action: sovra_core::remote_control::PhoneBoardAction,
    ) -> Result<Project, String> {
        use sovra_core::remote_control::PhoneBoardAction;
        let current = shared.gate.book().await?;
        let mut next = (*current).clone();
        let previous = current.get(id);
        let now = crate::now();
        let saved = match action {
            PhoneBoardAction::CreateBoard {
                board_id,
                name,
                color_index,
            } => next.create_board(id, &board_id, &name, color_index, now),
            PhoneBoardAction::RenameBoard {
                board_id,
                name,
                color_index,
            } => next.rename_board(id, &board_id, &name, color_index, now),
            PhoneBoardAction::DeleteBoard { board_id } => next.delete_board(id, &board_id, now),
            PhoneBoardAction::EditCard {
                board_id,
                revision,
                card_id,
                title,
                details,
                reminder,
            } => {
                let column = next
                    .get(id)
                    .and_then(|p| p.board_by_id(&board_id))
                    .and_then(|b| b.cards.iter().find(|c| c.id == card_id && !c.archived))
                    .map(|c| c.column)
                    .ok_or_else(|| {
                        "That task is no longer here. Check the board and try again.".to_owned()
                    })?;
                next.change_board_in(
                    id,
                    Some(&board_id),
                    revision,
                    sovra_core::projects::BoardAction::SetTask {
                        id: Some(card_id),
                        title,
                        details,
                        column,
                        reminder,
                    },
                    now,
                )
            }
            PhoneBoardAction::MoveCardToBoard {
                from_board,
                revision,
                card_id,
                to_board,
                column,
            } => {
                next.move_card_to_board(id, &from_board, revision, card_id, &to_board, column, now)
            }
            other => {
                let (board_id, revision, core_action) = other
                    .to_board_action()
                    .ok_or_else(|| "Unsupported board action.".to_owned())?;
                next.change_board_in(id, Some(board_id), revision, core_action, now)
            }
        }
        .map_err(|e| e.0)?;
        if previous == Some(&saved) {
            return Ok(saved);
        }
        Self::publish(shared, next, &saved).await.map_err(|msg| {
            if msg == CHANGED_ELSEWHERE {
                "The board changed. Check its latest tasks before trying again.".into()
            } else {
                msg
            }
        })?;
        Ok(saved)
    }

    pub(super) async fn publish(
        shared: &Shared,
        mut next: ProjectBook,
        saved: &Project,
    ) -> Result<(), String> {
        // A change from a phone or a chat is shared like one made in the window.
        let marked =
            (shared.gate.current()).and_then(|book| next.mark_unshared(book.get(&saved.id)?));
        let saved = marked.as_ref().unwrap_or(saved);
        if let Some(store) = shared.services.store.as_ref() {
            match save(store.as_ref(), saved).await {
                Saved::Yes => {}
                Saved::Conflict => {
                    shared.gate.publish(None);
                    open(shared, store.as_ref()).await;
                    return Err(CHANGED_ELSEWHERE.into());
                }
                Saved::Later => {
                    return Err(
                        "Couldn’t save this project change. Check the project and try again."
                            .into(),
                    );
                }
            }
        }
        shared.gate.publish(Some(next));
        if marked.is_some() {
            shared.unshared.notify_one();
        }
        shared
            .say(ProjectEvent::Changed(Box::new(saved.clone())))
            .await;
        Ok(())
    }
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn a_timed_out_meeting_in_a_stalled_queue_releases_the_project_lock() {
    let (saves, queue) = async_channel::unbounded();
    let shared = Arc::new(Shared {
        gate: super::ProjectGate::default(),
        services: super::Services {
            store: None,
            index: None,
            index_commands: None,
            commands: async_channel::unbounded().0,
            directory: None,
        },
        events: async_channel::unbounded().0,
        saves,
        writing: std::sync::Mutex::new(()),
        telling: Arc::default(),
        asked: std::sync::atomic::AtomicBool::new(false),
        wake: tokio::sync::Notify::new(),
        unshared: tokio::sync::Notify::new(),
    });
    let draft = MeetingDraft {
        id: "m1".into(),
        title: "Review".into(),
        notes: "Action: Check".into(),
        revision: 0,
        add_actions: true,
        board_id: None,
    };
    let result = Meetings(shared.clone()).save("test".into(), draft).await;
    assert!(result.unwrap_err().contains("too long"));
    assert_eq!(queue.len(), 1);
    assert!(shared.telling.try_lock().is_ok());
}
