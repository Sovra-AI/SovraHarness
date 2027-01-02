//! One ordered owner for chat snapshots, soft deletion and reload barriers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_channel::Sender;
use futures::future::BoxFuture;
use sovra_core::workflow_chat::{
    is_open_to_workflows, is_workflow_chat, keep_lines_not_seen, keep_workflow_lines,
    places_to_talk_in, workflow_chat_id, workflow_chat_thread, workflow_line_events,
};
use sovra_core::workflows::WorkflowId;
use sovra_core::{ChatMessage, ChatThread, Event, MemoryStore, Timestamp};

enum Action {
    Load,
    Save(Box<ChatThread>),
    /// A copy taken between two steps of a reply that goes on ([`Steps`]).
    Step(Box<ChatThread>),
    /// What waits is written now, and whoever asked hears when it is.
    WriteNow(tokio::sync::oneshot::Sender<()>),
    /// A copy a window saved that a newer copy took the place of before it was
    /// written. It still tells which lines that window has shown.
    Replaced(Box<ChatThread>),
    Delete {
        session: String,
        at: Timestamp,
    },
    /// A person pressed **Run** in this chat.
    PressedIn(String),
    Say(Box<Say>),
}

/// Where a line of a workflow's may go.
#[derive(Debug, Clone)]
pub(crate) struct Places {
    pub(crate) workflow: WorkflowId,
    /// What the workflow's own chat is called when this line is its first.
    pub(crate) title: String,
    /// The chat the run was started from, and the one the workflow was built in
    /// or last run from. Each is left out when other people may read it.
    pub(crate) started_from: Option<String>,
    pub(crate) home: Option<String>,
}

/// One line of a workflow's to add to a conversation.
struct Say {
    places: Places,
    /// The line. Its id is its key: a line whose id is already in the
    /// conversation is not added a second time.
    line: ChatMessage,
    /// The line it belongs directly under. It is then written into the
    /// conversation that holds that line, or nowhere.
    after: Option<String>,
    at: Timestamp,
    heard: tokio::sync::oneshot::Sender<Result<Written, NotSaid>>,
}

/// What became of a line that was to be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    Added,
    /// A line with this key was already there. Nothing was changed.
    AlreadyThere,
}

/// A line that stands in a conversation, and in which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) said: Said,
    pub(crate) chat: String,
}

/// Why a line was not added, or may not have been.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotSaid {
    /// Chats are kept nowhere on this computer right now. Nothing was changed.
    NowhereToKeep,
    /// The conversation could not be read. Nothing was changed.
    CouldNotOpen,
    /// No conversation holds the line it belongs under. Nothing was changed.
    NothingToFollow,
    /// The conversation was written and the store did not confirm it.
    NotConfirmed,
}

/// Hears what became of a line.
pub(crate) type HearsWritten = tokio::sync::oneshot::Receiver<Result<Written, NotSaid>>;

/// Adds lines to conversations through the one ordered owner of saved chats,
/// so a line never races a snapshot of the same conversation.
#[derive(Clone)]
pub(crate) struct ChatLines {
    commands: Sender<Action>,
}

impl ChatLines {
    /// A person pressed **Run** in this chat, so it is there, saved or not.
    pub(crate) fn pressed_in(&self, chat: String) {
        // Chats that have stopped take no line in either.
        let _ = self.commands.try_send(Action::PressedIn(chat));
    }

    /// Asks for `line` to be added to the first of `places` that is still there
    /// and that a workflow may write into. That is the workflow's own chat when
    /// no other is, and that one is made when it is not there yet. No other
    /// ever is. `None` means chats have stopped and nothing was taken in.
    pub(crate) fn say(
        &self,
        places: Places,
        line: ChatMessage,
        at: Timestamp,
    ) -> Option<HearsWritten> {
        self.ask(places, line, None, at)
    }

    /// The same directly under the line `after`, in the conversation that holds
    /// it.
    pub(crate) fn say_under(
        &self,
        after: String,
        places: Places,
        line: ChatMessage,
        at: Timestamp,
    ) -> Option<HearsWritten> {
        self.ask(places, line, Some(after), at)
    }

    fn ask(
        &self,
        places: Places,
        line: ChatMessage,
        after: Option<String>,
        at: Timestamp,
    ) -> Option<HearsWritten> {
        let (heard, hears) = tokio::sync::oneshot::channel();
        self.commands
            .try_send(Action::Say(Box::new(Say {
                places,
                line,
                after,
                at,
                heard,
            })))
            .ok()
            .map(|()| hears)
    }
}

