//! Bounded parallel extraction with ordered, revision-checked consolidation; no model work runs on the command loop.

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, Sender};
use sovra_adk::AdkHarness;
use sovra_core::{
    EpisodeKind, Event, MEMORY_LEASE_MILLIS, MEMORY_RETRY_MILLIS, MemoryClaim, MemoryEvent,
    MemoryInput, MemorySearch, MemoryStatus, MemoryStore, NewEpisode, RecallQuery,
    consolidation_context, fuse_rrf,
};
use tokio::sync::{Mutex, Semaphore, watch};
use tokio::task::JoinSet;

#[derive(Clone, Default)]
pub(crate) struct Selection {
    initialized: bool,
    enabled: bool,
    harness: Option<AdkHarness>,
    /// The AI answers one request after the other, so a chat's turn waits for whatever is
    /// asked of it here.
    one_at_a_time: bool,
    pause_epoch: u64,
}

impl Selection {
    /// How remembering stands, as far as the settings say.
    fn status(&self) -> MemoryStatus {
        if !self.initialized {
            MemoryStatus::Loading
        } else if !self.enabled {
            MemoryStatus::Paused
        } else if self.harness.is_none() {
            MemoryStatus::WaitingForModel
        } else {
            MemoryStatus::Ready
        }
    }
}

#[derive(Clone)]
pub(crate) struct MemoryControl {
    sender: watch::Sender<Selection>,
    requested: Arc<AtomicBool>,
    recall_changes: watch::Sender<u64>,
    /// Moves when something other than the worker put a job in the queue.
    work: watch::Sender<u64>,
    standing: crate::recalling::StandingCache,
    /// Which project each conversation is in, for everything that recalls or learns.
    projects: crate::projects::ProjectGate,
}
impl MemoryControl {
    pub(crate) fn new() -> Self {
        let (sender, _) = watch::channel(Selection::default());
        Self {
            sender,
            requested: Arc::new(AtomicBool::new(true)),
            recall_changes: watch::channel(0).0,
            work: watch::channel(0).0,
            standing: crate::recalling::StandingCache::default(),
            projects: crate::projects::ProjectGate::default(),
        }
    }
    pub(crate) fn projects(&self) -> &crate::projects::ProjectGate {
        &self.projects
    }
    pub(crate) fn request(&self, enabled: bool) {
        self.requested.store(enabled, Ordering::SeqCst);
        if !enabled {
            self.standing.clear();
            self.sender.send_modify(|selection| {
                selection.initialized = true;
                selection.enabled = false;
                selection.pause_epoch = selection.pause_epoch.saturating_add(1);
            });
        }
    }
    /// `one_at_a_time` is whether the AI is a server of the person's own. Those answer one
    /// request after the other, and one that is broken off costs nothing.
    pub(crate) fn publish(&self, enabled: bool, harness: Option<AdkHarness>, one_at_a_time: bool) {
        self.sender.send_if_modified(|selection| {
            let enabled = enabled && self.requested.load(Ordering::SeqCst);
            let same_model = match (&selection.harness, &harness) {
                (Some(old), Some(new)) => old.shares_memory_model(new),
                (None, None) => true,
                _ => false,
            };
            if selection.initialized && selection.enabled == enabled && same_model {
                return false;
            }
            selection.initialized = true;
            selection.enabled = enabled;
            selection.harness = harness;
            selection.one_at_a_time = one_at_a_time;
            true
        });
    }

