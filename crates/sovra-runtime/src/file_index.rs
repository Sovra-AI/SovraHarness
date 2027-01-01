//! Owned background scans. Cancellation bypasses the mutation queue; searches
//! run independently so an ongoing scan cannot block the command loop.

use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use async_channel::Sender;
use sovra_core::{
    Event,
    file_index::{FileIndex, IndexCommand, IndexError, IndexEvent, IndexedRoot, ScanObserver},
};
use tokio::sync::Notify;

mod discovery;
mod monitor;
mod semantic;

const QUEUE_FULL: &str =
    "Sovra is still busy with what you asked before. Wait a moment, then try again.";
const NO_FOLDERS: &str = "Your folders cannot be reached right now. Close Sovra and open it again.";
const TOO_LONG: &str = "This took too long. Try again, or look for something more exact.";
const CUT_OFF: &str = "Looking in your folders stopped unexpectedly. Try again.";
/// A request that came to the wrong place. Nobody can press their way to it.
const CANNOT: &str = "Sovra could not do that with your folders. Try again.";

#[derive(Default)]
struct Controls {
    cancellations: BTreeMap<String, Arc<AtomicBool>>,
    preferences: BTreeMap<String, bool>,
    reconfiguring: std::collections::BTreeSet<String>,
}
type SharedControls = Arc<Mutex<Controls>>;

const STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) struct IndexRuntime {
    pub(crate) reader: Option<Arc<dyn sovra_core::file_index::IndexedFiles>>,
    store: Option<Arc<dyn FileIndex>>,
    commands: Sender<IndexCommand>,
    events: Sender<Event>,
    controls: SharedControls,
    wake: Arc<Notify>,
    stopped: Arc<AtomicBool>,
    actor: Option<tokio::task::JoinHandle<()>>,
    discovery: Option<tokio::task::JoinHandle<()>>,
    semantic: Option<semantic::Runtime>,
    readers: Vec<tokio::task::JoinHandle<()>>,
    handle: tokio::runtime::Handle,
}

/// The connected folders, for somebody who is not at the window.
#[derive(Clone)]
pub(crate) struct Folders {
    store: Arc<dyn FileIndex>,
    controls: SharedControls,
    events: Sender<Event>,
}

impl Folders {
    pub(crate) fn store(&self) -> &Arc<dyn FileIndex> {
        &self.store
    }

    /// Whether a reading of this folder runs or waits for its turn.
    pub(crate) fn is_queued(&self, root_id: &str) -> bool {
        self.controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cancellations
            .contains_key(root_id)
    }

    /// Answers one question, and tells the window. Blocks on the disk.
    pub(crate) fn review(&self, proposal_id: u64, approve: bool) -> Result<(), IndexError> {
        let event = review(self.store.as_ref(), proposal_id, approve)?;
        let _ = self.events.try_send(Event::FileIndex(event));
        Ok(())
    }
}

fn review(
    store: &dyn FileIndex,
    proposal_id: u64,
    approve: bool,
) -> Result<IndexEvent, IndexError> {
    knowledge(store)?
        .decide(proposal_id, approve)
        .map(|_| IndexEvent::KnowledgeReviewed {
            proposal_id,
            accepted: approve,
        })
}

impl IndexRuntime {
    pub(crate) fn start(
        store: Option<Arc<dyn FileIndex>>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
        repository: Option<sovra_providers::ModelRepository>,
        built_in: Option<sovra_core::BuiltInSearchHelper>,
    ) -> Self {
        let controls = Arc::new(Mutex::new(Controls::default()));
        // Told whenever a folder's saved content may have changed, so the
        // background workers can rest in between instead of asking on a timer.
        // Each has its own, because one notice wakes one worker.
        let content = Arc::new(Notify::new());
        let passages = Arc::new(Notify::new());
        let semantic = store
            .as_ref()
            .filter(|s| s.semantic().is_some())
            .map(|store| {
                semantic::Runtime::start(
                    store.clone(),
                    repository,
                    built_in,
                    events.clone(),
                    handle,
                    discovery::Wake {
                        content: Arc::clone(&passages),
                        controls: controls.clone(),
                    },
                )
            });
        let discovery = store.as_ref().filter(|s| s.automatic().is_some()).map(|s| {
            discovery::start(
                s.clone(),
                events.clone(),
                handle,
                discovery::Wake {
                    content: Arc::clone(&content),
                    controls: controls.clone(),
                },
            )
        });
        let reader = store.as_ref().map(|store| {
            Arc::new(Reader(
                store.clone(),
                semantic.as_ref().map(|s| s.service.clone()),
                events.clone(),
            )) as Arc<dyn sovra_core::file_index::IndexedFiles>
        });
        let (commands, receiver) = async_channel::bounded(16);
        let wake = Arc::new(Notify::new());
        let stopped = Arc::new(AtomicBool::new(false));
        let actor = handle.spawn({
            let store = store.clone();
            let events = events.clone();
            let controls = controls.clone();
            let wake = Arc::clone(&wake);
            let stopped = stopped.clone();
            async move {
                let Some(store) = store else {
                    return;
                };
                let content = [content, passages];
                run_actor(store, receiver, events, controls, wake, stopped, content).await;
            }
        });
        Self {
            reader,
            store,
            commands,
            events,
            controls,
            wake,
            stopped,
            actor: Some(actor),
            discovery,
            semantic,
            readers: vec![],
            handle: handle.clone(),
        }
    }