/// Where `line` stands in `chat`.
fn place_of(chat: &ChatThread, line: &str) -> Option<usize> {
    chat.messages.iter().position(|one| one.id == line)
}

/// The conversation `say` goes into, as it is saved.
async fn conversation_for(
    store: &Arc<dyn MemoryStore>,
    open: &OpenChats,
    say: &Say,
) -> Result<ChatThread, NotSaid> {
    let read = async |chat: &str| {
        store.chat_thread(chat).await.map_err(|error| {
            tracing::warn!(%error, "failed to open a conversation to add a line");
            NotSaid::CouldNotOpen
        })
    };
    let fits = |chat: &ChatThread| {
        say.after
            .as_ref()
            .is_none_or(|line| place_of(chat, line).is_some())
    };
    let Places {
        workflow,
        title,
        started_from,
        home,
    } = &say.places;
    for chat in places_to_talk_in(started_from.as_deref(), home.as_deref()) {
        let saved = match read(chat).await? {
            // The person is in it, and has sent nothing there yet.
            None if open.pressed_in.contains(chat) => Some(ChatThread::new(chat, say.at)),
            saved => saved,
        };
        if let Some(chat) = saved
            && is_open_to_workflows(&chat)
            && fits(&chat)
        {
            return Ok(chat);
        }
    }
    match read(&workflow_chat_id(workflow)).await? {
        Some(own) if fits(&own) => Ok(own),
        None if say.after.is_none() => Ok(workflow_chat_thread(workflow, title, say.at)),
        Some(_) | None => Err(NotSaid::NothingToFollow),
    }
}

/// Adds one line to its conversation, once, and says what an open window is
/// to be sent about it.
async fn say(
    store: Option<&Arc<dyn MemoryStore>>,
    open: &mut OpenChats,
    say: &Say,
) -> Result<(Written, Vec<Event>), NotSaid> {
    let Some(store) = store else {
        return Err(NotSaid::NowhereToKeep);
    };
    let before = conversation_for(store, open, say).await?;
    let written = |said| Written {
        said,
        chat: before.id.clone(),
    };
    if place_of(&before, &say.line.id).is_some() {
        // The line is saved. A window that has never heard of the chat is
        // told of it whole.
        let there = written(Said::AlreadyThere);
        let known = Event::ChatHistoryLoaded {
            threads: vec![before],
        };
        return Ok((there, vec![known]));
    }
    let mut thread = before.clone();
    let after = say.after.as_deref();
    let at = after
        .and_then(|line| place_of(&thread, line))
        .map_or(thread.messages.len(), |under| under + 1);
    thread.messages.insert(at, say.line.clone());
    thread.refresh_summary(say.at.max(thread.updated_at));
    open.wrote(&thread.id, &say.line.id);
    store.save_chat_thread(&thread).await.map_err(|error| {
        tracing::warn!(%error, "failed to save a conversation after adding a line");
        NotSaid::NotConfirmed
    })?;
    // Saved first, told second: a window is never shown a line that is not kept.
    let added = written(Said::Added);
    Ok((added, workflow_line_events(before, &say.line, after).into()))
}

/// What is known of the chats a window has open and is saved nowhere: a window
/// that is opened later reads everything from what is saved.
#[derive(Default)]
struct OpenChats {
    /// The lines workflows wrote into chats of the person's that no copy a
    /// window saved has held yet, by chat.
    not_seen: BTreeMap<String, BTreeSet<String>>,
    /// The chats a person pressed **Run** in. A window saves a chat once
    /// something was sent in it, and a person who is still typing their first
    /// words is in it all the same.
    pressed_in: BTreeSet<String>,
    /// The chats a person deleted. A press that was made in one before that may
    /// be heard of after it.
    deleted: BTreeSet<String>,
}

impl OpenChats {
    /// The person deleted it: from now on it is no place to talk in.
    fn delete(&mut self, chat: String) {
        self.not_seen.remove(&chat);
        self.pressed_in.remove(&chat);
        self.deleted.insert(chat);
    }

    fn press_in(&mut self, chat: String) {
        if !self.deleted.contains(&chat) {
            self.pressed_in.insert(chat);
        }
    }

