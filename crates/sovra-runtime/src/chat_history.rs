//! One ordered owner for chat snapshots, soft deletion and reload barriers.

use std::sync::Arc;

use async_channel::Sender;
use sovra_core::{ChatThread, Event, MemoryStore, Timestamp};

enum Action {
    Load,
    Save(Box<ChatThread>),
    Delete { session: String, at: Timestamp },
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
            while let Ok(first) = receiver.recv().await {
                // Everything already waiting is taken together, so several
                // snapshots of one long chat cost one write, not one each.
                let mut waiting = vec![first];
                while let Ok(next) = receiver.try_recv() {
                    waiting.push(next);
                }
                for action in newest_saves(waiting) {
                    Self::apply(store.as_ref(), &events, action).await;
                }
            }
        });
        Self { commands, task }
    }

    async fn apply(store: Option<&Arc<dyn MemoryStore>>, events: &Sender<Event>, action: Action) {
        match action {
            Action::Load => {
                let Some(store) = store else {
                    let _ = events
                        .send(Event::ChatHistoryLoaded {
                            threads: Vec::new(),
                        })
                        .await;
                    return;
                };
                // A store that is briefly busy at start must not leave
                // the person with no past chats for the whole session.
                let mut wait = LOAD_RETRY_FIRST;
                for attempt in 1..=LOAD_ATTEMPTS {
                    match store.list_chat_threads(50).await {
                        Ok(threads) => {
                            let _ = events.send(Event::ChatHistoryLoaded { threads }).await;
                            return;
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
            }
            Action::Save(thread) => {
                if let Some(store) = store
                    && let Err(error) = store.save_chat_thread(&thread).await
                {
                    tracing::warn!(%error, "failed to save chat thread");
                }
            }
            Action::Delete { session, at } => {
                if let Some(store) = store
                    && let Err(error) = store.delete_chat_thread(&session, at).await
                {
                    tracing::warn!(%error, "failed to delete chat thread");
                }
            }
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

    #[test]
    fn a_reload_still_sees_what_was_saved_before_it() {
        let kept = newest_saves(vec![save("a", "1"), Action::Load, save("a", "2")]);
        assert_eq!(names(&kept), ["save a 1", "load", "save a 2"]);
    }
}