    /// How remembering stands now, for whoever is not at the window.
    pub(crate) fn status(&self) -> MemoryStatus {
        match self.sender.borrow().status() {
            MemoryStatus::Ready | MemoryStatus::WaitingForModel
                if !self.requested.load(Ordering::SeqCst) =>
            {
                MemoryStatus::Paused
            }
            status => status,
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.requested.load(Ordering::SeqCst) && self.sender.borrow().enabled
    }
    pub(crate) fn pause_epoch(&self) -> u64 {
        self.sender.borrow().pause_epoch
    }
    pub(crate) fn subscribe(&self) -> watch::Receiver<Selection> {
        self.sender.subscribe()
    }

    /// A committed user edit revokes older readers without changing automatic
    /// remembering settings or cancelling unrelated queued extraction jobs.
    pub(crate) fn invalidate_recall(&self) {
        self.recall_changes
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }
    /// Question-independent recall shared across turns; see `StandingCache`.
    pub(crate) fn standing(&self) -> &crate::recalling::StandingCache {
        &self.standing
    }
    pub(crate) fn recall_revision(&self) -> u64 {
        *self.recall_changes.borrow()
    }
    pub(crate) fn subscribe_recall(&self) -> watch::Receiver<u64> {
        self.recall_changes.subscribe()
    }
    /// Tells the worker that a job was queued or made due without going through
    /// it, so the job does not wait for the next look at the clock.
    pub(crate) fn work_added(&self) {
        self.work
            .send_modify(|count| *count = count.wrapping_add(1));
    }
    fn subscribe_work(&self) -> watch::Receiver<u64> {
        self.work.subscribe()
    }
}

pub(crate) struct RememberingRuntime {
    inputs: Sender<CaptureInput>,
    control: MemoryControl,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
}
impl RememberingRuntime {
    pub(crate) fn start(
        store: Arc<dyn MemoryStore>,
        control: MemoryControl,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
        slots: usize,
    ) -> Self {
        static SLOTS: OnceLock<Arc<Semaphore>> = OnceLock::new();
        let slots = if slots == 0 {
            sovra_core::DEFAULT_MEMORY_EXTRACTION_SLOTS
        } else {
            slots.clamp(1, 16)
        };
        let permits = SLOTS
            .get_or_init(|| Arc::new(Semaphore::new(slots)))
            .clone();
        let (inputs, receiver) = async_channel::bounded(64);
        let actor = Worker {
            store,
            events: events.clone(),
            control: control.clone(),
            config: control.sender.subscribe(),
            inputs: receiver,
            jobs: JoinSet::new(),
            active: std::collections::HashMap::new(),
            slots,
            permits,
            pause_epoch: 0,
        };
        Self {
            inputs,
            control,
            events,
            task: handle.spawn(actor.run()),
        }
    }
    pub(crate) async fn record_user(
        &self,
        session: &str,
        content: &str,
        current: Option<&sovra_core::ConversationInput>,
    ) -> Option<tokio::sync::oneshot::Receiver<sovra_core::EpisodeId>> {
        if !self.control.enabled() || content.trim().is_empty() {
            return None;
        }
        let (saved, receipt) = tokio::sync::oneshot::channel();
        if let Some(source) = current.and_then(|input| input.source.clone()) {
            let _ = saved.send(source);
            return Some(receipt);
        }
        let key = current
            .filter(|input| input.occurred_at.is_some())
            .map_or_else(source_key, |input| format!("message:{}", input.id));
        let content = current.map_or(content, |input| input.text.as_str());
        let input = MemoryInput {
            key,
            episode: NewEpisode {
                session_id: session.into(),
                kind: EpisodeKind::UserMessage,
                content: content.into(),
                occurred_at: current
                    .and_then(|input| input.occurred_at)
                    .unwrap_or_else(crate::now),
            },
        };
        let message = current.map(|current| sovra_core::MemorySourceMessage {
            id: Some(current.id.clone()),
            in_reply_to: None,
            role: sovra_core::MessageRole::User,
            text: content.into(),
        });
        if self
            .inputs
            .send(CaptureInput {
                input,
                message,
                saved: Some(saved),
                epoch: self.control.pause_epoch(),
            })
            .await
            .is_err()
        {
            let _ = self
                .events
                .try_send(Event::Memory(MemoryEvent::Status(MemoryStatus::Failed(
                    "This message could not be saved for remembering.".into(),
                ))));
            return None;
        }
        Some(receipt)
    }
    pub(crate) async fn stop(&mut self) {
        // Closing keeps accepted evidence in the queue until its ordered storage
        // write finishes. Model work can resume from the persisted job on reopen.
        self.inputs.close();
        let _ = (&mut self.task).await;
    }
}
impl Drop for RememberingRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct CaptureInput {
    input: MemoryInput,
    message: Option<sovra_core::MemorySourceMessage>,
    saved: Option<tokio::sync::oneshot::Sender<sovra_core::EpisodeId>>,
    epoch: u64,
}

struct Worker {
    store: Arc<dyn MemoryStore>,
    events: Sender<Event>,
    control: MemoryControl,
    config: watch::Receiver<Selection>,
    inputs: Receiver<CaptureInput>,
    jobs: JoinSet<Result<(), String>>,
    active: std::collections::HashMap<tokio::task::Id, MemoryClaim>,
    slots: usize,
    permits: Arc<Semaphore>,
    pause_epoch: u64,
}
impl Worker {
    async fn status(&self, status: MemoryStatus) {
        let _ = self
            .events
            .send(Event::Memory(MemoryEvent::Status(status)))
            .await;
    }
    async fn reconcile(&mut self, selection: &Selection) -> bool {
        self.jobs.abort_all();
        while self.jobs.join_next().await.is_some() {}
        if !selection.initialized {
            self.status(MemoryStatus::Loading).await;
            return false;
        }
        let must_cancel = !selection.enabled || self.pause_epoch != selection.pause_epoch;
        if must_cancel {
            while self.inputs.try_recv().is_ok() {}
            if self.store.set_memory_enabled(false).await.is_err() {
                self.status(MemoryStatus::Failed(
                    "Remembering could not be paused in storage.".into(),
                ))
                .await;
                self.active.clear();
                return false;
            }
        } else {
            for (_, claim) in self.active.drain() {
                let _ = self
                    .store
                    .fail_memory(
                        &claim,
                        "The selected AI changed. Remembering will retry.",
                        crate::now(),
                    )
                    .await;
            }
        }
        self.active.clear();
        self.pause_epoch = selection.pause_epoch;
        if self
            .store
            .set_memory_enabled(selection.enabled)
            .await
            .is_err()
        {
            self.status(MemoryStatus::Failed(
                "Remembering settings could not be applied.".into(),
            ))
            .await;
            return false;
        }
        self.status(selection.status()).await;
        true
    }
    async fn run(mut self) {
        let mut selection = self.config.borrow_and_update().clone();
        let mut ready = self.reconcile(&selection).await;
        let mut dispatch_pending = ready;
        let mut foreground = crate::model_priority::subscribe();
        let mut work = self.control.subscribe_work();
        // When to look for work that nothing announces. The store says when a
        // delayed retry or an abandoned claim comes due; until it has been asked,
        // look after the retry delay.
        let mut look = tokio::time::Instant::now() + RECOVERY_POLL;
        loop {
            tokio::select! {
                biased;
                changed = self.config.changed() => {
                    if changed.is_err() { break; }
                    selection = self.config.borrow_and_update().clone();
                    ready = self.reconcile(&selection).await;
                    dispatch_pending = ready;
                }
                input = self.inputs.recv() => {
                    let Ok(input) = input else { break; };
                    if !ready || !selection.enabled || !self.control.enabled() || input.epoch != self.control.pause_epoch() { continue; }
                    let session_id = input.input.episode.session_id.clone();
                    match self.store.enqueue_memory(input.input).await {
                        Ok(episode_id) => {
                            dispatch_pending = true;
                            if let Some(saved) = input.saved { let _ = saved.send(episode_id.clone()); }
                            let _ = self.events.send(Event::Memory(MemoryEvent::SourceSaved {
                                session_id: session_id.clone(), message: input.message,
                                receipt: sovra_core::MemorySourceReceipt { source_id: episode_id.clone(), version: 1, has_processing_job: true },
                            })).await;
                            let _ = self.events.send(Event::Memory(MemoryEvent::Queued { session_id, episode_id })).await;
                        }
                        Err(_) => self.status(MemoryStatus::Failed("This message could not be queued for remembering.".into())).await,
                    }
                }
                result = self.jobs.join_next_with_id(), if !self.jobs.is_empty() => {
                    let (id, outcome) = match result {
                        Some(Ok((id, outcome))) => (id, outcome),
                        Some(Err(error)) => (error.id(), Err("Remembering was interrupted.".into())),
                        None => continue,
                    };
                    let Some(claim) = self.active.remove(&id) else { continue; };
                    dispatch_pending = true;
                    if self.config.has_changed().unwrap_or(true) || !self.control.enabled() { continue; }
                    if let Err(message) = outcome {
                        // Giving way to a chat is not a failure worth showing or
                        // counting: the job goes back in line as it was. A store
                        // that cannot do that records a retry instead.
                        if message == WAITED_FOR_CHAT {
                            if self.store.release_memory(&claim, crate::now()).await.is_err() {
                                let _ = self.store.fail_memory(&claim, &message, crate::now()).await;
                            }
                            if self.jobs.is_empty() { self.status(MemoryStatus::Ready).await; }
                        } else {
                            let _ = self.store.fail_memory(&claim, &message, crate::now()).await;
                            self.status(MemoryStatus::Failed(message)).await;
                        }
                    } else if self.jobs.is_empty() {
                        self.status(MemoryStatus::Ready).await;
                    }
                    if let Ok(job) = self.store.memory_job(&claim.episode.id).await {
                        let _ = self.events.send(Event::Memory(MemoryEvent::Processed(job))).await;
                    }
                }
                changed = foreground.changed() => {
                    if changed.is_err() { break; }
                    dispatch_pending = true;
                }
                changed = work.changed() => {
                    if changed.is_err() { break; }
                    dispatch_pending = true;
                }
                () = tokio::time::sleep_until(look) => {
                    if !ready { ready = self.reconcile(&selection).await; }
                    // Only for delayed retries, expired leases, permits held by
                    // another worker or work queued by another copy of the app.
                    // New evidence and free slots wake directly.
                    dispatch_pending = true;
                    look = tokio::time::Instant::now() + if ready { IDLE_LOOK } else { RECOVERY_POLL };
                }
                () = std::future::ready(()), if dispatch_pending && ready
                    && selection.enabled && self.control.enabled()
                    && self.jobs.len() < self.slots && !crate::model_priority::busy() => {
                    dispatch_pending = false;
                    let Some(harness) = selection.harness.clone() else { continue; };
                    let gives_way = selection.one_at_a_time;
                    let Ok(permit) = self.permits.clone().try_acquire_owned() else {
                        // Nothing says when another worker frees a permit.
                        look = look.min(tokio::time::Instant::now() + RECOVERY_POLL);
                        continue;
                    };
                    match self.store.claim_memory(crate::now()).await {
                        Ok(Some(claim)) => {
                            let store = self.store.clone();
                            let task_claim = claim.clone();
                            let projects = self.control.projects().clone();
                            self.status(MemoryStatus::Working).await;
                            let limit = job_limit(&claim, crate::now());
                            let task = self.jobs.spawn(async move {
                                let _permit = permit;
                                let progress = Arc::new(JobProgress::new(limit));
                                let work = process_chunk(store, harness, projects, task_claim, progress.clone(), gives_way);
                                tokio::pin!(work);
                                loop {
                                    tokio::select! {
                                        biased;
                                        outcome = &mut work => break outcome,
                                        // The limit moves when a waiting job renews its claim.
                                        () = tokio::time::sleep_until(progress.deadline()) => {
                                            if progress.deadline() <= tokio::time::Instant::now() {
                                                break Err(progress.timed_out_message().into());
                                            }
                                        }
                                    }
                                }
                            });
                            self.active.insert(task.id(), claim);
                            // One claim per select turn keeps capture and pause ahead
                            // of dispatch while filling every available slot.
                            dispatch_pending = true;
                        }
                        Ok(None) => {
                            // Nothing to do now: ask when the clock next changes that.
                            let now = crate::now();
                            let due = self.store.memory_next_due(now).await.ok().flatten();
                            look = tokio::time::Instant::now() + look_after(due, now);
                        }
                        Err(_) => {
                            look = look.min(tokio::time::Instant::now() + RECOVERY_POLL);
                            self.status(MemoryStatus::Failed("Remembering could not read its pending work.".into())).await;
                        }
                    }
                }
            }
        }
        self.jobs.abort_all();
        while self.jobs.join_next().await.is_some() {}
        for (_, claim) in self.active.drain() {
            let _ = self
                .store
                .fail_memory(
                    &claim,
                    "Remembering was interrupted when Sovra closed.",
                    crate::now(),
                )
                .await;
        }
    }
}

/// How soon to look again when the store could not say what is waiting: the
/// retry delay. New messages, finished jobs and the end of a chat turn wake
/// the worker directly.
const RECOVERY_POLL: Duration = Duration::from_millis(MEMORY_RETRY_MILLIS.unsigned_abs());
/// How often an idle worker looks anyway, for work queued by another copy of
/// the app on the same saved data.
const IDLE_LOOK: Duration = Duration::from_secs(30);
/// Never look again sooner than this, so a clock that jumped cannot make the
/// worker spin.
const SOONEST_LOOK: Duration = Duration::from_millis(250);
/// How often a job that is standing in line renews its claim.
const KEEP_CLAIM_EVERY: Duration = Duration::from_millis((MEMORY_LEASE_MILLIS / 3).unsigned_abs());
/// A wait shorter than this is not worth renewing the claim for.
const SHORT_WAIT: Duration = Duration::from_secs(5);

/// How long to sleep before looking for work, given when the store says the
/// next job comes due (`None`: nothing is waiting on the clock).
fn look_after(due: Option<sovra_core::Timestamp>, now: sovra_core::Timestamp) -> Duration {
    due.map_or(IDLE_LOOK, |due| {
        Duration::from_millis(
            due.millis()
                .saturating_sub(now.millis())
                .max(0)
                .unsigned_abs(),
        )
        .clamp(SOONEST_LOOK, IDLE_LOOK)
    })
}
/// Kept free at the end of a claim, so a result is saved before the store
/// hands the job to someone else.
const LEASE_MARGIN_MILLIS: i64 = 5_000;
const WAITED_FOR_CHAT: &str = "Remembering waited for its turn and will retry.";

/// How long one job may take: as long as the store keeps it claimed. A job
/// that runs past its claim would be started a second time beside itself.
fn job_limit(claim: &MemoryClaim, now: sovra_core::Timestamp) -> Duration {
    let longest = MEMORY_LEASE_MILLIS - LEASE_MARGIN_MILLIS;
    let left = claim
        .lease_until
        .millis()
        .saturating_sub(now.millis())
        .saturating_sub(LEASE_MARGIN_MILLIS)
        .clamp(0, longest);
    Duration::from_millis(left.unsigned_abs())
}

/// What a job spent its time on, so running out of time can be told apart:
/// the AI was slow, or the job was only standing in line behind a chat or
/// behind other jobs. Also when the job must stop, which moves each time the
/// job renews its claim while it waits.
struct JobProgress {
    standing_in_line: AtomicBool,
    deadline: std::sync::Mutex<tokio::time::Instant>,
}

impl JobProgress {
    fn new(limit: Duration) -> Self {
        Self {
            standing_in_line: AtomicBool::new(false),
            deadline: std::sync::Mutex::new(tokio::time::Instant::now() + limit),
        }
    }

