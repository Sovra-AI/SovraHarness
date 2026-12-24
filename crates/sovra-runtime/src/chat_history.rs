//! One ordered owner for chat snapshots, soft deletion and reload barriers.

use std::sync::Arc;

use async_channel::Sender;
use sovra_core::workflow_chat::{is_workflow_chat, keep_workflow_lines, workflow_line_events};
use sovra_core::{ChatThread, Event, MemoryStore, Timestamp};

enum Action {
    Load,
    Save(Box<ChatThread>),
    Delete { session: String, at: Timestamp },
    Say(Box<Say>),
}

/// One line to add to a conversation that Sovra itself writes into, such as a
/// workflow's own chat.
struct Say {
    /// The conversation as it is made when this line is its first. Its id
    /// says which conversation the line goes into.
    first: ChatThread,
    /// The line. Its id is its key: a line whose id is already in the
    /// conversation is not added a second time.
    line: sovra_core::ChatMessage,
    at: Timestamp,
    heard: tokio::sync::oneshot::Sender<Result<Said, NotSaid>>,
}

/// What became of a line that was to be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    Added,
    /// A line with this key was already there. Nothing was changed.
    AlreadyThere,
}

/// Why a line was not added, or may not have been.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotSaid {
    /// Chats are kept nowhere on this computer right now. Nothing was changed.
    NowhereToKeep,
    /// The conversation could not be read. Nothing was changed.
    CouldNotOpen,
    /// The conversation was written and the store did not confirm it.
    NotConfirmed,
}

/// Adds lines to conversations through the one ordered owner of saved chats,
/// so a line never races a snapshot of the same conversation.
#[derive(Clone)]
pub(crate) struct ChatLines {
    commands: Sender<Action>,
}

impl ChatLines {
    /// Asks for `line` to be added to the conversation `first` names. When
    /// that conversation is not saved yet it starts as `first`; when it is,
    /// the saved one is kept as it is and only the line is added. `None`
    /// means chats have stopped and nothing was taken in.
    pub(crate) fn say(
        &self,
        first: ChatThread,
        line: sovra_core::ChatMessage,
        at: Timestamp,
    ) -> Option<tokio::sync::oneshot::Receiver<Result<Said, NotSaid>>> {
        let (heard, hears) = tokio::sync::oneshot::channel();
        self.commands
            .try_send(Action::Say(Box::new(Say {
                first,
                line,
                at,
                heard,
            })))
            .ok()
            .map(|()| hears)
    }
}

/// Adds one line to its conversation, once, and says what an open window is
/// to be sent about it.
async fn say(
    store: Option<&Arc<dyn MemoryStore>>,
    say: &Say,
) -> Result<(Said, Vec<Event>), NotSaid> {
    let Some(store) = store else {
        return Err(NotSaid::NowhereToKeep);
    };
    let found = store.chat_thread(&say.first.id).await.map_err(|error| {
        tracing::warn!(%error, "failed to open a conversation to add a line");
        NotSaid::CouldNotOpen
    })?;
    let before = found.unwrap_or_else(|| say.first.clone());
    if before.messages.iter().any(|line| line.id == say.line.id) {
        // The line is saved. A window that has never heard of the chat is
        // told of it whole. One that holds it is sent nothing more: the
        // line's own events a second time would write its words twice.
        let known = Event::ChatHistoryLoaded {
            threads: vec![before],
        };
        return Ok((Said::AlreadyThere, vec![known]));
    }
    let mut thread = before.clone();
    thread.messages.push(say.line.clone());
    thread.refresh_summary(say.at.max(thread.updated_at));
    store.save_chat_thread(&thread).await.map_err(|error| {
        tracing::warn!(%error, "failed to save a conversation after adding a line");
        NotSaid::NotConfirmed
    })?;
    // Saved first, told second: a window is never shown a line that is not kept.
    Ok((Said::Added, workflow_line_events(before, &say.line)))
}

/// What is written when a window saves its copy of a conversation. A
/// workflow's own chat is laid over what is stored, so a line the workflow
/// wrote that the window has not yet seen is not dropped by the save. `Err`
/// means what is stored could not be read, and nothing may be written yet.
async fn to_write(
    store: &Arc<dyn MemoryStore>,
    snapshot: &ChatThread,
) -> Result<ChatThread, sovra_core::MemoryError> {
    if !is_workflow_chat(&snapshot.id) {
        return Ok(snapshot.clone());
    }
    // A chat the person deleted is not found here, and is saved as the
    // window has it, as every other chat is.
    Ok(match store.chat_thread(&snapshot.id).await? {
        Some(stored) => keep_workflow_lines(&stored, snapshot.clone()),
        None => snapshot.clone(),
    })
}

