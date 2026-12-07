//! Persist, tick, and dispatch local schedules. Core stays clock-free; this
//! module owns the sleep-until-next loop and the JSON file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde_json::json;
use sovra_adk::{ScheduleTools, SearchClient};
use sovra_core::connections::{ConnectionCommand, SyncedGroup};
use sovra_core::{
    Command, DueFire, Event, ScheduleBook, ScheduleCommand, ScheduleError, ScheduleEvent,
    ScheduleStore, Timestamp, complete_run, create_in_book, create_research_in_book,
    delete_in_book, fail_stale_runs, pause_in_book, resume_in_book, run_now_in_book,
    snapshot_event, tick,
};
use tokio::sync::RwLock;
use tokio::sync::oneshot;

/// A scheduled search that has not answered by then is recorded as not finished.
const SEARCH_LIMIT: Duration = Duration::from_secs(120);

enum Message {
    Command {
        command: ScheduleCommand,
        reply: Option<oneshot::Sender<Result<ScheduleBook, String>>>,
    },
    RunFinished {
        session_id: String,
        succeeded: bool,
        error: Option<String>,
    },
}

/// JSON file behind [`ScheduleStore`]. Missing files start empty.
#[derive(Debug)]
pub struct JsonScheduleStore {
    path: PathBuf,
}

impl JsonScheduleStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl ScheduleStore for JsonScheduleStore {
    fn load(&self) -> Result<ScheduleBook, ScheduleError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                // The next save replaces this file. Keep the damaged copy so
                // the person's tasks can still be recovered by hand.
                let copy = unreadable_copy_path(&self.path);
                match std::fs::write(&copy, &bytes) {
                    Ok(()) => ScheduleError(format!(
                        "Saved schedules could not be read ({error}). A copy was kept at {}.",
                        copy.display()
                    )),
                    Err(copy_error) => ScheduleError(format!(
                        "Saved schedules could not be read ({error}), and no copy could be \
                         kept ({copy_error})."
                    )),
                }
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ScheduleBook::default())
            }
            Err(error) => Err(ScheduleError(format!(
                "Could not open saved schedules: {error}"
            ))),
        }
    }

    fn save(&self, book: &ScheduleBook) -> Result<(), ScheduleError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                ScheduleError(format!("Could not prepare the schedules folder: {error}"))
            })?;
        }
        let bytes = serde_json::to_vec_pretty(book)
            .map_err(|error| ScheduleError(format!("Could not save schedules: {error}")))?;
        let tmp = tmp_path(&self.path);
        write_synced(&tmp, &bytes)
            .map_err(|error| ScheduleError(format!("Could not write schedules: {error}")))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|error| ScheduleError(format!("Could not replace saved schedules: {error}")))
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut tmp = path.to_owned();
    tmp.set_extension("json.tmp");
    tmp
}

/// A power cut between write and rename must not leave an empty schedules file.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn unreadable_copy_path(path: &Path) -> PathBuf {
    let mut copy = path.to_owned();
    copy.set_extension(format!("unreadable-{}.json", now().0));
    copy
}

/// In-memory store used by tests and sessions without a file.
#[derive(Debug, Default)]
pub struct MemoryScheduleStore {
    book: std::sync::Mutex<ScheduleBook>,
}

impl ScheduleStore for MemoryScheduleStore {
    fn load(&self) -> Result<ScheduleBook, ScheduleError> {
        Ok(self
            .book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone())
    }

    fn save(&self, book: &ScheduleBook) -> Result<(), ScheduleError> {
        *self
            .book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = book.clone();
        Ok(())
    }
}

pub(crate) struct SchedulesRuntime {
    messages: Sender<Message>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
    tap: tokio::task::JoinHandle<()>,
}