    pub(crate) fn folders(&self) -> Option<Folders> {
        self.store.as_ref().map(|store| Folders {
            store: store.clone(),
            controls: self.controls.clone(),
            events: self.events.clone(),
        })
    }

    /// Connects folders a project asked for, behind whatever is already queued.
    pub(crate) fn adder(&self) -> Option<Sender<IndexCommand>> {
        self.store.as_ref().map(|_| self.commands.clone())
    }

    pub(crate) fn send(&mut self, command: IndexCommand) {
        let Some(store) = self.store.clone() else {
            let _ = self
                .events
                .try_send(Event::FileIndex(read_failure(&command, NO_FOLDERS.into())));
            return;
        };
        // These two change things at once and are then queued. With no room in
        // the queue they are refused before anything changes: a scan stopped,
        // or a folder marked as being set up, for a request that never runs
        // would stay that way.
        if matches!(
            command,
            IndexCommand::SetScanOptions { .. } | IndexCommand::Remove { .. }
        ) && self.commands.is_full()
        {
            self.error(QUEUE_FULL);
            return;
        }
        match &command {
            IndexCommand::SetScanOptions { root_id, .. } => {
                let mut controls = self
                    .controls
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                controls.reconfiguring.insert(root_id.clone());
                if let Some(token) = controls.cancellations.get(root_id) {
                    token.store(true, Ordering::Relaxed);
                }
            }
            IndexCommand::ConfigureSemantic { root_id, target } => {
                let result = self
                    .semantic
                    .as_ref()
                    .ok_or_else(|| {
                        IndexError("Set up a helper for search by meaning in Models first.".into())
                    })
                    .and_then(|s| s.configure(root_id.clone(), target.clone()));
                if let Err(error) = result {
                    self.error(&error.to_string());
                }
                return;
            }
            IndexCommand::Cancel { root_id } | IndexCommand::Remove { root_id } => {
                if matches!(command, IndexCommand::Remove { .. })
                    && let Some(semantic) = &self.semantic
                {
                    semantic.revoke(root_id);
                }
                let mut controls = self
                    .controls
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                controls.reconfiguring.remove(root_id);
                controls.preferences.insert(root_id.clone(), false);
                if let Some(token) = controls.cancellations.get(root_id) {
                    token.store(true, Ordering::Relaxed);
                }
                if matches!(command, IndexCommand::Cancel { .. }) {
                    // Pause is not a queued scan. Wake the actor so it does not
                    // wait out a skipped one-second tick.
                    self.wake.notify_one();
                    return;
                }
            }
            IndexCommand::SetTrainOk { root_id, enabled } => {
                // Not queued behind scans: the mark is stored on its own, so a
                // switch answers at once even while the folder is being read.
                let (root_id, enabled) = (root_id.clone(), *enabled);
                let events = self.events.clone();
                self.readers.retain(|task| !task.is_finished());
                self.readers.push(self.handle.spawn(async move {
                    let result = tokio::task::spawn_blocking(move || {
                        store.set_train_ok(&root_id, enabled)?;
                        store.list()
                    })
                    .await;
                    let event = match result {
                        Ok(Ok(roots)) => IndexEvent::Roots(roots),
                        Ok(Err(error)) => IndexEvent::Error(error.to_string()),
                        Err(_) => IndexEvent::Error(
                            "Sovra couldn't change OK to train on. Try again.".into(),
                        ),
                    };
                    let _ = events.try_send(Event::FileIndex(event));
                }));
                return;
            }
            IndexCommand::SetAutoRefresh { root_id, enabled } => {
                let mut controls = self
                    .controls
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                controls.reconfiguring.remove(root_id);
                controls.preferences.insert(root_id.clone(), *enabled);
                if !enabled && let Some(token) = controls.cancellations.get(root_id) {
                    token.store(true, Ordering::Relaxed);
                }
                self.wake.notify_one();
                return;
            }
            IndexCommand::Refresh { root_id } => {
                let mut controls = self
                    .controls
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let tokens = &mut controls.cancellations;
                if tokens.contains_key(root_id) {
                    return;
                }
                tokens.insert(root_id.clone(), Arc::new(AtomicBool::new(false)));
            }
            IndexCommand::List
            | IndexCommand::ListAnswers { .. }
            | IndexCommand::SaveAnswer(_)
            | IndexCommand::RemoveAnswer(_)
            | IndexCommand::FileVersions { .. }
            | IndexCommand::ReadVersion { .. }
            | IndexCommand::Report { .. }
            | IndexCommand::Browse { .. }
            | IndexCommand::Preview { .. }
            | IndexCommand::Search { .. }
            | IndexCommand::BrowseFindings { .. }
            | IndexCommand::BrowseKnowledge { .. }
            | IndexCommand::KnowledgeEvidence { .. }
            | IndexCommand::ListKnowledge
            | IndexCommand::ReviewKnowledge { .. } => {
                self.readers.retain(|task| !task.is_finished());
                if self.readers.len() >= 4 {
                    let _ = self
                        .events
                        .try_send(Event::FileIndex(read_failure(&command, QUEUE_FULL.into())));
                    return;
                }
                let events = self.events.clone();
                let reader = self.reader.clone();
                self.readers.push(self.handle.spawn(async move {
                    if let IndexCommand::Search { request_id, query } = command {
                        if let Some(reader) = reader {
                            match reader.search_report(query).await {
                                Ok(result) => {
                                    let _ =
                                        events.try_send(Event::FileIndex(IndexEvent::Results {
                                            request_id,
                                            passages: result.passages,
                                        }));
                                    // The notices are worded for a helper.
                                    let told: Vec<_> = result
                                        .notices
                                        .iter()
                                        .filter_map(|notice| {
                                            sovra_core::file_index::semantic::for_person(notice)
                                        })
                                        .collect();
                                    if !told.is_empty() {
                                        let _ = events.try_send(Event::FileIndex(
                                            IndexEvent::SearchNotice {
                                                request_id,
                                                message: told.join(" "),
                                            },
                                        ));
                                    }
                                }
                                Err(error) => {
                                    let _ = events.try_send(Event::FileIndex(IndexEvent::Error(
                                        error.to_string(),
                                    )));
                                }
                            }
                        }
                        return;
                    }
                    let pending = command.clone();
                    let result = tokio::task::spawn_blocking(move || match command {
                        IndexCommand::Report { request_id, query } => Ok(IndexEvent::Reported {
                            request_id,
                            result: store.report(&query),
                        }),
                        IndexCommand::Browse { request_id, query } => Ok(IndexEvent::Browsed {
                            request_id,
                            result: store.catalogue(&query),
                        }),
                        IndexCommand::Preview {
                            request_id,
                            reference,
                        } => Ok(IndexEvent::Previewed {
                            request_id,
                            result: store.read(&reference),
                        }),
                        IndexCommand::Search { request_id, query } => {
                            store.search(&query).map(|passages| IndexEvent::Results {
                                request_id,
                                passages,
                            })
                        }
                        IndexCommand::List => store.list().map(IndexEvent::Roots),
                        IndexCommand::SaveAnswer(reference) => {
                            store.save_answer(&reference).map(IndexEvent::AnswerSaved)
                        }
                        IndexCommand::RemoveAnswer(reference) => store
                            .remove_answer(&reference)
                            .map(|()| IndexEvent::AnswerRemoved(reference)),
                        IndexCommand::FileVersions { request_id, query } => {
                            Ok(IndexEvent::FileVersions {
                                request_id,
                                result: store.history(&query).map(Into::into),
                            })
                        }
                        IndexCommand::ReadVersion {
                            request_id,
                            reference,
                        } => Ok(IndexEvent::VersionRead {
                            request_id,
                            result: store
                                .read_history(&reference)
                                .map(|read| (read.reference, read.passage)),
                        }),
                        IndexCommand::ListAnswers { before } => store
                            .saved_answers(before)
                            .map(|page| IndexEvent::SavedAnswers { before, page }),
                        IndexCommand::BrowseFindings {
                            request_id,
                            kind,
                            before,
                        } => Ok(IndexEvent::Findings {
                            request_id,
                            result: store
                                .automatic()
                                .ok_or_else(|| {
                                    IndexError(
                                        "What Sovra found in your files cannot be shown right now."
                                            .into(),
                                    )
                                })
                                .and_then(|index| index.findings(kind, before)),
                        }),
                        IndexCommand::BrowseKnowledge { request_id, query } => {
                            Ok(IndexEvent::KnowledgeBrowsed {
                                request_id,
                                result: query
                                    .validate()
                                    .and_then(|()| knowledge(store.as_ref())?.query(&query)),
                            })
                        }
                        IndexCommand::KnowledgeEvidence { request_id, id } => {
                            Ok(IndexEvent::KnowledgeEvidence {
                                request_id,
                                result: knowledge(store.as_ref())?.evidence(id).map(Box::new),
                            })
                        }
                        IndexCommand::ListKnowledge => knowledge(store.as_ref())?
                            .pending()
                            .map(IndexEvent::KnowledgePending),
                        IndexCommand::ReviewKnowledge {
                            proposal_id,
                            approve,
                        } => review(store.as_ref(), proposal_id, approve),
                        IndexCommand::AddRoot { .. }
                        | IndexCommand::AddRoots { .. }
                        | IndexCommand::SetScanOptions { .. }
                        | IndexCommand::Refresh { .. }
                        | IndexCommand::Cancel { .. }
                        | IndexCommand::Remove { .. }
                        | IndexCommand::SetAutoRefresh { .. }
                        | IndexCommand::SetTrainOk { .. }
                        | IndexCommand::ConfigureSemantic { .. } => Err(IndexError(CANNOT.into())),
                    })
                    .await;
                    match result {
                        Ok(Ok(event)) => {
                            let _ = events.try_send(Event::FileIndex(event));
                        }
                        Ok(Err(error)) => {
                            let _ = events.try_send(Event::FileIndex(read_failure(
                                &pending,
                                error.to_string(),
                            )));
                        }
                        Err(error) => {
                            let _ = events.try_send(Event::FileIndex(read_failure(
                                &pending,
                                error.to_string(),
                            )));
                        }
                    }
                }));
                return;
            }
            IndexCommand::AddRoot { .. } | IndexCommand::AddRoots { .. } => {}
        }
        if let Err(error) = self.commands.try_send(command) {
            if let IndexCommand::Refresh { root_id } = error.into_inner() {
                self.controls
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .cancellations
                    .remove(&root_id);
            }
            self.error(QUEUE_FULL);
        }
    }