/// How often reading the saved chats is tried before giving up.
const LOAD_ATTEMPTS: u32 = 4;
/// The wait before the second try; each later wait is three times longer.
const LOAD_RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(500);

/// Drops a snapshot of a chat when a newer snapshot of the same chat is also
/// waiting. Order is otherwise kept, and nothing is dropped across a reload,
/// which must see everything saved before it.
fn newest_saves(waiting: Vec<Action>) -> Vec<Action> {
    let superseded: Vec<bool> = waiting
        .iter()
        .enumerate()
        .map(|(index, action)| {
            let Action::Save(thread) = action else {
                return false;
            };
            waiting[index + 1..]
                .iter()
                .take_while(|later| !matches!(later, Action::Load))
                .any(|later| matches!(later, Action::Save(newer) if newer.id == thread.id))
        })
        .collect();
    waiting
        .into_iter()
        .zip(superseded)
        .filter_map(|(action, superseded)| (!superseded).then_some(action))
        .collect()
}

/// What became of one action.
enum Applied {
    Done,
    /// Whether the saved conversations could be read.
    Loaded(bool),
    /// The write failed and is kept to be tried again.
    NotWritten(Action),
}

/// How long a change that could not be written waits before it is tried again.
const WRITE_RETRY: std::time::Duration = std::time::Duration::from_secs(10);
const LOAD_FAILED: &str = "Your earlier conversations could not be opened. They are still saved on this computer. Quit Sovra completely (Settings, When you close Sovra), then open it again to see them.";
const WRITE_FAILED: &str =
    "Your latest conversation changes could not be saved yet. Sovra keeps trying while it is open.";

pub(crate) struct ChatHistoryRuntime {
    commands: Sender<Action>,
    task: tokio::task::JoinHandle<()>,
}

impl ChatHistoryRuntime {
    pub(crate) fn start(
        store: Option<Arc<dyn MemoryStore>>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        // Like Client's command queue, accepted edits must not be dropped when IO
        // is busy. One worker prevents older snapshots from overwriting newer ones.
        let (commands, receiver) = async_channel::unbounded();
        let task = handle.spawn(async move {
            // Writes that failed, oldest first, tried again with whatever comes next.
            let mut unwritten: Vec<Action> = Vec::new();
            let mut load_failed = false;
            let mut told: Option<&'static str> = None;
            loop {
                let first = if unwritten.is_empty() {
                    match receiver.recv().await {
                        Ok(action) => Some(action),
                        Err(_) => break,
                    }
                } else {
                    match tokio::time::timeout(WRITE_RETRY, receiver.recv()).await {
                        Ok(Ok(action)) => Some(action),
                        Ok(Err(_)) => break,
                        Err(_) => None,
                    }
                };
                // Everything already waiting is taken together, so several
                // snapshots of one long chat cost one write, not one each.
                let mut waiting = std::mem::take(&mut unwritten);
                waiting.extend(first);
                while let Ok(next) = receiver.try_recv() {
                    waiting.push(next);
                }
                for action in newest_saves(waiting) {
                    match Self::apply(store.as_ref(), &events, action).await {
                        Applied::Done => {}
                        Applied::Loaded(loaded) => load_failed = !loaded,
                        Applied::NotWritten(action) => unwritten.push(action),
                    }
                }
                // The person is told once when something goes wrong and once
                // when it is over, not on every attempt.
                let notice = if load_failed {
                    Some(LOAD_FAILED)
                } else if unwritten.is_empty() {
                    None
                } else {
                    Some(WRITE_FAILED)
                };
                if notice != told {
                    told = notice;
                    let _ = events
                        .send(Event::ChatHistoryNotice {
                            message: notice.map(str::to_owned),
                        })
                        .await;
                }
            }
            // Closing: one last try for what is still unwritten.
            for action in newest_saves(unwritten) {
                Self::apply(store.as_ref(), &events, action).await;
            }
        });
        Self { commands, task }
    }

