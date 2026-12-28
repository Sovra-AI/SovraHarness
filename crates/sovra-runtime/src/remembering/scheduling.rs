//! Virtual time distinguishes readiness from the lease-recovery polling interval.

use super::*;
use sovra_core::{
    Episode, EpisodeId, FactId, MemoryCandidate, MemoryError, MemoryExtractedChunk, MemoryJob,
    MemoryJobState, MemoryPolicy, NewFact, RecalledFact, Timestamp,
};
use std::collections::VecDeque;
use std::sync::Mutex as SyncMutex;
use tokio::time::Instant;

struct Store {
    pending: SyncMutex<VecDeque<MemoryClaim>>,
    claimed: Sender<Instant>,
    release: Receiver<()>,
    attempts: AtomicU64,
    failed: AtomicU64,
    /// What this store can do beyond the least a store must.
    can: Abilities,
    extended: AtomicU64,
    given_back: AtomicU64,
    completed: AtomicU64,
}

#[derive(Clone, Copy, Default)]
struct Abilities {
    /// Keeps a claim for longer when asked.
    extends: bool,
    /// Takes a claim back without counting an attempt.
    gives_back: bool,
    /// Says that no job is waiting on the clock.
    knows_nothing_is_due: bool,
}

#[async_trait::async_trait]
impl MemoryStore for Store {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: true,
            generation: 0,
        })
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        let claim = self.pending.lock().unwrap().pop_front();
        if claim.is_some() {
            self.claimed.send(Instant::now()).await.unwrap();
        }
        Ok(claim)
    }
    async fn memory_preceding_sources(&self, _: &EpisodeId) -> Result<Vec<Episode>, MemoryError> {
        // Hold before ordered consolidation so all independent slots can overlap.
        self.release.recv().await.unwrap();
        Ok(Vec::new())
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        self.completed.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        self.failed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn release_memory(&self, _: &MemoryClaim, _: Timestamp) -> Result<(), MemoryError> {
        if !self.can.gives_back {
            return Err(MemoryError::Backend("cannot give a claim back".into()));
        }
        self.given_back.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn extend_memory_claim(
        &self,
        claim: &MemoryClaim,
        _: Timestamp,
    ) -> Result<Timestamp, MemoryError> {
        if !self.can.extends {
            return Err(MemoryError::Backend("cannot keep a claim longer".into()));
        }
        self.extended.fetch_add(1, Ordering::SeqCst);
        Ok(claim.lease_until)
    }
    async fn memory_next_due(&self, at: Timestamp) -> Result<Option<Timestamp>, MemoryError> {
        Ok(if self.can.knows_nothing_is_due {
            None
        } else {
            Some(Timestamp(at.millis() + MEMORY_RETRY_MILLIS))
        })
    }
    async fn memory_job(&self, id: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        Ok(MemoryJob {
            episode_id: id.clone(),
            state: MemoryJobState::Processing,
            attempts: 1,
            error: None,
            fact_ids: vec![],
            candidates: vec![],
            extraction_model: None,
        })
    }
    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }
    async fn enqueue_memory(&self, input: MemoryInput) -> Result<EpisodeId, MemoryError> {
        let mut claim = claims(1).pop_front().unwrap();
        claim.episode.id = EpisodeId(input.key);
        claim.episode.session_id = input.episode.session_id;
        claim.episode.content = input.episode.content;
        let id = claim.episode.id.clone();
        self.pending.lock().unwrap().push_back(claim);
        Ok(id)
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        unreachable!()
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        unreachable!()
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        unreachable!()
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        unreachable!()
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        unreachable!()
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        unreachable!()
    }
}

