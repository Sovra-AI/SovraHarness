//! Desktop and paired phones submit the same revision-checked edit. The owner
//! of the project write queue persists notes and cards before acknowledging.
use super::{
    CHANGED_ELSEWHERE, NOT_OPEN, Project, ProjectBook, ProjectEvent, ProjectsRuntime, Saved,
    Shared, open, save,
};
use sovra_core::projects::MeetingDraft;
use std::sync::{Arc, Weak};
use tokio::sync::{OwnedMutexGuard, oneshot};

#[derive(Clone)]
pub(crate) struct Meetings(Arc<Shared>);

pub(super) enum Write {
    Project(Box<Project>),
    Meeting(Pending),
}

pub(super) struct Pending {
    project: String,
    draft: MeetingDraft,
    reply: oneshot::Sender<Result<(Project, usize), String>>,
    // A stalled queue must not block other edits after the caller times out.
    order: Weak<OwnedMutexGuard<()>>,
}

impl ProjectsRuntime {
    pub(crate) fn meetings(&self) -> Meetings {
        Meetings(self.shared.clone())
    }
}

impl Meetings {
    pub(crate) async fn book(&self) -> Result<Arc<ProjectBook>, String> {
        self.0.gate.book().await
    }

    pub(crate) async fn save(
        &self,
        project: String,
        draft: MeetingDraft,
    ) -> Result<(Project, usize), String> {
        let _ = self.book().await?;
        let (reply, answer) = oneshot::channel();
        let order = Arc::new(self.0.telling.clone().lock_owned().await);
        let pending = Pending {
            project,
            draft,
            reply,
            order: Arc::downgrade(&order),
        };
        self.0
            .saves
            .try_send(Write::Meeting(pending))
            .map_err(|_| NOT_OPEN.to_owned())?;
        tokio::time::timeout(std::time::Duration::from_secs(8), answer)
            .await
            .map_err(|_| {
                "Saving took too long. Check the meeting and retry with these notes.".to_owned()
            })?
            .map_err(|_| CHANGED_ELSEWHERE.to_owned())?
    }
}

impl Pending {
    pub(super) async fn complete(self, shared: &Shared) {
        // Once persistence starts, keep the lock through publication even
        // if the phone disconnects while the store is writing.
        let Some(_order) = self.order.upgrade() else {
            return;
        };
        let result = Self::persist(shared, &self.project, self.draft).await;
        let _ = self.reply.send(result);
    }

    async fn persist(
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
        if let Some(store) = shared.services.store.as_ref() {
            match save(store.as_ref(), &saved).await {
                Saved::Yes => {}
                Saved::Conflict => {
                    shared.gate.publish(None);
                    open(shared, store.as_ref()).await;
                    return Err(sovra_core::projects::STALE_MEETING.into());
                }
                Saved::Later => {
                    return Err(
                        "Couldn’t save the meeting. Your draft is still here. Try again.".into(),
                    );
                }
            }
        }
        shared.gate.publish(Some(next));
        shared
            .say(ProjectEvent::Changed(Box::new(saved.clone())))
            .await;
        Ok((saved, added))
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
    });
    let draft = MeetingDraft {
        id: "m1".into(),
        title: "Review".into(),
        notes: "Action: Check".into(),
        revision: 0,
        add_actions: true,
    };
    let result = Meetings(shared.clone()).save("test".into(), draft).await;
    assert!(result.unwrap_err().contains("too long"));
    assert_eq!(queue.len(), 1);
    assert!(shared.telling.try_lock().is_ok());
}