    async fn apply(
        store: Option<&Arc<dyn MemoryStore>>,
        events: &Sender<Event>,
        action: Action,
    ) -> Applied {
        match action {
            Action::Load => {
                let Some(store) = store else {
                    let _ = events
                        .send(Event::ChatHistoryLoaded {
                            threads: Vec::new(),
                        })
                        .await;
                    return Applied::Loaded(true);
                };
                // A store that is briefly busy at start must not leave
                // the person with no past chats for the whole session.
                let mut wait = LOAD_RETRY_FIRST;
                for attempt in 1..=LOAD_ATTEMPTS {
                    match store.list_chat_threads(50).await {
                        Ok(threads) => {
                            let _ = events.send(Event::ChatHistoryLoaded { threads }).await;
                            return Applied::Loaded(true);
                        }
                        Err(error) => {
                            tracing::warn!(%error, attempt, "failed to load chat history");
                        }
                    }
                    if attempt < LOAD_ATTEMPTS {
                        tokio::time::sleep(wait).await;
                        wait *= 3;
                    }
                }
                Applied::Loaded(false)
            }
            Action::Save(thread) => {
                let Some(store) = store else {
                    return Applied::Done;
                };
                let written = match to_write(store, &thread).await {
                    Ok(merged) => store.save_chat_thread(&merged).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = written {
                    tracing::warn!(%error, "failed to save chat thread");
                    return Applied::NotWritten(Action::Save(thread));
                }
                Applied::Done
            }
            Action::Delete { session, at } => {
                if let Some(store) = store
                    && let Err(error) = store.delete_chat_thread(&session, at).await
                {
                    tracing::warn!(%error, "failed to delete chat thread");
                    return Applied::NotWritten(Action::Delete { session, at });
                }
                Applied::Done
            }
            Action::Say(asked) => {
                // Never kept to be tried again: whoever asked hears how it
                // ended and asks again with the same key if they want to.
                let ended = match say(store, &asked).await {
                    Ok((said, to_window)) => {
                        // The window may be closed or gone. The line is
                        // saved either way.
                        for event in to_window {
                            let _ = events.send(event).await;
                        }
                        Ok(said)
                    }
                    Err(not_said) => Err(not_said),
                };
                let _ = asked.heard.send(ended);
                Applied::Done
            }
        }
    }

    /// The way to add single lines to conversations Sovra itself writes into.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "used once the workflow action runner is given to the driver at start-up"
        )
    )]
    pub(crate) fn lines(&self) -> ChatLines {
        ChatLines {
            commands: self.commands.clone(),
        }
    }

    pub(crate) fn load(&self) {
        let _ = self.commands.try_send(Action::Load);
    }

    pub(crate) fn save(&self, thread: Box<ChatThread>) {
        let _ = self.commands.try_send(Action::Save(thread));
    }

    pub(crate) fn delete(&self, session: String) {
        let _ = self.commands.try_send(Action::Delete {
            session,
            at: crate::now(),
        });
    }

    pub(crate) async fn stop(&mut self) {
        self.commands.close();
        let _ = (&mut self.task).await;
    }
}