    fn wrote(&mut self, chat: &str, line: &str) {
        // Every line in a workflow's own chat is kept for good.
        if !is_workflow_chat(chat) {
            self.not_seen
                .entry(chat.to_owned())
                .or_default()
                .insert(line.to_owned());
        }
    }

    /// What is left of them for `snapshot`, which a window is saving.
    fn in_no_copy_with(&mut self, snapshot: &ChatThread) -> Option<&BTreeSet<String>> {
        let lines = self.not_seen.get_mut(&snapshot.id)?;
        lines.retain(|line| place_of(snapshot, line).is_none());
        if lines.is_empty() {
            self.not_seen.remove(&snapshot.id);
        }
        self.not_seen.get(&snapshot.id)
    }
}

/// What is written when a window saves its copy of a conversation. A line a
/// workflow wrote there that the window has not seen yet is not dropped by the
/// save. `Err` means what is stored could not be read, and nothing may be
/// written yet.
async fn to_write(
    store: &Arc<dyn MemoryStore>,
    open: &mut OpenChats,
    snapshot: &ChatThread,
) -> Result<ChatThread, sovra_core::MemoryError> {
    let own = is_workflow_chat(&snapshot.id);
    let not_seen = open.in_no_copy_with(snapshot);
    if !own && not_seen.is_none() {
        return Ok(snapshot.clone());
    }
    // A chat the person deleted is not found here, and is saved as the
    // window has it, as every other chat is.
    let Some(stored) = store.chat_thread(&snapshot.id).await? else {
        return Ok(snapshot.clone());
    };
    Ok(match not_seen {
        Some(lines) => keep_lines_not_seen(&stored, snapshot.clone(), lines),
        None => keep_workflow_lines(&stored, snapshot.clone()),
    })
}

/// How often reading the saved chats is tried before giving up.
const LOAD_ATTEMPTS: u32 = 4;
/// The wait before the second try; each later wait is three times longer.
const LOAD_RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(500);

/// The copies taken between two steps of a reply. A copy is the whole chat, and a reply
/// can have hundreds of steps, so they are written seldom: the newest one stands for all
/// before it. Whatever reads what is saved, or ends the time in which it can be, has
/// them written first.
#[derive(Default)]
struct Steps {
    /// The newest of each chat that is not written yet.
    waiting: BTreeMap<String, Box<ChatThread>>,
    /// When each chat was written last, and how long that took.
    written: BTreeMap<String, (tokio::time::Instant, std::time::Duration)>,
}

impl Steps {
    /// When the waiting copy of `chat` is to be written; at once when it was not
    /// written lately.
    fn due(&self, chat: &str) -> Option<tokio::time::Instant> {
        let (at, took) = self.written.get(chat)?;
        Some(*at + crate::code::saving::gap(true, *took))
    }

    /// When the next one is to be written.
    fn next_due(&self) -> Option<tokio::time::Instant> {
        let due = self.waiting.keys().filter_map(|chat| self.due(chat));
        due.min()
    }

    fn all(&mut self) -> impl Iterator<Item = Action> {
        std::mem::take(&mut self.waiting)
            .into_values()
            .map(Action::Save)
    }

    fn wrote(&mut self, chat: String, took: std::time::Duration) {
        let now = tokio::time::Instant::now();
        self.written.insert(chat, (now, took));
    }

    /// `taken` without the copies that wait, and with those whose time has come.
    fn let_through(&mut self, taken: Vec<Action>) -> Vec<Action> {
        let mut through = Vec::with_capacity(taken.len());
        for action in taken {
            match action {
                Action::Step(thread) => {
                    // The chat is written now anyway.
                    let written_now = through
                        .iter()
                        .any(|other| matches!(other, Action::Save(one) if one.id == thread.id));
                    if written_now {
                        through.push(Action::Save(thread));
                    } else if let Some(older) = self.waiting.insert(thread.id.clone(), thread) {
                        through.push(Action::Replaced(older));
                    }
                }
                Action::Save(thread) => {
                    through.extend(self.waiting.remove(&thread.id).map(Action::Replaced));
                    through.push(Action::Save(thread));
                }
                Action::Delete { session, at } => {
                    // A deleted chat is kept, so it is kept whole.
                    through.extend(self.waiting.remove(&session).map(Action::Save));
                    through.push(Action::Delete { session, at });
                }
                Action::Load | Action::Say(_) | Action::WriteNow(_) => {
                    through.extend(self.all());
                    through.push(action);
                }
                Action::Replaced(_) | Action::PressedIn(_) => through.push(action),
            }
        }
        let now = tokio::time::Instant::now();
        let ready: Vec<String> = self
            .waiting
            .keys()
            .filter(|chat| self.due(chat).is_none_or(|due| due <= now))
            .cloned()
            .collect();
        for chat in ready {
            through.extend(self.waiting.remove(&chat).map(Action::Save));
        }
        // Only what a copy still has to wait for is worth knowing.
        let Self { waiting, written } = self;
        written.retain(|chat, (at, took)| {
            waiting.contains_key(chat) || *at + crate::code::saving::gap(true, *took) > now
        });
        through
    }
}