    fn error(&self, message: &str) {
        let _ = self
            .events
            .try_send(Event::FileIndex(IndexEvent::Error(message.into())));
    }

    pub(crate) async fn stop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        {
            let mut controls = self
                .controls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            controls.reconfiguring.clear();
            for token in controls.cancellations.values() {
                token.store(true, Ordering::Relaxed);
            }
        }
        self.commands.close();
        self.wake.notify_waiters();
        drop(self.semantic.take());
        if let Some(task) = self.discovery.take() {
            task.abort();
            let _ = tokio::time::timeout(STOP_TIMEOUT, task).await;
        }
        for task in self.readers.drain(..) {
            task.abort();
            let _ = tokio::time::timeout(STOP_TIMEOUT, task).await;
        }
        if let Some(mut actor) = self.actor.take() {
            let abort = actor.abort_handle();
            if tokio::time::timeout(STOP_TIMEOUT, &mut actor)
                .await
                .is_err()
            {
                abort.abort();
            }
        }
    }
}

async fn run_actor(
    store: Arc<dyn FileIndex>,
    receiver: async_channel::Receiver<IndexCommand>,
    events: Sender<Event>,
    controls: SharedControls,
    wake: Arc<Notify>,
    stopped: Arc<AtomicBool>,
    content: [Arc<Notify>; 2],
) {
    let mut monitors = monitor::Monitors::new(events.clone());
    let initial = store.clone();
    let roots = tokio::task::spawn_blocking(move || {
        initial.recover()?;
        initial.list()
    })
    .await;
    match roots {
        Ok(Ok(roots)) => {
            if events
                .send(Event::FileIndex(IndexEvent::Roots(roots.clone())))
                .await
                .is_err()
            {
                return;
            }
            let answer_store = store.clone();
            let answer_page = tokio::task::spawn_blocking(move || answer_store.saved_answers(None))
                .await
                .map(|r| r.map(|page| IndexEvent::SavedAnswers { before: None, page }));
            if events
                .send(Event::FileIndex(worker_event(answer_page)))
                .await
                .is_err()
            {
                return;
            }
            let knowledge_store = store.clone();
            let pending = tokio::task::spawn_blocking(move || {
                knowledge_store.knowledge().map_or_else(
                    || Ok(vec![]),
                    sovra_core::file_index::graph::FileKnowledge::pending,
                )
            })
            .await;
            report(
                pending.map(|r| r.map(IndexEvent::KnowledgePending)),
                &events,
            );
            monitors.sync(&store, &roots, None).await;
        }
        result => report(result.map(|r| r.map(IndexEvent::Roots)), &events),
    }
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if stopped.load(Ordering::Relaxed) {
            break;
        }
        let preferences = {
            let mut control = controls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut control.preferences)
        };
        if !preferences.is_empty() {
            for (id, enabled) in &preferences {
                monitors.set_enabled(id, *enabled);
            }
            let work_store = store.clone();
            let work_events = events.clone();
            let result = tokio::task::spawn_blocking(move || {
                for (id, enabled) in preferences {
                    if let Err(error) = work_store.set_auto_refresh(&id, enabled) {
                        // Removing a folder also pauses it. Once it is gone
                        // there is no preference left to save, and no error.
                        let gone = work_store
                            .list()
                            .is_ok_and(|roots| roots.iter().all(|root| root.id != id));
                        if gone {
                            continue;
                        }
                        let message = if enabled { error.to_string() } else {
                            format!("Updates are paused until you close Sovra. This could not be saved for the next time: {error}")
                        };
                        let _ = work_events.try_send(Event::FileIndex(IndexEvent::Error(message)));
                    }
                }
                work_store.list()
            })
            .await;
            match result {
                Ok(Ok(roots)) => {
                    let _ = events.try_send(Event::FileIndex(IndexEvent::Roots(roots.clone())));
                    monitors.sync(&store, &roots, None).await;
                }
                result => report(result.map(|r| r.map(IndexEvent::Roots)), &events),
            }
        }
        let due = monitors.due();
        let mut unattended = false;
        let command = tokio::select! {
            biased;
            // Preference edits are stored beside the queue. A stored permit
            // still fires if the edit landed before this wait.
            () = wake.notified() => {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                continue;
            }
            command = receiver.recv() => match command {
                Ok(command) => command,
                Err(_) => break,
            },
            () = std::future::ready(()), if due.is_some() => {
                let root_id = due.expect("ready scan branch requires a due folder");
                let mut control = controls.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if control.preferences.get(&root_id) == Some(&false) || control.cancellations.contains_key(&root_id) {
                    continue;
                }
                control.cancellations.insert(root_id.clone(), Arc::new(AtomicBool::new(false)));
                unattended = true;
                IndexCommand::Refresh { root_id }
            },
            _ = interval.tick() => continue,
        };
        let requested = match &command {
            IndexCommand::AddRoot { path } => Some(path.clone()),
            _ => None,
        };
        if let IndexCommand::Refresh { root_id } = &command {
            monitors.started(root_id);
        }
        let work_store = store.clone();
        let work_controls = controls.clone();
        let work_events = events.clone();
        let work_stopped = stopped.clone();
        let work_handle = tokio::runtime::Handle::current();
        // Before, so analysis keeps pace with a long scan; after, so it sees
        // the finished result.
        for worker in &content {
            worker.notify_one();
        }
        let result = tokio::task::spawn_blocking(move || {
            mutate(
                &work_store,
                command,
                &work_controls,
                work_stopped,
                work_events,
                work_handle,
                unattended,
            )
        })
        .await;
        for worker in &content {
            worker.notify_one();
        }
        if stopped.load(Ordering::Relaxed) {
            break;
        }
        if let Some(path) = requested {
            // A removed or inaccessible folder can fail before there is an
            // IndexedRoot. Don't leave a stale “Scanned” badge in the project.
            let status = match &result {
                Ok(Ok((roots, _))) => roots
                    .iter()
                    .find(|root| root.path == path)
                    .map_or(sovra_core::file_index::IndexStatus::Failed, |root| {
                        root.status
                    }),
                _ => sovra_core::file_index::IndexStatus::Failed,
            };
            let _ = events
                .send(Event::FileIndex(IndexEvent::RootRequest { path, status }))
                .await;
        }
        match result {
            Ok(Ok((roots, scanned))) => {
                let _ = events.try_send(Event::FileIndex(IndexEvent::Roots(roots.clone())));
                monitors.sync(&store, &roots, scanned.as_deref()).await;
            }
            result => report(
                result.map(|r| r.map(|(roots, _)| IndexEvent::Roots(roots))),
                &events,
            ),
        }
    }
}