fn claims(count: usize) -> VecDeque<MemoryClaim> {
    (0..count)
        .map(|index| MemoryClaim {
            apart: Vec::new(),
            episode: Episode {
                id: EpisodeId(format!("episode:{index}")),
                session_id: format!("chat-{index}"),
                kind: EpisodeKind::UserMessage,
                content: "Fixture wording.".into(),
                occurred_at: Timestamp(1),
            },
            token: format!("lease-{index}"),
            generation: 0,
            attempt: 1,
            lease_until: Timestamp(i64::MAX),
            revision: 0,
            cursor: 0,
            extracted: Some(MemoryExtractedChunk {
                candidates: vec![],
                model: "fixture".into(),
            }),
        })
        .collect()
}

struct Fixture {
    inputs: Sender<CaptureInput>,
    claimed: Receiver<Instant>,
    events: Receiver<Event>,
    store: Arc<Store>,
    control: MemoryControl,
    release: Sender<()>,
    task: tokio::task::JoinHandle<()>,
}
impl Fixture {
    fn start() -> Self {
        Self::with_pending(6)
    }
    fn with_pending(count: usize) -> Self {
        Self::with(count, Abilities::default())
    }
    fn with(count: usize, can: Abilities) -> Self {
        let (inputs, receiver) = async_channel::bounded(64);
        let (claimed, claims_started) = async_channel::unbounded();
        let (release, held) = async_channel::unbounded();
        let (events, observed) = async_channel::unbounded();
        let store = Arc::new(Store {
            pending: SyncMutex::new(claims(count)),
            attempts: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            can,
            extended: AtomicU64::new(0),
            given_back: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            claimed,
            release: held,
        });
        let control = MemoryControl::new();
        // Persisted empty extraction means the configured harness makes no network call.
        let harness = AdkHarness::from_gemini_config(&sovra_core::AgentConfig::with_api_key(Some(
            "fixture-unused".into(),
        )))
        .unwrap();
        control.publish(true, Some(harness), true);
        let worker = Worker {
            store: store.clone(),
            events,
            config: control.subscribe(),
            control: control.clone(),
            inputs: receiver,
            jobs: JoinSet::new(),
            active: std::collections::HashMap::new(),
            slots: 4,
            permits: Arc::new(Semaphore::new(4)),
            pause_epoch: 0,
        };
        Self {
            inputs,
            claimed: claims_started,
            events: observed,
            store,
            control,
            release,
            task: tokio::runtime::Handle::current().spawn(worker.run()),
        }
    }
    async fn claim(&self) -> Instant {
        tokio::time::timeout(Duration::from_secs(2), self.claimed.recv())
            .await
            .unwrap()
            .unwrap()
    }
    async fn stop(self) {
        self.inputs.close();
        self.task.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn ready_work_fills_four_slots_without_waiting_for_recovery_ticks() {
    let started = Instant::now();
    let fixture = Fixture::start();
    for _ in 0..4 {
        assert_eq!(
            fixture.claim().await,
            started,
            "free extraction slots must not wait for a polling tick"
        );
    }
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(
        fixture.claimed.try_recv().is_err(),
        "the fifth job must wait for a slot"
    );
    fixture.release.send(()).await.unwrap();
    assert_eq!(
        fixture.claim().await,
        started,
        "completion must immediately make a slot available"
    );
    fixture.stop().await;
}

#[tokio::test(start_paused = true)]
async fn background_dispatch_wakes_when_the_interactive_turn_finishes() {
    let interactive = crate::model_priority::interactive();
    let fixture = Fixture::start();
    while !matches!(
        fixture.events.recv().await.unwrap(),
        Event::Memory(MemoryEvent::Status(MemoryStatus::Ready))
    ) {}
    tokio::time::advance(Duration::from_millis(100)).await;
    assert!(fixture.claimed.try_recv().is_err());
    let finished = Instant::now();
    drop(interactive);
    assert_eq!(
        fixture.claim().await,
        finished,
        "interactive completion must wake queued work without a timer delay"
    );
    fixture.stop().await;
}

/// The AI on a person's own computer answers one request after the other.
#[tokio::test(start_paused = true)]
async fn what_is_asked_of_the_ai_is_broken_off_when_a_chat_begins() {
    let asks = |gives_way| {
        let answer = async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok::<_, String>("noted")
        };
        tokio::runtime::Handle::current().spawn(answer_of(answer, gives_way))
    };
    let (own, online) = (asks(true), asks(false));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let began = Instant::now();
    let turn = crate::model_priority::interactive();
    assert_eq!(own.await.unwrap(), Err(WAITED_FOR_CHAT.to_owned()));
    assert_eq!(
        began.elapsed(),
        Duration::ZERO,
        "the chat waits for nothing"
    );
    // One online answers both at once, and is paid for what it was asked.
    assert_eq!(online.await.unwrap(), Ok("noted"));
    drop(turn);
    assert_eq!(asks(true).await.unwrap(), Ok("noted"));
}

#[tokio::test(start_paused = true)]
async fn new_evidence_wakes_an_empty_queue_without_busy_polling() {
    let fixture = Fixture::with_pending(0);
    while !matches!(
        fixture.events.recv().await.unwrap(),
        Event::Memory(MemoryEvent::Status(MemoryStatus::Ready))
    ) {}
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fixture.store.attempts.load(Ordering::SeqCst), 1);
    let captured = Instant::now();
    fixture
        .inputs
        .send(CaptureInput {
            epoch: 0,
            message: None,
            saved: None,
            input: MemoryInput {
                key: "new-source".into(),
                episode: NewEpisode {
                    session_id: "new-chat".into(),
                    kind: EpisodeKind::UserMessage,
                    content: "Fixture wording.".into(),
                    occurred_at: Timestamp(1),
                },
            },
        })
        .await
        .unwrap();
    assert_eq!(fixture.claim().await, captured);
    fixture.release.send(()).await.unwrap();
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    let idle_attempts = fixture.store.attempts.load(Ordering::SeqCst);
    assert!(
        idle_attempts <= 4,
        "an empty queue must not continuously re-claim"
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(
        fixture.store.attempts.load(Ordering::SeqCst) <= idle_attempts + 2,
        "missed recovery ticks must be skipped, not replayed as a burst"
    );
    // Idle, the store is asked for work about once per retry delay, not four
    // times a second.
    let before = fixture.store.attempts.load(Ordering::SeqCst);
    for _ in 0..60 {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }
    let polls = fixture.store.attempts.load(Ordering::SeqCst) - before;
    assert!(polls <= 13, "{polls} looks for work in an idle minute");
    assert!(polls >= 6, "delayed retries are still picked up ({polls})");
    fixture.stop().await;
}

/// A job that only stood in line behind a long chat turn gives its work back
/// for a retry, but that is not shown to the person as a failure.
#[tokio::test(start_paused = true)]
async fn a_job_that_only_waited_for_the_chat_is_not_reported_as_failed() {
    let fixture = Fixture::with_pending(1);
    fixture.claim().await;
    // The next message arrives while the job is at work; its turn runs long.
    let interactive = crate::model_priority::interactive();
    fixture.release.send(()).await.unwrap();
    for _ in 0..130 {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }
    assert_eq!(
        fixture.store.failed.load(Ordering::SeqCst),
        1,
        "the job is given back before its claim runs out"
    );
    while let Ok(event) = fixture.events.try_recv() {
        assert!(
            !matches!(
                &event,
                Event::Memory(MemoryEvent::Status(MemoryStatus::Failed(_)))
            ),
            "{event:?}"
        );
    }
    drop(interactive);
    fixture.stop().await;
}

/// The review's case: the next message arrives right after a job starts and
/// its turn runs for minutes. The job keeps its claim while it waits, is never
/// reported or counted as failed, and finishes when the chat does.
#[tokio::test(start_paused = true)]
async fn a_job_waits_out_a_long_chat_without_failing_and_then_finishes() {
    let fixture = Fixture::with(
        1,
        Abilities {
            extends: true,
            gives_back: true,
            ..Abilities::default()
        },
    );
    fixture.claim().await;
    let interactive = crate::model_priority::interactive();
    fixture.release.send(()).await.unwrap();
    // Far longer than one claim lasts.
    for _ in 0..400 {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }
    assert_eq!(fixture.store.failed.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.store.given_back.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.store.completed.load(Ordering::SeqCst), 0);
    assert!(
        fixture.store.extended.load(Ordering::SeqCst) >= 9,
        "the claim is renewed about every forty seconds while the job waits"
    );
    drop(interactive);
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fixture.store.completed.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.store.failed.load(Ordering::SeqCst), 0);
    while let Ok(event) = fixture.events.try_recv() {
        assert!(
            !matches!(
                &event,
                Event::Memory(MemoryEvent::Status(MemoryStatus::Failed(_)))
            ),
            "{event:?}"
        );
    }
    fixture.stop().await;
}