impl SchedulesRuntime {
    pub(crate) fn start(
        store: Option<Arc<dyn ScheduleStore>>,
        events: Sender<Event>,
        commands_tx: Sender<Command>,
        tz_offset_minutes: Option<i32>,
        handle: &tokio::runtime::Handle,
        groups: Arc<RwLock<Vec<SyncedGroup>>>,
        search: SearchClient,
    ) -> (Self, Sender<Event>) {
        let store = store.unwrap_or_else(|| Arc::new(MemoryScheduleStore::default()));
        let (messages, inbox) = async_channel::bounded(64);
        let (tapped_tx, tapped_rx) = async_channel::unbounded();
        let worker = Worker {
            store,
            book: ScheduleBook::default(),
            events: events.clone(),
            commands_tx,
            detected_offset: tz_offset_minutes,
            groups,
            search,
            inbox: messages.clone(),
            searches: tokio::task::JoinSet::new(),
        };
        let task = handle.spawn(worker.run(inbox));
        let tap_inbox = messages.clone();
        let tap = handle.spawn(tap_agent_lifecycle(tapped_rx, events, tap_inbox));
        (
            Self {
                messages,
                events: tapped_tx.clone(),
                task,
                tap,
            },
            tapped_tx,
        )
    }

    /// Closes the scheduled run for `session_id`, if any, with a plain reason.
    pub(crate) fn run_finished(&self, session_id: String, succeeded: bool, error: Option<String>) {
        let _ = self.messages.try_send(Message::RunFinished {
            session_id,
            succeeded,
            error,
        });
    }

    pub(crate) fn send(&self, command: ScheduleCommand) {
        if self
            .messages
            .try_send(Message::Command {
                command,
                reply: None,
            })
            .is_err()
        {
            let _ = self.events.try_send(Event::Schedule(ScheduleEvent::Error(
                "Too many schedule updates are pending. Wait briefly and try again.".into(),
            )));
        }
    }

    pub(crate) fn tools(&self) -> ScheduleTools {
        let messages = self.messages.clone();
        ScheduleTools::from_fn(move |command| {
            let messages = messages.clone();
            async move {
                let (reply, wait) = oneshot::channel();
                messages
                    .send(Message::Command {
                        command,
                        reply: Some(reply),
                    })
                    .await
                    .map_err(|_| "Schedules are not running in this session.".to_owned())?;
                let book = wait
                    .await
                    .map_err(|_| "The schedule helper stopped unexpectedly.".to_owned())??;
                Ok(json!({
                    "ok": true,
                    "schedules": book.schedules.iter().map(|item| json!({
                        "id": item.id,
                        "name": item.name,
                        "cadence": item.cadence_label(),
                        "status": item.status.label(),
                        "next_run": item.next_run_label(now()),
                        "prompt": item.prompt,
                        "send": item.send.as_ref().map(|send| json!({
                            "channel": send.channel,
                            "recipient": send.recipient,
                            "text": send.text,
                        })),
                        "research": item.research.as_ref().map(|research| json!({
                            "channel": research.channel,
                            "recipient": research.recipient,
                            "query": research.query,
                        })),
                    })).collect::<Vec<_>>(),
                }))
            }
        })
    }
}

impl Drop for SchedulesRuntime {
    fn drop(&mut self) {
        self.task.abort();
        self.tap.abort();
    }
}

async fn tap_agent_lifecycle(
    incoming: Receiver<Event>,
    outgoing: Sender<Event>,
    inbox: Sender<Message>,
) {
    while let Ok(event) = incoming.recv().await {
        match &event {
            Event::AgentCompleted { session_id } => {
                let _ = inbox
                    .send(Message::RunFinished {
                        session_id: session_id.clone(),
                        succeeded: true,
                        error: None,
                    })
                    .await;
            }
            Event::AgentError {
                session_id,
                message,
            } => {
                let _ = inbox
                    .send(Message::RunFinished {
                        session_id: session_id.clone(),
                        succeeded: false,
                        error: Some(message.clone()),
                    })
                    .await;
            }
            _ => {}
        }
        if outgoing.send(event).await.is_err() {
            break;
        }
    }
}

struct Worker {
    store: Arc<dyn ScheduleStore>,
    book: ScheduleBook,
    events: Sender<Event>,
    commands_tx: Sender<Command>,
    /// This computer's UTC offset, when the OS reported one at startup.
    detected_offset: Option<i32>,
    /// Groups the connections actor has stored. Create reads this; it does not send.
    groups: Arc<RwLock<Vec<SyncedGroup>>>,
    search: SearchClient,
    /// The worker's own inbox, so a finished search reports back like any message.
    inbox: Sender<Message>,
    /// Searches for due research tasks. They run beside the worker so one slow
    /// search never holds up other tasks; dropping the worker cancels them.
    searches: tokio::task::JoinSet<()>,
}