fn mutate(
    store: &Arc<dyn FileIndex>,
    command: IndexCommand,
    controls: &SharedControls,
    stopped: Arc<AtomicBool>,
    events: Sender<Event>,
    handle: tokio::runtime::Handle,
    unattended: bool,
) -> Result<(Vec<IndexedRoot>, Option<String>), IndexError> {
    let root_id = match command {
        IndexCommand::SetScanOptions { root_id, options } => {
            controls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .reconfiguring
                .remove(&root_id);
            store.set_scan_options(&root_id, options)?;
            Some(root_id)
        }
        IndexCommand::AddRoot { path } => Some(store.add_root(&path)?.id),
        IndexCommand::AddRoots { paths } => {
            add_folders(store.as_ref(), paths, &stopped, &events);
            // Register the whole selection before scans start. Monitor scheduling
            // owns the work and honours Pause/Remove between individual scans.
            None
        }
        IndexCommand::Refresh { root_id } => Some(root_id),
        IndexCommand::Remove { root_id } => {
            store.remove(&root_id)?;
            None
        }
        IndexCommand::List
        | IndexCommand::ListAnswers { .. }
        | IndexCommand::SaveAnswer(_)
        | IndexCommand::RemoveAnswer(_)
        | IndexCommand::FileVersions { .. }
        | IndexCommand::ReadVersion { .. }
        | IndexCommand::Report { .. }
        | IndexCommand::Browse { .. }
        | IndexCommand::Preview { .. }
        | IndexCommand::Cancel { .. }
        | IndexCommand::SetAutoRefresh { .. }
        | IndexCommand::SetTrainOk { .. }
        | IndexCommand::Search { .. }
        | IndexCommand::ConfigureSemantic { .. }
        | IndexCommand::BrowseFindings { .. }
        | IndexCommand::BrowseKnowledge { .. }
        | IndexCommand::KnowledgeEvidence { .. }
        | IndexCommand::ListKnowledge
        | IndexCommand::ReviewKnowledge { .. } => {
            return Err(IndexError(CANNOT.into()));
        }
    };
    if let Some(id) = &root_id {
        let token = {
            let mut control = controls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            control
                .cancellations
                .entry(id.clone())
                .or_insert_with(|| Arc::new(AtomicBool::new(false)))
                .clone()
        };
        let observer = Observer {
            root_id: id.clone(),
            last_progress: Arc::default(),
            controls: controls.clone(),
            token,
            stopped,
            events,
            handle,
            unattended,
        };
        let result = store.scan(id, &observer);
        controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cancellations
            .remove(id);
        result?;
    }
    Ok((store.list()?, root_id))
}