/// A store that cannot keep a claim longer but can take it back: the job that
/// only waited is handed back with no attempt counted against it.
#[tokio::test(start_paused = true)]
async fn a_job_that_ran_out_of_time_waiting_is_given_back_not_failed() {
    let fixture = Fixture::with(
        1,
        Abilities {
            gives_back: true,
            ..Abilities::default()
        },
    );
    fixture.claim().await;
    let interactive = crate::model_priority::interactive();
    fixture.release.send(()).await.unwrap();
    for _ in 0..130 {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }
    assert_eq!(fixture.store.given_back.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.store.failed.load(Ordering::SeqCst), 0);
    drop(interactive);
    fixture.stop().await;
}

/// When the store says no job is waiting on the clock the worker looks about
/// twice a minute, and a job queued elsewhere still starts at once.
#[tokio::test(start_paused = true)]
async fn an_idle_worker_rests_until_the_store_or_new_work_says_otherwise() {
    let fixture = Fixture::with(
        0,
        Abilities {
            knows_nothing_is_due: true,
            ..Abilities::default()
        },
    );
    while !matches!(
        fixture.events.recv().await.unwrap(),
        Event::Memory(MemoryEvent::Status(MemoryStatus::Ready))
    ) {}
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    let before = fixture.store.attempts.load(Ordering::SeqCst);
    for _ in 0..120 {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }
    let looks = fixture.store.attempts.load(Ordering::SeqCst) - before;
    assert!(
        (3..=5).contains(&looks),
        "{looks} looks in two idle minutes"
    );

    // A reply saved as evidence, or "retry" pressed: queued without the worker.
    fixture.store.pending.lock().unwrap().extend(claims(1));
    let queued = Instant::now();
    fixture.control.work_added();
    assert_eq!(fixture.claim().await, queued, "no wait for the next look");
    fixture.release.send(()).await.unwrap();
    fixture.stop().await;
}

#[test]
fn the_wait_before_the_next_look_follows_what_the_store_says_is_due() {
    let now = Timestamp(1_000_000);
    assert_eq!(look_after(None, now), IDLE_LOOK);
    assert_eq!(
        look_after(Some(Timestamp(1_005_000)), now),
        Duration::from_secs(5)
    );
    // Already due, or a clock that jumped: soon, but never a spin.
    assert_eq!(look_after(Some(Timestamp(999_000)), now), SOONEST_LOOK);
    assert_eq!(look_after(Some(Timestamp(i64::MAX)), now), IDLE_LOOK);
}

#[test]
fn a_job_never_outlives_its_claim() {
    let mut claim = claims(1).pop_front().unwrap();
    // A far-off claim still ends inside the usual one.
    assert_eq!(job_limit(&claim, Timestamp(0)), Duration::from_secs(115));
    claim.lease_until = Timestamp(60_000);
    assert_eq!(
        job_limit(&claim, Timestamp(10_000)),
        Duration::from_secs(45)
    );
    assert_eq!(job_limit(&claim, Timestamp(70_000)), Duration::ZERO);
}