impl Worker {
    async fn run(mut self, inbox: Receiver<Message>) {
        match tokio::task::spawn_blocking({
            let store = self.store.clone();
            move || store.load()
        })
        .await
        {
            Ok(Ok(book)) => self.book = book,
            Ok(Err(error)) => {
                let _ = self
                    .events
                    .send(Event::Schedule(ScheduleEvent::Error(error.to_string())))
                    .await;
            }
            Err(_) => {
                let _ = self
                    .events
                    .send(Event::Schedule(ScheduleEvent::Error(
                        "Could not load saved schedules.".into(),
                    )))
                    .await;
            }
        }
        let closed = fail_stale_runs(&mut self.book, now());
        // Daylight saving or travel since the last session: keep 9:00 at 9:00.
        let moved = self
            .detected_offset
            .is_some_and(|offset| self.book.adopt_timezone(offset));
        if (closed || moved)
            && let Err(error) = self.persist().await
        {
            self.report_error(error).await;
        }
        let mut retry_at: Option<tokio::time::Instant> = None;
        loop {
            let wait = next_wake(&self.book, now()).max(retry_at.map_or(Duration::ZERO, |at| {
                at.saturating_duration_since(tokio::time::Instant::now())
            }));
            tokio::select! {
                message = inbox.recv() => {
                    let Ok(message) = message else { break };
                    self.handle(message).await;
                }
                Some(_) = self.searches.join_next(), if !self.searches.is_empty() => {}
                () = tokio::time::sleep(wait) => {
                    if let Err(error) = self.apply_tick(now()).await {
                        self.report_error(error).await;
                        self.publish_snapshot().await;
                        // A due task stays due after a failed write. Avoid hammering
                        // unavailable storage while still accepting manual commands.
                        retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(30));
                    } else {
                        retry_at = None;
                    }
                }
            }
        }
    }

    async fn handle(&mut self, message: Message) {
        match message {
            Message::RunFinished {
                session_id,
                succeeded,
                error,
            } => {
                if complete_run(&mut self.book, &session_id, succeeded, error, now())
                    && let Err(error) = self.persist_and_snapshot().await
                {
                    // The reply already finished; retain its truthful in-memory status.
                    self.report_error(error).await;
                    self.publish_snapshot().await;
                }
            }
            Message::Command { command, reply } => {
                let result = self.apply_command(command).await;
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
        }
    }

    async fn apply_command(&mut self, command: ScheduleCommand) -> Result<ScheduleBook, String> {
        let previous = self.book.clone();
        let result = self.apply_command_inner(command).await;
        if let Err(error) = &result {
            self.book = previous;
            self.report_error(error.clone()).await;
            self.publish_snapshot().await;
        }
        result
    }

    async fn apply_command_inner(
        &mut self,
        command: ScheduleCommand,
    ) -> Result<ScheduleBook, String> {
        let at = now();
        let offset = self.offset();
        let mut created = None;
        match command {
            ScheduleCommand::Load => {
                self.publish_snapshot().await;
                return Ok(self.book.clone());
            }
            ScheduleCommand::Create {
                name,
                cadence,
                prompt,
                send,
            } => {
                created = Some(
                    create_in_book(&mut self.book, &name, &cadence, &prompt, send, at, offset)
                        .map_err(|error| error.to_string())?,
                );
            }
            ScheduleCommand::CreateResearch {
                name,
                cadence,
                prompt,
                request,
            } => {
                let groups = self.groups.read().await.clone();
                created = Some(
                    create_research_in_book(
                        &mut self.book,
                        &name,
                        &cadence,
                        &prompt,
                        request,
                        &groups,
                        at,
                        offset,
                    )
                    .map_err(|error| error.to_string())?,
                );
            }
            ScheduleCommand::Pause { id } => {
                pause_in_book(&mut self.book, &id).map_err(|error| error.to_string())?;
            }
            ScheduleCommand::Resume { id } => {
                resume_in_book(&mut self.book, &id, at).map_err(|error| error.to_string())?;
            }
            ScheduleCommand::Delete { id } => {
                let _ = delete_in_book(&mut self.book, &id);
            }
            ScheduleCommand::RunNow { id, session_id } => {
                match run_now_in_book(&mut self.book, &id, session_id, at) {
                    Ok(Some(fire)) => {
                        self.persist_and_snapshot().await?;
                        self.dispatch_fire(fire).await;
                        return Ok(self.book.clone());
                    }
                    Ok(None) => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            ScheduleCommand::Tick { now } => {
                self.apply_tick(now).await?;
                return Ok(self.book.clone());
            }
            ScheduleCommand::FinishRun {
                session_id,
                succeeded,
                error,
            } => {
                complete_run(&mut self.book, &session_id, succeeded, error, at);
            }
        }
        self.persist_and_snapshot().await?;
        if let Some(schedule) = created {
            let _ = self
                .events
                .send(Event::Schedule(ScheduleEvent::Created {
                    schedule: Box::new(schedule),
                }))
                .await;
        }
        Ok(self.book.clone())
    }

    async fn apply_tick(&mut self, at: Timestamp) -> Result<(), String> {
        let previous = self.book.clone();
        let effect = tick(&mut self.book, at);
        if !effect.changed() {
            return Ok(());
        }
        if let Err(error) = self.persist_and_snapshot().await {
            self.book = previous;
            return Err(error);
        }
        for fire in effect.fire {
            self.dispatch_fire(fire).await;
        }
        Ok(())
    }

    async fn dispatch_fire(&mut self, fire: DueFire) {
        let _ = self
            .events
            .send(Event::Schedule(ScheduleEvent::Fired {
                schedule_id: fire.schedule_id,
                session_id: fire.session_id.clone(),
                name: fire.name,
            }))
            .await;
        if let Some(research) = fire.research {
            let search = self.search.clone();
            let commands = self.commands_tx.clone();
            let inbox = self.inbox.clone();
            self.searches.spawn(async move {
                let digest =
                    tokio::time::timeout(SEARCH_LIMIT, search.digest(&research.query)).await;
                let digest = digest
                    .unwrap_or_else(|_| Err("The search took too long to answer.".to_owned()));
                match digest {
                    Ok(summary) => {
                        let _ = commands
                            .send(Command::Connections(ConnectionCommand::SendScheduled {
                                session_id: fire.session_id,
                                channel: research.channel,
                                recipient: research.recipient,
                                text: summary,
                            }))
                            .await;
                    }
                    Err(error) => {
                        let _ = inbox
                            .send(Message::RunFinished {
                                session_id: fire.session_id,
                                succeeded: false,
                                error: Some(error),
                            })
                            .await;
                    }
                }
            });
            return;
        }
        let command = match fire.send {
            Some(send) => Command::Connections(ConnectionCommand::SendScheduled {
                session_id: fire.session_id,
                channel: send.channel,
                recipient: send.recipient,
                text: send.text,
            }),
            None => Command::RunPrompt {
                context: None,
                session_id: fire.session_id,
                prompt: fire.prompt,
            },
        };
        let _ = self.commands_tx.send(command).await;
    }

    /// The offset new tasks are saved with. Without an OS answer, follow the
    /// newest saved task rather than silently switching everything to UTC.
    fn offset(&self) -> i32 {
        self.detected_offset
            .or_else(|| {
                self.book
                    .schedules
                    .last()
                    .map(|item| item.tz_offset_minutes)
            })
            .unwrap_or(0)
    }

    async fn persist(&self) -> Result<(), String> {
        let store = self.store.clone();
        let book = self.book.clone();
        tokio::task::spawn_blocking(move || store.save(&book))
            .await
            .map_err(|_| "Could not save schedules.".to_owned())?
            .map_err(|error| error.to_string())
    }

    async fn report_error(&self, message: String) {
        let _ = self
            .events
            .send(Event::Schedule(ScheduleEvent::Error(message)))
            .await;
    }

    async fn persist_and_snapshot(&self) -> Result<(), String> {
        self.persist().await?;
        self.publish_snapshot().await;
        Ok(())
    }

    async fn publish_snapshot(&self) {
        let _ = self
            .events
            .send(Event::Schedule(snapshot_event(&self.book)))
            .await;
    }
}

fn next_wake(book: &ScheduleBook, at: Timestamp) -> Duration {
    let next = book
        .schedules
        .iter()
        .filter(|item| item.status == sovra_core::ScheduleStatus::Active)
        .map(|item| item.next_run_at.0)
        .min();
    match next {
        Some(due) if due <= at.0 => Duration::from_millis(50),
        Some(due) => {
            let wait = u64::try_from((due - at.0).min(60_000)).unwrap_or(60_000);
            Duration::from_millis(wait.max(50))
        }
        None => Duration::from_secs(60),
    }
}

fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| {
            i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
        });
    Timestamp(millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_loads_an_empty_book() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-sched-store-{}-{}",
            std::process::id(),
            now().0
        ));
        let path = dir.join("schedules.json");
        let store = JsonScheduleStore::new(&path);
        let book = store.load().expect("empty");
        assert_eq!(book.schedules, Vec::new());
        let mut written = ScheduleBook::default();
        create_in_book(
            &mut written,
            "Weekday briefing",
            "every weekday at 9",
            "Say hello",
            None,
            Timestamp(0),
            0,
        )
        .expect("create");
        store.save(&written).expect("save");
        let loaded = JsonScheduleStore::new(&path).load().expect("reload");
        assert_eq!(loaded.schedules.len(), 1);
        assert_eq!(loaded.schedules[0].name, "Weekday briefing");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_file_is_kept_before_anything_overwrites_it() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-sched-damaged-{}-{}",
            std::process::id(),
            now().0
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("schedules.json");
        std::fs::write(&path, b"{\"schedules\": [ cut off").expect("damaged");
        let store = JsonScheduleStore::new(&path);
        let error = store.load().expect_err("damaged file");
        assert!(error.0.contains("A copy was kept"), "{error}");
        store.save(&ScheduleBook::default()).expect("save");
        let kept: Vec<_> = std::fs::read_dir(&dir)
            .expect("list")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("unreadable"))
            .collect();
        assert_eq!(kept.len(), 1, "one copy of the damaged file");
        assert_eq!(
            std::fs::read(kept[0].path()).expect("copy"),
            b"{\"schedules\": [ cut off"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_slow_search_does_not_hold_up_other_tasks() {
        const HOUR: i64 = 3_600_000;
        let mut book = ScheduleBook::default();
        create_in_book(
            &mut book,
            "Plain",
            "every hour",
            "Say hi",
            None,
            Timestamp(0),
            0,
        )
        .expect("plain");
        // Built directly: saving a research task (group lookup) is covered elsewhere.
        let mut research = book.schedules[0].clone();
        "sched-research".clone_into(&mut research.id);
        "Research".clone_into(&mut research.name);
        research.research = Some(sovra_core::ResearchSend {
            channel: sovra_core::connections::ChannelKind::WhatsApp,
            recipient: "120363@g.us".into(),
            query: "news".into(),
        });
        // First in the book, so it is dispatched before the plain task.
        book.schedules.insert(0, research);
        let store = Arc::new(MemoryScheduleStore::default());
        store.save(&book).expect("seed");

        let (events_tx, events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let never_answers = SearchClient::from_fn(|_| std::future::pending());
        let (runtime, _tapped) = SchedulesRuntime::start(
            Some(store),
            events_tx,
            commands_tx,
            Some(0),
            &tokio::runtime::Handle::current(),
            Arc::new(RwLock::new(Vec::new())),
            never_answers,
        );
        runtime.send(ScheduleCommand::Tick {
            now: Timestamp(HOUR),
        });
        let dispatched = tokio::time::timeout(Duration::from_secs(5), commands.recv())
            .await
            .expect("the plain task is not held up by the search")
            .expect("command");
        assert!(
            matches!(&dispatched, Command::RunPrompt { prompt, .. } if prompt.contains("Say hi")),
            "{dispatched:?}"
        );
        runtime.send(ScheduleCommand::Load);
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(event) = events.recv().await {
                if let Event::Schedule(ScheduleEvent::Snapshot { runs, .. }) = event
                    && runs.len() == 2
                {
                    return;
                }
            }
        })
        .await
        .expect("the worker still answers while the search waits");
    }
}