fn read_failure(command: &IndexCommand, message: String) -> IndexEvent {
    match command {
        IndexCommand::BrowseFindings { request_id, .. } => IndexEvent::Findings {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::BrowseKnowledge { request_id, .. } => IndexEvent::KnowledgeBrowsed {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::KnowledgeEvidence { request_id, .. } => IndexEvent::KnowledgeEvidence {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::Report { request_id, .. } => IndexEvent::Reported {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::Browse { request_id, .. } => IndexEvent::Browsed {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::Preview { request_id, .. } => IndexEvent::Previewed {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::FileVersions { request_id, .. } => IndexEvent::FileVersions {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::ReadVersion { request_id, .. } => IndexEvent::VersionRead {
            request_id: *request_id,
            result: Err(IndexError(message)),
        },
        IndexCommand::ReviewKnowledge { proposal_id, .. } => IndexEvent::KnowledgeNotReviewed {
            proposal_id: *proposal_id,
            why: message.into(),
        },
        IndexCommand::List
        | IndexCommand::ListAnswers { .. }
        | IndexCommand::SaveAnswer(_)
        | IndexCommand::RemoveAnswer(_)
        | IndexCommand::ListKnowledge
        | IndexCommand::AddRoot { .. }
        | IndexCommand::AddRoots { .. }
        | IndexCommand::Refresh { .. }
        | IndexCommand::Cancel { .. }
        | IndexCommand::SetAutoRefresh { .. }
        | IndexCommand::SetTrainOk { .. }
        | IndexCommand::SetScanOptions { .. }
        | IndexCommand::ConfigureSemantic { .. }
        | IndexCommand::Remove { .. }
        | IndexCommand::Search { .. } => IndexEvent::Error(message),
    }
}

fn add_folders(
    store: &dyn FileIndex,
    paths: Vec<std::path::PathBuf>,
    stopped: &AtomicBool,
    events: &Sender<Event>,
) {
    use sovra_core::file_index::{FolderAddFailure, FolderAddition};
    let mut result = FolderAddition::default();
    let mut seen = std::collections::BTreeSet::new();
    let mut connected = std::collections::BTreeSet::new();
    for path in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        if stopped.load(Ordering::Relaxed) {
            break;
        }
        match store.add_root(&path) {
            Ok(root) => {
                if connected.insert(root.id.clone()) {
                    result.added.push(root.path.clone());
                    let _ = events.try_send(Event::FileIndex(IndexEvent::Progress(root)));
                }
            }
            Err(error) => result.failed.push(FolderAddFailure {
                path,
                reason: error.to_string(),
            }),
        }
    }
    let _ = events.try_send(Event::FileIndex(IndexEvent::FoldersAdded(result)));
}

#[derive(Debug)]
struct Reader(
    Arc<dyn FileIndex>,
    Option<Arc<semantic::Service>>,
    Sender<Event>,
);

fn knowledge(
    store: &dyn FileIndex,
) -> Result<&dyn sovra_core::file_index::graph::FileKnowledge, IndexError> {
    store.knowledge().ok_or_else(|| {
        IndexError("What Sovra knows from your files cannot be shown right now.".into())
    })
}

fn automatic(
    store: &dyn FileIndex,
) -> Result<&dyn sovra_core::file_index::automatic::AutomaticIndex, IndexError> {
    store.automatic().ok_or_else(|| {
        IndexError("What Sovra found in your files cannot be shown right now.".into())
    })
}

#[async_trait::async_trait]
impl sovra_core::file_index::IndexedFiles for Reader {
    async fn propose_knowledge(
        &self,
        draft: sovra_core::file_index::graph::GraphDraft,
        origin: sovra_core::file_index::graph::GraphOrigin,
    ) -> Result<sovra_core::file_index::graph::KnowledgeProposal, IndexError> {
        let store = self.0.clone();
        let (proposal, pending) = retrieve(move || {
            let graph = knowledge(store.as_ref())?;
            let proposal = graph.propose(&draft, &origin)?;
            Ok((proposal, graph.pending()?))
        })
        .await?;
        let _ = self
            .2
            .try_send(Event::FileIndex(IndexEvent::KnowledgePending(pending)));
        Ok(proposal)
    }
    async fn knowledge(
        &self,
        query: sovra_core::file_index::graph::GraphQuery,
    ) -> Result<sovra_core::file_index::graph::GraphPage, IndexError> {
        let store = self.0.clone();
        retrieve(move || knowledge(store.as_ref())?.query(&query)).await
    }
    async fn knowledge_evidence(
        &self,
        id: u64,
    ) -> Result<sovra_core::file_index::graph::GraphEvidence, IndexError> {
        let store = self.0.clone();
        retrieve(move || knowledge(store.as_ref())?.evidence(id)).await
    }
    async fn discoveries(
        &self,
    ) -> Result<sovra_core::file_index::automatic::DiscoveryOverview, IndexError> {
        let store = self.0.clone();
        retrieve(move || {
            automatic(store.as_ref())?
                .overview(None)?
                .ok_or_else(|| IndexError("Sovra has not finished sorting files yet.".into()))
        })
        .await
    }
    async fn findings(
        &self,
        query: sovra_core::file_index::automatic::FindingQuery,
    ) -> Result<sovra_core::file_index::automatic::FindingPage, IndexError> {
        let store = self.0.clone();
        retrieve(move || automatic(store.as_ref())?.search(&query)).await
    }
    async fn search_report(
        &self,
        query: sovra_core::file_index::IndexQuery,
    ) -> Result<sovra_core::file_index::semantic::SearchReport, IndexError> {
        if let Some(service) = &self.1 {
            return service.search(query).await;
        }
        let store = self.0.clone();
        let passages = retrieve(move || store.search(&query)).await?;
        Ok(sovra_core::file_index::semantic::SearchReport {
            passages,
            notices: vec![],
        })
    }
    async fn history(
        &self,
        query: sovra_core::file_index::FileHistoryQuery,
    ) -> Result<sovra_core::file_index::FileHistory, IndexError> {
        let store = self.0.clone();
        retrieve(move || store.history(&query)).await
    }
    async fn read_history(
        &self,
        reference: sovra_core::file_index::HistoryPassageRef,
    ) -> Result<sovra_core::file_index::HistoricalPassage, IndexError> {
        let store = self.0.clone();
        retrieve(move || store.read_history(&reference)).await
    }
    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        let store = self.0.clone();
        retrieve(move || store.list()).await
    }
    async fn catalogue(
        &self,
        query: sovra_core::file_index::CatalogQuery,
    ) -> Result<sovra_core::file_index::CatalogPage, IndexError> {
        let store = self.0.clone();
        retrieve(move || store.catalogue(&query)).await
    }

    async fn search(
        &self,
        query: sovra_core::file_index::IndexQuery,
    ) -> Result<Vec<sovra_core::file_index::IndexPassage>, IndexError> {
        self.search_report(query).await.map(|r| r.passages)
    }
    async fn read(
        &self,
        reference: sovra_core::file_index::PassageRef,
    ) -> Result<sovra_core::file_index::IndexPassage, IndexError> {
        let store = self.0.clone();
        retrieve(move || store.read(&reference)).await
    }
}

async fn retrieve<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, IndexError> + Send + 'static,
) -> Result<T, IndexError> {
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tokio::task::spawn_blocking(work),
    )
    .await
    .map_err(|_| IndexError(TOO_LONG.into()))?
    .map_err(|_| IndexError(CUT_OFF.into()))?
}

impl Drop for IndexRuntime {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        if let Some(actor) = &self.actor {
            actor.abort();
        }
        if let Some(task) = &self.discovery {
            task.abort();
        }
        for task in &self.readers {
            task.abort();
        }
    }
}

#[derive(Clone)]
struct Observer {
    root_id: String,
    last_progress: Arc<Mutex<Option<std::time::Instant>>>,
    controls: SharedControls,
    token: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    events: Sender<Event>,
    handle: tokio::runtime::Handle,
    unattended: bool,
}
impl ScanObserver for Observer {
    fn unattended(&self) -> bool {
        self.unattended
    }
    fn watch_cancellation(
        &self,
        signal: Arc<dyn Fn() + Send + Sync>,
    ) -> Option<Box<dyn sovra_core::file_index::ScanCancellationWatch>> {
        if self.cancelled() {
            signal();
            return None;
        }
        let observer = self.clone();
        // Scoped document-reader threads do not inherit Tokio's thread-local
        // context. Keep the owning runtime handle from the scan actor.
        let task = self.handle.spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(25));
            loop {
                interval.tick().await;
                if observer.cancelled() {
                    signal();
                    break;
                }
            }
        });
        Some(Box::new(DecoderCancellation(task)))
    }
    fn cancellation(&self) -> Option<sovra_core::file_index::ScanCancellation> {
        use sovra_core::file_index::ScanCancellation;
        if self.stopped.load(Ordering::Relaxed) {
            Some(ScanCancellation::Interrupted)
        } else if self.token.load(Ordering::Relaxed) {
            let controls = self
                .controls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Some(if controls.reconfiguring.contains(&self.root_id) {
                ScanCancellation::Interrupted
            } else {
                ScanCancellation::Requested
            })
        } else {
            None
        }
    }
    fn progress(&self, root: &IndexedRoot) {
        // Coalesce fast batches before cloning their paths and issue lists into UI events.
        if root.status == sovra_core::file_index::IndexStatus::Scanning {
            let mut last = self
                .last_progress
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if last.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(200)) {
                return;
            }
            *last = Some(std::time::Instant::now());
        }
        let _ = self
            .events
            .try_send(Event::FileIndex(IndexEvent::Progress(root.clone())));
    }
}