/// Marks a snapshot of a chat as replaced, so that it is not written, when a
/// newer snapshot of the same chat is also waiting. The order is kept, and
/// nothing is replaced across a reload, which must see everything saved before
/// it, or across a line that is added: a chat that was just begun must be there
/// for it. Nor across somebody who waits until everything is written.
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
                .take_while(|later| {
                    !matches!(later, Action::Load | Action::Say(_) | Action::WriteNow(_))
                })
                .any(|later| matches!(later, Action::Save(newer) if newer.id == thread.id))
        })
        .collect();
    waiting
        .into_iter()
        .zip(superseded)
        .map(|(action, superseded)| match action {
            Action::Save(thread) if superseded => Action::Replaced(thread),
            action => action,
        })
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
            let mut steps = Steps::default();
            let mut open = OpenChats::default();
            let mut load_failed = false;
            let mut told: Option<&'static str> = None;
            loop {
                let retry =
                    (!unwritten.is_empty()).then(|| tokio::time::Instant::now() + WRITE_RETRY);
                let first = if let Some(by) = steps.next_due().into_iter().chain(retry).min() {
                    match tokio::time::timeout_at(by, receiver.recv()).await {
                        Ok(Ok(action)) => Some(action),
                        Ok(Err(_)) => break,
                        Err(_) => None,
                    }
                } else {
                    match receiver.recv().await {
                        Ok(action) => Some(action),
                        Err(_) => break,
                    }
                };
                // Everything already waiting is taken together, so several
                // snapshots of one long chat cost one write, not one each.
                let mut waiting = std::mem::take(&mut unwritten);
                waiting.extend(first);
                while let Ok(next) = receiver.try_recv() {
                    waiting.push(next);
                }
                for action in newest_saves(steps.let_through(waiting)) {
                    let saved = match &action {
                        Action::Save(thread) => Some(thread.id.clone()),
                        Action::Load
                        | Action::Step(_)
                        | Action::WriteNow(_)
                        | Action::Replaced(_)
                        | Action::Delete { .. }
                        | Action::PressedIn(_)
                        | Action::Say(_) => None,
                    };
                    let began = tokio::time::Instant::now();
                    let applied = Self::apply(store.as_ref(), &events, &mut open, action).await;
                    if let Some(chat) = saved {
                        steps.wrote(chat, began.elapsed());
                    }
                    match applied {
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
            unwritten.extend(steps.all());
            for action in newest_saves(unwritten) {
                Self::apply(store.as_ref(), &events, &mut open, action).await;
            }
        });
        Self { commands, task }
    }

    async fn apply(
        store: Option<&Arc<dyn MemoryStore>>,
        events: &Sender<Event>,
        open: &mut OpenChats,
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
            // A step comes here as a save, once it has waited long enough.
            Action::Save(thread) | Action::Step(thread) => {
                let Some(store) = store else {
                    return Applied::Done;
                };
                let written = match to_write(store, open, &thread).await {
                    Ok(merged) => store.save_chat_thread(&merged).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = written {
                    tracing::warn!(%error, "failed to save chat thread");
                    return Applied::NotWritten(Action::Save(thread));
                }
                Applied::Done
            }
            Action::WriteNow(heard) => {
                let _ = heard.send(());
                Applied::Done
            }
            Action::Replaced(thread) => {
                open.in_no_copy_with(&thread);
                Applied::Done
            }
            Action::Delete { session, at } => {
                open.delete(session.clone());
                if let Some(store) = store
                    && let Err(error) = store.delete_chat_thread(&session, at).await
                {
                    tracing::warn!(%error, "failed to delete chat thread");
                    return Applied::NotWritten(Action::Delete { session, at });
                }
                Applied::Done
            }
            Action::PressedIn(chat) => {
                open.press_in(chat);
                Applied::Done
            }
            Action::Say(asked) => {
                // Never kept to be tried again: whoever asked hears how it
                // ended and asks again with the same key if they want to.
                let ended = match say(store, open, &asked).await {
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

    /// The way to add a workflow's lines to conversations.
    pub(crate) fn lines(&self) -> ChatLines {
        ChatLines {
            commands: self.commands.clone(),
        }
    }

    pub(crate) fn load(&self) {
        let _ = self.commands.try_send(Action::Load);
    }

    pub(crate) fn loader(&self) -> Arc<dyn Fn() + Send + Sync> {
        let commands = self.commands.clone();
        Arc::new(move || {
            let _ = commands.try_send(Action::Load);
        })
    }

    pub(crate) fn save(&self, thread: Box<ChatThread>) {
        let _ = self.commands.try_send(Action::Save(thread));
    }

    /// Saves a copy taken between two steps of a reply, a little later when the chat
    /// was written just now.
    pub(crate) fn save_step(&self, thread: Box<ChatThread>) {
        let _ = self.commands.try_send(Action::Step(thread));
    }

    /// Has the steps that wait written now.
    pub(crate) fn write_now(&self) {
        let (heard, _) = tokio::sync::oneshot::channel();
        let _ = self.commands.try_send(Action::WriteNow(heard));
    }

    /// The same for somebody who has to wait until they are.
    pub(crate) fn writer(&self) -> Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync> {
        let commands = self.commands.clone();
        Arc::new(move || {
            let (heard, hears) = tokio::sync::oneshot::channel();
            let asked = commands.try_send(Action::WriteNow(heard)).is_ok();
            Box::pin(async move {
                if asked {
                    let _ = hears.await;
                }
            })
        })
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
pub(crate) mod tests {
    use super::*;
    use sovra_core::{
        Episode, EpisodeId, FactId, MemoryCandidate, MemoryClaim, MemoryError,
        MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPolicy, NewEpisode, NewFact,
        RecallQuery, RecalledFact, workflow_chat::workflow_chat_line,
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
                Action::Step(thread) => format!("step {} {}", thread.id, thread.title),
                Action::WriteNow(_) => "write now".to_owned(),
                Action::Replaced(thread) => format!("replaced {} {}", thread.id, thread.title),
                Action::Delete { session, .. } => format!("delete {session}"),
                Action::PressedIn(chat) => format!("pressed in {chat}"),
                Action::Say(asked) => format!("say {}", asked.line.id),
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
        assert_eq!(
            names(&kept),
            [
                "replaced a 1",
                "save b 1",
                "replaced a 2",
                "delete b",
                "save a 3"
            ]
        );
    }

    /// Chats kept in memory. Reading and writing them fails until it is mended.
    #[derive(Default)]
    pub(crate) struct Broken {
        mended: std::sync::atomic::AtomicBool,
        saved: std::sync::Mutex<Vec<String>>,
        threads: std::sync::Mutex<BTreeMap<String, ChatThread>>,
    }

    fn unused<T>() -> Result<T, MemoryError> {
        Err(MemoryError::Backend("unused in this test".into()))
    }

    impl Broken {
        pub(crate) fn mended() -> Arc<Self> {
            let store = Self::default();
            store
                .mended
                .store(true, std::sync::atomic::Ordering::SeqCst);
            Arc::new(store)
        }

        /// What this chat holds, a deleted one too.
        pub(crate) fn lines(&self, chat: &str) -> Option<Vec<String>> {
            let threads = self.threads.lock().unwrap();
            let messages = &threads.get(chat)?.messages;
            Some(messages.iter().map(|line| line.text.clone()).collect())
        }

        /// The group whose words the last line of this chat can hold.
        pub(crate) fn last_from(&self, chat: &str) -> Option<sovra_core::chat_group::FromGroup> {
            let threads = self.threads.lock().unwrap();
            threads.get(chat)?.messages.last()?.from_group()
        }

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
            let mut threads = self.threads.lock().unwrap();
            threads.insert(thread.id.clone(), thread.clone());
            Ok(())
        }
        async fn list_chat_threads(&self, _: usize) -> Result<Vec<ChatThread>, MemoryError> {
            self.works()?;
            let threads = self.threads.lock().unwrap();
            let listed = threads.values().filter(|thread| thread.is_active());
            Ok(listed.cloned().collect())
        }
        async fn delete_chat_thread(&self, chat: &str, at: Timestamp) -> Result<(), MemoryError> {
            self.works()?;
            if let Some(thread) = self.threads.lock().unwrap().get_mut(chat) {
                thread.deleted_at = Some(at);
            }
            Ok(())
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

    const STEP_GAP: std::time::Duration = crate::code::saving::SOON;

    /// The chat `a` after so many steps of a reply.
    fn after_steps(steps: usize) -> Box<ChatThread> {
        let mut thread = ChatThread::new("a", Timestamp(1));
        thread.title = format!("step {steps}");
        Box::new(thread)
    }

    fn saved(store: &Broken) -> Vec<String> {
        store.saved.lock().unwrap().clone()
    }

    #[tokio::test(start_paused = true)]
    async fn the_steps_of_a_reply_are_written_seldom_and_its_end_at_once() {
        let store = Broken::mended();
        let (mut history, _seen) = runs_on(&store);
        // The person's message.
        history.save(after_steps(0));
        for step in 1..=50 {
            tokio::time::sleep(STEP_GAP / 10).await;
            history.save_step(after_steps(step));
        }
        // Fifty steps in the time of five waits.
        tokio::time::sleep(STEP_GAP / 100).await;
        let written = saved(&store).len();
        assert!((5..=7).contains(&written), "{:?}", saved(&store));
        history.save(after_steps(51));
        tokio::time::sleep(STEP_GAP / 100).await;
        assert_eq!(saved(&store).len(), written + 1);
        assert_eq!(saved(&store).last().unwrap(), "a step 51");
        // Nothing older is written after that.
        tokio::time::sleep(STEP_GAP * 3).await;
        assert_eq!(saved(&store).len(), written + 1);
        history.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_step_is_written_by_itself_when_nothing_comes_after_it() {
        let store = Broken::mended();
        let (mut history, _seen) = runs_on(&store);
        history.save(after_steps(0));
        tokio::time::sleep(STEP_GAP / 100).await;
        history.save_step(after_steps(1));
        tokio::time::sleep(STEP_GAP / 2).await;
        history.save_step(after_steps(2));
        tokio::time::sleep(STEP_GAP).await;
        assert_eq!(saved(&store), ["a step 0", "a step 2"]);
        history.stop().await;
    }

    /// Everything that reads what is saved, or ends the time in which it can be saved.
    #[tokio::test(start_paused = true)]
    async fn a_step_that_waits_is_written_before_anything_that_would_lose_it() {
        for way_out in ["close", "lock", "load", "delete", "say"] {
            let store = Broken::mended();
            let (mut history, seen) = runs_on(&store);
            history.save(after_steps(0));
            tokio::time::sleep(STEP_GAP / 100).await;
            history.save_step(after_steps(1));
            tokio::time::sleep(STEP_GAP / 100).await;
            assert_eq!(saved(&store), ["a step 0"], "{way_out}: it waits");
            match way_out {
                "close" => history.stop().await,
                "lock" => history.write_now(),
                "load" => history.load(),
                "delete" => history.delete("a".into()),
                _ => {
                    let lines = history.lines();
                    let there = places(Some("a"), None);
                    let said = heard(lines.say(there, line("l-1", "Hello"), Timestamp(5)));
                    said.await.unwrap();
                }
            }
            tokio::time::sleep(STEP_GAP / 100).await;
            assert_eq!(saved(&store)[1], "a step 1", "{way_out}");
            if way_out == "delete" {
                let threads = store.threads.lock().unwrap();
                assert!(!threads["a"].is_active(), "it stays deleted");
            }
            drop(seen);
            if way_out != "close" {
                history.stop().await;
            }
        }
    }

    /// A step that could not be written is kept like any other change.
    #[tokio::test(start_paused = true)]
    async fn a_newer_step_takes_the_place_of_one_that_could_not_be_written() {
        let store = Arc::new(Broken::default());
        let (mut history, seen) = runs_on(&store);
        history.save_step(after_steps(1));
        assert!(next_notice(&seen).await.is_some());
        history.save_step(after_steps(2));
        tokio::time::sleep(STEP_GAP / 100).await;
        store
            .mended
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(next_notice(&seen).await, None);
        tokio::time::sleep(STEP_GAP * 3).await;
        assert_eq!(saved(&store), ["a step 2"]);
        history.stop().await;
    }

    /// Together with a save of the same chat a step costs nothing more.
    #[test]
    fn a_step_that_comes_with_a_save_is_written_with_it() {
        let step = |id: &str, title: &str| match save(id, title) {
            Action::Save(thread) => Action::Step(thread),
            other => other,
        };
        let mut steps = Steps::default();
        steps.wrote("b".into(), std::time::Duration::ZERO);
        let taken = vec![
            save("a", "1"),
            step("a", "2"),
            step("b", "1"),
            step("b", "2"),
        ];
        assert_eq!(
            names(&newest_saves(steps.let_through(taken))),
            ["replaced a 1", "save a 2", "replaced b 1"]
        );
        assert!(steps.next_due().is_some(), "the newest of b waits");
        // Whatever a step was for, a later save has it.
        let through = steps.let_through(vec![save("b", "3")]);
        assert_eq!(names(&through), ["replaced b 2", "save b 3"]);
        assert_eq!(steps.next_due(), None);
    }

    #[test]
    fn a_reload_still_sees_what_was_saved_before_it() {
        let kept = newest_saves(vec![save("a", "1"), Action::Load, save("a", "2")]);
        assert_eq!(names(&kept), ["save a 1", "load", "save a 2"]);
    }

    // -----------------------------------------------------------------------
    // What workflows say in chats of the person's
    // -----------------------------------------------------------------------

    fn places(started_from: Option<&str>, home: Option<&str>) -> Places {
        Places {
            workflow: WorkflowId::from("hello"),
            title: "Say hello".into(),
            started_from: started_from.map(str::to_owned),
            home: home.map(str::to_owned),
        }
    }

    fn line(id: &str, text: &str) -> ChatMessage {
        workflow_chat_line(&WorkflowId::from("hello"), id, text, Timestamp(5))
    }

    async fn heard(hears: Option<HearsWritten>) -> Result<Written, NotSaid> {
        hears
            .expect("it is taken in")
            .await
            .expect("it is answered")
    }

    /// A window with these lines in the chat `a`, all typed by the person.
    fn typed(lines: &[&str]) -> Box<ChatThread> {
        let mut thread = ChatThread::new("a", Timestamp(1));
        for text in lines {
            thread
                .messages
                .push(ChatMessage::user(format!("me-{text}"), *text, "now"));
        }
        Box::new(thread)
    }

    fn runs_on(store: &Arc<Broken>) -> (ChatHistoryRuntime, async_channel::Receiver<Event>) {
        let (events, seen) = async_channel::unbounded();
        let store = store.clone() as Arc<dyn MemoryStore>;
        let handle = tokio::runtime::Handle::current();
        (
            ChatHistoryRuntime::start(Some(store), events, &handle),
            seen,
        )
    }

    #[tokio::test]
    async fn neither_a_workflows_line_nor_the_windows_own_is_lost_when_both_write() {
        let store = Broken::mended();
        let (mut history, seen) = runs_on(&store);
        let lines = history.lines();
        history.save(typed(&["hi"]));
        let said = heard(lines.say(places(Some("a"), None), line("l-1", "Hello"), Timestamp(5)));
        assert_eq!(said.await.unwrap().chat, "a");
        assert_eq!(store.lines("a").unwrap(), ["hi", "Hello"]);

        // The window saves the copy it had before it was told of the line.
        history.save(typed(&["hi", "and you?"]));
        let said = heard(lines.say(places(Some("a"), None), line("l-2", "Bye"), Timestamp(6)));
        assert_eq!(said.await.unwrap().said, Said::Added);
        assert_eq!(
            store.lines("a").unwrap(),
            ["hi", "Hello", "and you?", "Bye"]
        );

        // Told of both, it shows them where they stand, and saves them too.
        let mut window = sovra_core::WorkspaceState::new(1);
        window.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![*typed(&["hi", "and you?"])],
        });
        while let Ok(event) = seen.try_recv() {
            assert_eq!(window.apply_event(&event), None);
        }
        let shown = window.threads.iter().find(|thread| thread.id == "a");
        let mut shown = shown.expect("the chat is there").clone();
        assert_eq!(shown.messages.len(), 4);
        history.save(Box::new(shown.clone()));

        // From here on the chat is as the person has it: a line they took out
        // is not put back.
        shown.messages.retain(|line| line.id != "l-1");
        history.save(Box::new(shown));
        history.stop().await;
        let kept = store.lines("a").unwrap();
        assert!(!kept.contains(&"Hello".to_owned()), "{kept:?}");
        assert_eq!(kept.len(), 3);
    }

    #[tokio::test]
    async fn a_deleted_chat_is_passed_over_and_never_made_again() {
        let store = Broken::mended();
        let (mut history, _seen) = runs_on(&store);
        let lines = history.lines();
        history.save(typed(&["hi"]));
        history.delete("a".into());
        let own = workflow_chat_id(&WorkflowId::from("hello"));
        for (from, home) in [(Some("a"), None), (None, Some("a")), (Some("a"), Some("b"))] {
            let id = format!("{from:?}-{home:?}");
            let said = heard(lines.say(places(from, home), line(&id, "Hello"), Timestamp(5)));
            assert_eq!(said.await.unwrap().chat, own, "{id}");
        }
        assert_eq!(store.lines("a").unwrap(), ["hi"]);
        assert_eq!(store.lines("b"), None, "one nobody knows is not made");
        history.stop().await;
    }

    /// A window saves a chat once something was sent in it. A person who is
    /// still typing there is in it all the same.
    #[tokio::test]
    async fn a_chat_that_run_was_pressed_in_is_there_before_anything_is_sent_in_it() {
        let store = Broken::mended();
        let (mut history, _seen) = runs_on(&store);
        let lines = history.lines();
        lines.pressed_in("a".into());
        let said = heard(lines.say(places(Some("a"), None), line("l-1", "Hello"), Timestamp(5)));
        assert_eq!(said.await.unwrap().chat, "a");
        assert_eq!(store.lines("a").unwrap(), ["Hello"]);
        // Their first words come after it, from a window that was not told yet.
        history.save(typed(&["hi"]));
        let said = heard(lines.say(places(Some("a"), None), line("l-2", "Bye"), Timestamp(6)));
        said.await.unwrap();
        assert_eq!(store.lines("a").unwrap().len(), 3);
        // Deleted, it is gone, also when a press there is heard of late.
        history.delete("a".into());
        lines.pressed_in("a".into());
        let said = heard(lines.say(places(Some("a"), None), line("l-3", "Oh"), Timestamp(7)));
        assert_ne!(said.await.unwrap().chat, "a");
        history.stop().await;
    }

    #[tokio::test]
    async fn an_answer_stands_directly_under_its_question_and_nowhere_without_it() {
        let store = Broken::mended();
        let (mut history, _seen) = runs_on(&store);
        let lines = history.lines();
        let at = Timestamp(5);
        history.save(typed(&["hi"]));
        let there = || places(Some("a"), None);
        heard(lines.say(there(), line("asked", "Are you okay?"), at))
            .await
            .unwrap();
        history.save(typed(&["hi", "busy"]));
        let end = || line("ended", "You said yes.");
        let said = heard(lines.say_under("asked".into(), there(), end(), at)).await;
        assert_eq!(said.unwrap().chat, "a");
        assert_eq!(
            store.lines("a").unwrap(),
            ["hi", "Are you okay?", "You said yes.", "busy"]
        );
        // Written once, however often it is asked for.
        let again = heard(lines.say_under("asked".into(), there(), end(), at)).await;
        assert_eq!(again.unwrap().said, Said::AlreadyThere);
        let lost = heard(lines.say_under("never".into(), there(), line("x", "No."), at)).await;
        assert_eq!(lost.unwrap_err(), NotSaid::NothingToFollow);
        history.stop().await;
    }

    #[test]
    fn a_chat_that_was_just_begun_is_saved_before_a_line_is_written_in_it() {
        let (heard, _hears) = tokio::sync::oneshot::channel();
        let asked = Action::Say(Box::new(Say {
            places: places(Some("a"), None),
            line: line("l-1", "Hello"),
            after: None,
            at: Timestamp(5),
            heard,
        }));
        let kept = newest_saves(vec![save("a", "1"), asked, save("a", "2")]);
        assert_eq!(names(&kept), ["save a 1", "say l-1", "save a 2"]);
    }
}
