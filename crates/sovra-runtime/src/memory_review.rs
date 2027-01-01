//! Serialized, bounded user memory actions. Shutdown drains accepted edits.

use std::sync::Arc;

use async_channel::Sender;
use sovra_core::{
    Event, MemoryAction, MemoryCommand, MemoryDetail, MemoryError, MemoryEvent, MemoryReviewEvent,
    MemoryReviewResult, MemoryStore,
};

/// The number on an answer to a change no window asked for. Windows count their
/// own requests up from nought, so none takes it for its own, and every one
/// reads again what it shows.
const ASKED_ELSEWHERE: u64 = u64::MAX;

type Outcome = Result<MemoryReviewResult, MemoryError>;

struct Request {
    command: MemoryCommand,
    token: u64,
    /// Whoever waits for the answer besides the window.
    reply: Option<tokio::sync::oneshot::Sender<Outcome>>,
}

/// Saves, corrects and removes details for somebody who is not at the window.
/// Changes take their turn with the window's own, and the window is told.
#[derive(Clone)]
pub(crate) struct MemoryChanges(Sender<Request>);

/// Why a change was not made, or not seen to be made.
#[derive(Debug)]
pub(crate) enum NotChanged {
    /// Too many changes wait already. Nothing was done.
    Busy,
    /// Sovra is closing. Nobody knows whether it was done.
    Unknown,
    Refused(MemoryError),
}

impl MemoryChanges {
    pub(crate) async fn make(
        &self,
        action: MemoryAction,
    ) -> Result<sovra_core::FactId, NotChanged> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.0
            .try_send(Request {
                command: MemoryCommand {
                    request_id: ASKED_ELSEWHERE,
                    action,
                },
                token: 0,
                reply: Some(reply),
            })
            .map_err(|_| NotChanged::Busy)?;
        match answer.await.map_err(|_| NotChanged::Unknown)? {
            Ok(MemoryReviewResult::Changed(id)) => Ok(id),
            Ok(_) => Err(NotChanged::Unknown),
            Err(error) => Err(NotChanged::Refused(error)),
        }
    }
}

pub(crate) struct MemoryReviewRuntime {
    commands: Sender<Request>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
    semantics: Option<Arc<crate::memory_semantic::SemanticMemory>>,
}

impl MemoryReviewRuntime {
    pub(crate) fn start(
        store: Option<Arc<dyn MemoryStore>>,
        control: crate::remembering::MemoryControl,
        semantics: Option<Arc<crate::memory_semantic::SemanticMemory>>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (commands, receiver) = async_channel::bounded::<Request>(16);
        let output = events.clone();
        let semantic_service = semantics.clone();
        let task = handle.spawn(async move {
            while let Ok(Request {
                command,
                token,
                reply,
            }) = receiver.recv().await
            {
                let result = match &store {
                    Some(store) => {
                        execute(
                            store.as_ref(),
                            semantic_service.as_deref(),
                            command.action,
                            token,
                            &control,
                        )
                        .await
                    }
                    None => Err(MemoryError::Backend(
                        "Memory is unavailable in this session.".into(),
                    )),
                };
                if matches!(
                    result,
                    Ok(MemoryReviewResult::Changed(_) | MemoryReviewResult::SourceStopped(_))
                ) {
                    control.invalidate_recall();
                }
                let _ = output
                    .send(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
                        request_id: command.request_id,
                        result: match &result {
                            Ok(result) => Ok(result.clone()),
                            Err(error) => Err(error.to_string()),
                        },
                    })))
                    .await;
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
        });
        Self {
            commands,
            events,
            task,
            semantics,
        }
    }

    pub(crate) fn changes(&self) -> MemoryChanges {
        MemoryChanges(self.commands.clone())
    }

    pub(crate) fn send(&self, command: MemoryCommand) {
        let token = if matches!(command.action, MemoryAction::ConfigureSemantic(_)) {
            self.semantics
                .as_ref()
                .map_or(0, |service| service.revoke())
        } else {
            0
        };
        let request_id = command.request_id;
        let request = Request {
            command,
            token,
            reply: None,
        };
        if self.commands.try_send(request).is_err() {
            let _ = self
                .events
                .try_send(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
                    request_id,
                    result: Err("Too many memory requests. Wait briefly and retry.".into()),
                })));
        }
    }

    pub(crate) async fn stop(&mut self) {
        self.commands.close();
        let _ = (&mut self.task).await;
    }
}

impl Drop for MemoryReviewRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn execute(
    store: &dyn MemoryStore,
    semantics: Option<&crate::memory_semantic::SemanticMemory>,
    action: MemoryAction,
    token: u64,
    control: &crate::remembering::MemoryControl,
) -> Result<MemoryReviewResult, MemoryError> {
    match action {
        MemoryAction::ConfigureSemantic(target) => {
            let service = semantics.ok_or_else(|| {
                MemoryError::Backend("Set up a search helper in Models first.".into())
            })?;
            service
                .configure(target, token)
                .await
                .map(MemoryReviewResult::Semantics)
        }
        MemoryAction::ListSources(query) => store
            .list_memory_sources(query)
            .await
            .map(MemoryReviewResult::Sources),
        MemoryAction::ListSubjects(query) => store
            .list_memory_subjects(query)
            .await
            .map(MemoryReviewResult::Subjects),
        MemoryAction::List(query) => store
            .list_memories(query)
            .await
            .map(MemoryReviewResult::Page),
        MemoryAction::StopSource(id) => {
            store.stop_memory_source(&id, crate::now()).await?;
            Ok(MemoryReviewResult::SourceStopped(id))
        }
        MemoryAction::InspectSource(id) => store
            .review_memory_source(&id)
            .await
            .map(MemoryReviewResult::Source),
        MemoryAction::Inspect(id) => {
            let fact = store.memory_fact(&id).await?;
            let source = match &fact.source {
                Some(id) => Some(store.episode(id).await?),
                None => None,
            };
            Ok(MemoryReviewResult::Detail(Box::new(MemoryDetail {
                neighborhood: store.memory_connections(&id).await?,
                fact,
                source,
            })))
        }
        MemoryAction::Correct(correction) => store
            .correct_memory(correction)
            .await
            .map(MemoryReviewResult::Changed),
        MemoryAction::Remember(note) => {
            note.validate()?;
            store
                .remember_note(note)
                .await
                .map(MemoryReviewResult::Changed)
        }
        MemoryAction::RetryFailed => {
            if !control.enabled() {
                return Err(MemoryError::InvalidInput(
                    "Turn on remembering before retrying messages.".into(),
                ));
            }
            let retried = store.retry_failed_memories().await?;
            // The retried messages are due now, not at the worker's next look.
            control.work_added();
            Ok(MemoryReviewResult::Retried(retried))
        }
        MemoryAction::StopUsing(id) => {
            store.stop_memory(&id, super::now()).await?;
            Ok(MemoryReviewResult::Changed(id))
        }
        MemoryAction::Remove(id) => {
            store.remove_memory(&id, super::now()).await?;
            Ok(MemoryReviewResult::Changed(id))
        }
        MemoryAction::KeepSameDetails(links) => {
            store.keep_same_details(&links).await?;
            Ok(MemoryReviewResult::VersionLinked)
        }
    }
}