struct DecoderCancellation(tokio::task::JoinHandle<()>);
impl sovra_core::file_index::ScanCancellationWatch for DecoderCancellation {}
impl Drop for DecoderCancellation {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn report(
    result: Result<Result<IndexEvent, IndexError>, tokio::task::JoinError>,
    events: &Sender<Event>,
) {
    let _ = events.try_send(Event::FileIndex(worker_event(result)));
}

fn worker_event(
    result: Result<Result<IndexEvent, IndexError>, tokio::task::JoinError>,
) -> IndexEvent {
    match result {
        Ok(Ok(event)) => event,
        Ok(Err(error)) => IndexEvent::Error(error.to_string()),
        Err(_) => IndexEvent::Error(
            "Reading this folder stopped unexpectedly. Read it again to retry.".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: these stand on the pages of Knowledge. They named buttons that
    /// are not there any more, and words only the makers use.
    #[test]
    fn what_goes_wrong_is_said_in_words_a_person_uses() {
        for words in [QUEUE_FULL, NO_FOLDERS, TOO_LONG, CUT_OFF, CANNOT] {
            let low = words.to_lowercase();
            for old in [
                "index",
                "refresh",
                "query",
                "retry",
                "queue",
                "operation",
                "session",
            ] {
                assert!(!low.contains(old), "{old}: {words}");
            }
            assert!(
                low.contains("try again") || low.contains("open it again"),
                "it says what to do: {words}"
            );
        }
    }
}