impl Drop for ChatHistoryRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::{
        Episode, EpisodeId, FactId, MemoryCandidate, MemoryClaim, MemoryError,
        MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPolicy, NewEpisode, NewFact,
        RecallQuery, RecalledFact,
    };

    fn save(id: &str, title: &str) -> Action {
        let mut thread = ChatThread::new(id, Timestamp(1));
        title.clone_into(&mut thread.title);
        Action::Save(Box::new(thread))
    }

    fn names(actions: &[Action]) -> Vec<String> {
        actions
            .iter()
            .map(|action| match action {
                Action::Load => "load".to_owned(),
                Action::Save(thread) => format!("save {} {}", thread.id, thread.title),
                Action::Delete { session, .. } => format!("delete {session}"),
                Action::Say(asked) => format!("say {} {}", asked.first.id, asked.line.id),
            })
            .collect()
    }

    #[test]
    fn only_the_newest_waiting_snapshot_of_a_chat_is_written() {
        let kept = newest_saves(vec![
            save("a", "1"),
            save("b", "1"),
            save("a", "2"),
            Action::Delete {
                session: "b".into(),
                at: Timestamp(5),
            },
            save("a", "3"),
        ]);
        assert_eq!(names(&kept), ["save b 1", "delete b", "save a 3"]);
    }

    /// A store whose chat reads and writes fail until it is mended.
    #[derive(Default)]
    struct Broken {
        mended: std::sync::atomic::AtomicBool,
        saved: std::sync::Mutex<Vec<String>>,
    }

    fn unused<T>() -> Result<T, MemoryError> {
        Err(MemoryError::Backend("unused in this test".into()))
    }

    impl Broken {
        fn works(&self) -> Result<(), MemoryError> {
            if self.mended.load(std::sync::atomic::Ordering::SeqCst) {
                Ok(())
            } else {
                Err(MemoryError::Backend("the disk is busy".into()))
            }
        }
    }

    #[async_trait::async_trait]
    impl MemoryStore for Broken {
        async fn save_chat_thread(&self, thread: &ChatThread) -> Result<(), MemoryError> {
            self.works()?;
            self.saved
                .lock()
                .unwrap()
                .push(format!("{} {}", thread.id, thread.title));
            Ok(())
        }
        async fn list_chat_threads(&self, _: usize) -> Result<Vec<ChatThread>, MemoryError> {
            self.works()?;
            Ok(Vec::new())
        }
        async fn health(&self) -> Result<(), MemoryError> {
            Ok(())
        }
        async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
            unused()
        }
        async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
            unused()
        }
        async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
            unused()
        }
        async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
            unused()
        }
        async fn save_memory_extraction(
            &self,
            _: &MemoryClaim,
            _: &MemoryExtractedChunk,
            _: Timestamp,
        ) -> Result<(), MemoryError> {
            unused()
        }
        async fn complete_memory(
            &self,
            _: &MemoryClaim,
            _: Vec<MemoryCandidate>,
            _: &str,
            _: Timestamp,
        ) -> Result<Vec<FactId>, MemoryError> {
            unused()
        }
        async fn fail_memory(
            &self,
            _: &MemoryClaim,
            _: &str,
            _: Timestamp,
        ) -> Result<(), MemoryError> {
            unused()
        }
        async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
            unused()
        }
        async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
            unused()
        }
        async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
            unused()
        }
        async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
            unused()
        }
        async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
            unused()
        }
        async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
            unused()
        }
        async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
            unused()
        }
    }

    async fn next_notice(events: &async_channel::Receiver<Event>) -> Option<String> {
        loop {
            if let Event::ChatHistoryNotice { message } = events.recv().await.unwrap() {
                return message;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_person_is_told_when_chats_cannot_be_opened_or_saved_and_when_that_is_over() {
        let store = Arc::new(Broken::default());
        let (events, seen) = async_channel::unbounded();
        let mut history = ChatHistoryRuntime::start(
            Some(store.clone() as Arc<dyn MemoryStore>),
            events,
            &tokio::runtime::Handle::current(),
        );
        history.load();
        let told = next_notice(&seen).await.unwrap();
        assert!(told.contains("could not be opened"), "{told}");
        // The screen's own state shows it.
        let mut screen = sovra_core::WorkspaceState::new(1);
        screen.apply_event(&Event::ChatHistoryNotice {
            message: Some(told.clone()),
        });
        assert_eq!(screen.chat_history_notice, Some(told));

        // A change that cannot be written is kept, and said once however often
        // it is tried.
        let mut thread = ChatThread::new("a", Timestamp(1));
        thread.title = "first".into();
        history.save(Box::new(thread.clone()));
        thread.title = "second".into();
        history.save(Box::new(thread));
        tokio::time::sleep(WRITE_RETRY * 3).await;
        assert!(store.saved.lock().unwrap().is_empty());

        // Once the store works again the newest snapshot is written and a
        // reload clears the message.
        store
            .mended
            .store(true, std::sync::atomic::Ordering::SeqCst);
        history.load();
        assert_eq!(next_notice(&seen).await, None);
        assert_eq!(*store.saved.lock().unwrap(), ["a second"]);
        screen.apply_event(&Event::ChatHistoryNotice { message: None });
        assert_eq!(screen.chat_history_notice, None);
        assert!(seen.try_recv().is_err(), "told once, cleared once");
        history.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_that_could_not_be_saved_is_tried_again_without_being_asked() {
        let store = Arc::new(Broken::default());
        store
            .mended
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let (events, seen) = async_channel::unbounded();
        let mut history = ChatHistoryRuntime::start(
            Some(store.clone() as Arc<dyn MemoryStore>),
            events,
            &tokio::runtime::Handle::current(),
        );
        store
            .mended
            .store(false, std::sync::atomic::Ordering::SeqCst);
        history.save(Box::new(ChatThread::new("a", Timestamp(1))));
        let told = next_notice(&seen).await.unwrap();
        assert!(told.contains("could not be saved"), "{told}");
        store
            .mended
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(next_notice(&seen).await, None);
        assert_eq!(store.saved.lock().unwrap().len(), 1);
        history.stop().await;
    }

    #[test]
    fn a_reload_still_sees_what_was_saved_before_it() {
        let kept = newest_saves(vec![save("a", "1"), Action::Load, save("a", "2")]);
        assert_eq!(names(&kept), ["save a 1", "load", "save a 2"]);
    }
}