    fn deadline(&self) -> tokio::time::Instant {
        *self
            .deadline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Waits for `turn` without doing any work. The claim is renewed while the
    /// wait lasts and once more when it ends, so standing in line neither runs
    /// the job out of time nor eats into the time its real work gets. A store
    /// that cannot renew a claim leaves the job with the time it started with.
    async fn stand_in_line<T>(
        &self,
        store: &dyn MemoryStore,
        claim: &mut MemoryClaim,
        turn: impl Future<Output = T>,
    ) -> T {
        self.standing_in_line.store(true, Ordering::SeqCst);
        let started = tokio::time::Instant::now();
        let mut renews = true;
        tokio::pin!(turn);
        let reached = loop {
            tokio::select! {
                biased;
                reached = &mut turn => break reached,
                () = tokio::time::sleep(KEEP_CLAIM_EVERY), if renews => {
                    renews = self.renew(store, claim).await;
                }
            }
        };
        if renews && started.elapsed() >= SHORT_WAIT {
            self.renew(store, claim).await;
        }
        self.standing_in_line.store(false, Ordering::SeqCst);
        reached
    }

    async fn renew(&self, store: &dyn MemoryStore, claim: &mut MemoryClaim) -> bool {
        let now = crate::now();
        let Ok(until) = store.extend_memory_claim(claim, now).await else {
            return false;
        };
        claim.lease_until = until;
        *self
            .deadline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            tokio::time::Instant::now() + job_limit(claim, now);
        true
    }

    fn timed_out_message(&self) -> &'static str {
        if self.standing_in_line.load(Ordering::SeqCst) {
            WAITED_FOR_CHAT
        } else {
            "Remembering took too long and will retry."
        }
    }
}

/// Conversations whose details this one must not link to: an identical detail
/// said in another project would otherwise be the only copy, kept from here.
fn out_of_reach(book: &sovra_core::projects::ProjectBook, session: &str) -> Vec<String> {
    book.all()
        .iter()
        .flat_map(|project| &project.chats)
        .filter(|chat| !book.may_recall(Some(session), chat))
        .cloned()
        .collect()
}

/// Earlier details that a correction here may replace: those with the same
/// readers. A change said in a project must not retire what every chat knows,
/// and the other way round.
async fn with_same_readers(
    store: &dyn MemoryStore,
    book: &sovra_core::projects::ProjectBook,
    session: &str,
    mut related: Vec<sovra_core::Fact>,
    mut recent: Vec<sovra_core::Fact>,
) -> Result<(Vec<sovra_core::Fact>, Vec<sovra_core::Fact>), String> {
    if book.all().iter().all(|project| project.chats.is_empty()) {
        return Ok((related, recent));
    }
    let mut ids: Vec<sovra_core::EpisodeId> = Vec::new();
    for id in related
        .iter()
        .chain(&recent)
        .filter_map(|fact| fact.source.as_ref())
    {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    let sources = store
        .memory_episodes(&ids)
        .await
        .map_err(|_| "Earlier memories could not be read.".to_owned())?;
    let same = |fact: &sovra_core::Fact| match &fact.source {
        None => book.of_chat(session).is_none(),
        Some(id) => sources
            .iter()
            .any(|source| &source.id == id && book.same_readers(session, &source.session_id)),
    };
    related.retain(same);
    recent.retain(same);
    Ok((related, recent))
}

/// What the AI answers. With `gives_way` a chat that begins comes first: the job goes back
/// in line, and what it had saved is not asked again.
///
/// A person who had just been answered wrote on, and an AI on their own computer finished
/// what it was noting down before it read their message.
async fn answer_of<T, E: ToString>(
    asked: impl Future<Output = Result<T, E>>,
    gives_way: bool,
) -> Result<T, String> {
    let answer = if gives_way {
        let answer = crate::model_priority::unless_a_turn_begins(asked).await;
        answer.ok_or(WAITED_FOR_CHAT)?
    } else {
        asked.await
    };
    answer.map_err(|error| error.to_string())
}

async fn process_chunk(
    store: Arc<dyn MemoryStore>,
    harness: AdkHarness,
    projects: crate::projects::ProjectGate,
    mut claim: MemoryClaim,
    progress: Arc<JobProgress>,
    gives_way: bool,
) -> Result<(), String> {
    static CONSOLIDATION: OnceLock<Mutex<()>> = OnceLock::new();
    progress
        .stand_in_line(
            store.as_ref(),
            &mut claim,
            crate::model_priority::background_ready(),
        )
        .await;
    let source = claim.chunk().map_err(|error| error.to_string())?;
    // Independent extraction never assumes that a fact ID remains current.
    let mut context = store
        .memory_preceding_sources(&source.id)
        .await
        .map_err(|_| "Earlier conversation context could not be read.".to_owned())?;
    if claim.cursor > 0 {
        let mut preceding = claim.episode.clone();
        preceding.content.truncate(claim.cursor);
        context.push(preceding);
    }
    for episode in &mut context {
        let mut start = episode.content.len().saturating_sub(1024);
        while !episode.content.is_char_boundary(start) {
            start += 1;
        }
        episode.content = episode.content[start..].to_owned();
    }
    if store
        .memory_job(&claim.episode.id)
        .await
        .map_err(|error| error.to_string())?
        .state
        == sovra_core::MemoryJobState::Cancelled
    {
        return Err("This original message is no longer available for processing.".into());
    }
    let extracted = if let Some(saved) = &claim.extracted {
        saved.clone()
    } else if is_trivial_turn(&source.content) {
        let saved = sovra_core::MemoryExtractedChunk {
            candidates: Vec::new(),
            model: harness.memory_model_name().to_owned(),
        };
        store
            .save_memory_extraction(&claim, &saved, crate::now())
            .await
            .map_err(|error| {
                tracing::warn!(%error, "failed to stage trivial memory extraction");
                "Extracted details could not be saved for reconciliation.".to_owned()
            })?;
        saved
    } else {
        let raw_candidates = answer_of(
            harness.extract_memories_in_context(&source, &context),
            gives_way,
        )
        .await?;
        let candidates = filter_secret_candidates(raw_candidates);
        let saved = sovra_core::MemoryExtractedChunk {
            candidates,
            model: harness.memory_model_name().to_owned(),
        };
        store
            .save_memory_extraction(&claim, &saved, crate::now())
            .await
            .map_err(|error| {
                tracing::warn!(%error, "failed to stage memory extraction");
                "Extracted details could not be saved for reconciliation.".to_owned()
            })?;
        saved
    };
    for _ in 0..3 {
        // Wait for the chat before taking the lock, never while holding it:
        // a job standing in line must not make every other job stand behind it.
        progress
            .stand_in_line(
                store.as_ref(),
                &mut claim,
                crate::model_priority::background_ready(),
            )
            .await;
        // Other jobs' turns are waited for the same way: a job that queues
        // behind them has not started its own work yet.
        let _ordered = progress
            .stand_in_line(
                store.as_ref(),
                &mut claim,
                CONSOLIDATION.get_or_init(|| Mutex::new(())).lock(),
            )
            .await;
        if store
            .memory_job(&claim.episode.id)
            .await
            .map_err(|error| error.to_string())?
            .state
            == sovra_core::MemoryJobState::Cancelled
        {
            return Err("This original message is no longer available for processing.".into());
        }
        claim.revision = store
            .memory_revision()
            .await
            .map_err(|error| error.to_string())?;
        let now = crate::now();
        let query = MemorySearch {
            text: source.content.clone(),
            ..Default::default()
        };
        let (legs, recent) = tokio::try_join!(
            crate::recalling::keyword_candidates(store.as_ref(), &query, now),
            store.recall(RecallQuery::recent(8)),
        )
        .map_err(|_| "Earlier memories could not be read.".to_owned())?;
        let related = fuse_rrf(legs, 24).into_iter().map(|hit| hit.fact).collect();
        let recent = recent.into_iter().map(|hit| hit.fact).collect();
        let book = projects.book().await?;
        claim.apart = out_of_reach(&book, &claim.episode.session_id);
        let (related, recent) = with_same_readers(
            store.as_ref(),
            &book,
            &claim.episode.session_id,
            related,
            recent,
        )
        .await?;
        let known = consolidation_context(related, recent, now);
        let safe_extracted = filter_secret_candidates(extracted.candidates.clone());
        let candidates = if known.is_empty() || safe_extracted.is_empty() {
            safe_extracted
        } else {
            let reconciles = harness.reconcile_memories(&source, &safe_extracted, &known);
            filter_secret_candidates(answer_of(reconciles, gives_way).await?)
        };
        match store
            .complete_memory(&claim, candidates, &extracted.model, crate::now())
            .await
        {
            Ok(_) => return Ok(()),
            Err(_) if store.memory_revision().await.ok() != Some(claim.revision) => {}
            Err(_) => return Err("Remembering could not save this result.".into()),
        }
    }
    Err("Saved details changed during processing. This message will retry.".into())
}

/// Fast pre-filter for empty, emoji-only, pure-acknowledgment, or greeting-only
/// user turns so they still get recorded as episodes without triggering 2 LLM
/// extraction calls.
pub(crate) fn is_trivial_turn(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if !trimmed.chars().any(char::is_alphanumeric) {
        return true;
    }
    let normalized: String = trimmed
        .trim_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    matches!(
        normalized.as_str(),
        "ok" | "okay"
            | "k"
            | "thanks"
            | "thank you"
            | "ty"
            | "thx"
            | "hello"
            | "hi"
            | "hey"
            | "got it"
            | "yes"
            | "yep"
            | "yeah"
            | "no"
            | "nope"
            | "sure"
            | "cool"
            | "nice"
            | "great"
            | "sounds good"
            | "np"
            | "no problem"
            | "bye"
            | "goodbye"
    )
}

/// Drops any extracted memory candidate containing an unredacted secret before
/// it can enter reconciliation prompts or persistent memory storage.
fn filter_secret_candidates(
    candidates: Vec<sovra_core::MemoryCandidate>,
) -> Vec<sovra_core::MemoryCandidate> {
    let before = candidates.len();
    let kept: Vec<_> = candidates
        .into_iter()
        .filter(|candidate| !sovra_core::secrets_scan::contains_secret(&candidate.content))
        .collect();
    if kept.len() < before {
        tracing::warn!(
            dropped = before - kept.len(),
            "skipped extracted memory candidate(s) containing unredacted secrets"
        );
    }
    kept
}

/// Assigned once by a producer; storage retries keep this identity unchanged.
pub(crate) fn source_key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    format!("{stamp}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn trivial_turns_skip_extraction_but_real_facts_do_not() {
        for trivial in [
            "",
            "   ",
            "ok",
            "OK!",
            "thanks.",
            "Thank you!",
            "hello",
            "Hi",
            "got it",
            "yes",
            "no",
            "sure",
            "cool",
            "👍🎉",
        ] {
            assert!(is_trivial_turn(trivial), "expected trivial: {trivial:?}");
        }
        for substantive in [
            "I moved to Lisbon last month.",
            "My cat is named Miso.",
            "Thanks, please remind me that I am allergic to peanuts.",
        ] {
            assert!(
                !is_trivial_turn(substantive),
                "expected non-trivial: {substantive:?}"
            );
        }
    }

    #[test]
    fn secret_filter_drops_leaked_credentials_and_keeps_safe_facts() {
        let leaked = sovra_core::MemoryCandidate {
            content: "User API key is ghp_1234567890abcdefghijklmnop".into(),
            evidence: "key".into(),
            entities: vec!["user".into()],
            valid_at: None,
            replaces: None,
            same_as: None,
        };
        let safe = sovra_core::MemoryCandidate {
            content: "User prefers jasmine tea".into(),
            evidence: "tea".into(),
            entities: vec!["user".into()],
            valid_at: None,
            replaces: None,
            same_as: None,
        };
        let kept = filter_secret_candidates(vec![leaked, safe]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].content, "User prefers jasmine tea");
    }
}

#[cfg(test)]
mod scheduling;
