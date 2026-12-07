//! Owned incremental memory embeddings and query vectors using the shared provider transport.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use async_channel::Sender;
use sovra_core::{
    Event, MEMORY_EMBEDDING_BATCH, MemoryCursor, MemoryError, MemoryEvent, MemoryListQuery,
    MemorySearch, MemorySemanticPhase, MemorySemanticSetting, MemorySemanticState,
    MemorySemanticStatus, MemoryStore, MemoryVector, Timestamp,
    file_index::semantic::TextEmbedder as _, models::ModelDestination,
};
use sovra_providers::{HttpEmbedder, ModelRepository};
use tokio::sync::watch;

use crate::remembering::MemoryControl;

pub(crate) struct SemanticRuntime {
    pub(crate) service: Option<Arc<SemanticMemory>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

pub(crate) struct SemanticMemory {
    store: Arc<dyn MemoryStore>,
    repository: ModelRepository,
    control: MemoryControl,
    blocked: AtomicU64,
    changes: watch::Sender<u64>,
}

impl SemanticRuntime {
    pub(crate) fn start(
        store: Option<Arc<dyn MemoryStore>>,
        repository: Option<ModelRepository>,
        control: MemoryControl,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (Some(store), Some(repository)) = (store, repository) else {
            return Self {
                service: None,
                task: None,
            };
        };
        let service = Arc::new(SemanticMemory {
            store,
            repository,
            control,
            blocked: AtomicU64::new(0),
            changes: watch::channel(0).0,
        });
        let task = handle.spawn(run(service.clone(), events));
        Self {
            service: Some(service),
            task: Some(task),
        }
    }

    pub(crate) async fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for SemanticRuntime {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl SemanticMemory {
    pub(crate) fn revoke(&self) -> u64 {
        self.control.invalidate_recall();
        let mut token = 0;
        self.changes.send_modify(|value| {
            *value = value.wrapping_add(1).max(1);
            token = *value;
            self.blocked.store(token, Ordering::SeqCst);
        });
        token
    }

    pub(crate) async fn configure(
        &self,
        target: Option<ModelDestination>,
        token: u64,
    ) -> Result<MemorySemanticState, MemoryError> {
        if let Some(target) = &target {
            self.embedder(target).await?;
        }
        let state = self.store.configure_memory_semantics(target).await?;
        // A queued later selection owns revocation until its own write completes.
        let _ = self
            .blocked
            .compare_exchange(token, 0, Ordering::SeqCst, Ordering::SeqCst);
        self.control.invalidate_recall();
        self.changes
            .send_modify(|value| *value = value.wrapping_add(1));
        Ok(state)
    }

    fn allowed(&self) -> bool {
        self.control.enabled() && self.blocked.load(Ordering::SeqCst) == 0
    }

    async fn embedder(&self, target: &ModelDestination) -> Result<HttpEmbedder, MemoryError> {
        let repository = self.repository.clone();
        let target = target.clone();
        tokio::task::spawn_blocking(move || HttpEmbedder::from_repository(&repository, &target))
            .await
            .map_err(|error| MemoryError::Backend(error.to_string()))?
            .map_err(|error| MemoryError::Backend(error.to_string()))
    }

    pub(crate) async fn search(
        &self,
        query: &MemorySearch,
        now: Timestamp,
    ) -> Result<Vec<sovra_core::Fact>, MemoryError> {
        if !self.allowed() {
            return Ok(Vec::new());
        }
        let Some(setting) = self.store.memory_semantics().await?.setting else {
            return Ok(Vec::new());
        };
        if setting.dimension.is_none() {
            return Ok(Vec::new());
        }
        let revision = *self.changes.borrow();
        let embedder = self.embedder(&setting.target).await?;
        if !self.allowed() || revision != *self.changes.borrow() {
            return Ok(Vec::new());
        }
        let vectors = embedder
            .embed(std::slice::from_ref(&query.text))
            .await
            .map_err(|error| MemoryError::Backend(error.to_string()))?;
        if !self.allowed() || revision != *self.changes.borrow() {
            return Ok(Vec::new());
        }
        let vector = vectors
            .first()
            .ok_or_else(|| MemoryError::Backend("Missing memory query vector.".into()))?;
        let hits = self
            .store
            .semantic_memories(&setting, vector, query.clone(), now)
            .await?;
        if !self.allowed() || revision != *self.changes.borrow() {
            return Ok(Vec::new());
        }
        Ok(hits.into_iter().map(|hit| hit.fact).collect())
    }

    /// One page of saved details. Returns where the next page starts and
    /// whether this one had anything to add to the index.
    async fn batch(
        &self,
        setting: &MemorySemanticSetting,
        cursor: Option<MemoryCursor>,
    ) -> Result<(Option<MemoryCursor>, bool), MemoryError> {
        let page = self
            .store
            .list_memories(MemoryListQuery {
                limit: MEMORY_EMBEDDING_BATCH,
                before: cursor,
                include_history: true,
                // Only the ids are used; the totals would be counted per page.
                with_overview: false,
                ..Default::default()
            })
            .await?;
        let ids = page
            .facts
            .into_iter()
            .map(|fact| fact.id)
            .collect::<Vec<_>>();
        let inputs = self.store.memory_embedding_inputs(setting, &ids).await?;
        if inputs.is_empty() {
            return Ok((page.next, false));
        }
        let policy = self.store.memory_policy().await?;
        let revision = *self.changes.borrow();
        let recall_revision = self.control.recall_revision();
        let pause = self.control.pause_epoch();
        let embedder = self.embedder(&setting.target).await?;
        let valid = || {
            self.allowed()
                && revision == *self.changes.borrow()
                && pause == self.control.pause_epoch()
                && recall_revision == self.control.recall_revision()
        };
        if !policy.enabled || !valid() {
            return Err(MemoryError::InvalidInput(
                "Remembering permission changed.".into(),
            ));
        }
        let texts: Vec<_> = inputs.iter().map(|input| input.text.clone()).collect();
        let vectors = embedder
            .embed(&texts)
            .await
            .map_err(|error| MemoryError::Backend(error.to_string()))?;
        if !valid() {
            return Err(MemoryError::InvalidInput(
                "Remembering permission changed.".into(),
            ));
        }
        let vectors = inputs
            .into_iter()
            .zip(vectors)
            .map(|(input, vector)| MemoryVector {
                fact_id: input.fact_id,
                vector,
            })
            .collect();
        self.store
            .commit_memory_vectors(setting, policy, vectors)
            .await?;
        Ok((page.next, true))
    }
}

/// How often an up-to-date index asks whether any saved detail changed.
const RESTING_CHECK: Duration = Duration::from_secs(5);

async fn publish(
    events: &Sender<Event>,
    previous: &mut Option<MemorySemanticStatus>,
    state: MemorySemanticState,
    phase: MemorySemanticPhase,
) {
    let status = MemorySemanticStatus { state, phase };
    if previous.as_ref() != Some(&status) {
        let _ = events
            .send(Event::Memory(MemoryEvent::Semantic(status.clone())))
            .await;
        *previous = Some(status);
    }
}

async fn run(service: Arc<SemanticMemory>, events: Sender<Event>) {
    let mut changes = service.changes.subscribe();
    let mut settings = service.control.subscribe();
    let mut reviews = service.control.subscribe_recall();
    let mut cursor = None;
    let mut failure = None::<(u64, String)>;
    let mut previous = None;
    // The index generation and details revision a whole pass last covered.
    // While both still hold there is nothing to add, so nothing is re-read.
    let mut covered = None::<(u64, u64)>;
    // The details revision when the pass in progress started.
    let mut pass_revision = None::<u64>;
    loop {
        let state = match service.store.memory_semantics().await {
            Ok(state) => state,
            Err(error) => {
                publish(
                    &events,
                    &mut previous,
                    MemorySemanticState::default(),
                    MemorySemanticPhase::Failed(error.to_string()),
                )
                .await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        if failure
            .as_ref()
            .is_some_and(|(generation, _)| *generation != state.generation)
        {
            failure = None;
            cursor = None;
        }
        let mut resting = false;
        let phase = if service.blocked.load(Ordering::SeqCst) != 0 {
            MemorySemanticPhase::Failed("Search requests are stopped while settings change. Choose the search helper again if the change failed.".into())
        } else if state.setting.is_none() {
            MemorySemanticPhase::Disabled
        } else if !service.control.enabled() {
            MemorySemanticPhase::Paused
        } else if let Some((_, message)) = &failure {
            MemorySemanticPhase::Failed(message.clone())
        } else if previous.as_ref().is_some_and(|status| {
            status.state.generation == state.generation
                && status.phase == MemorySemanticPhase::Ready
        }) {
            MemorySemanticPhase::Ready
        } else {
            MemorySemanticPhase::Updating
        };
        publish(&events, &mut previous, state.clone(), phase.clone()).await;
        if state.setting.is_some()
            && matches!(
                phase,
                MemorySemanticPhase::Updating | MemorySemanticPhase::Ready
            )
            && cursor.is_none()
        {
            {
                // Zero means the store does not count changes: always look.
                let revision = service.store.memory_revision().await.ok();
                resting = revision.is_some_and(|revision| {
                    revision != 0 && covered == Some((state.generation, revision))
                });
                pass_revision = revision.filter(|revision| *revision != 0);
            }
        }
        if let Some(setting) = &state.setting
            && !resting
            && matches!(
                phase,
                MemorySemanticPhase::Updating | MemorySemanticPhase::Ready
            )
        {
            let result = tokio::select! {
                biased;
                _ = changes.changed() => { cursor = None; covered = None; continue; }
                _ = settings.changed() => { cursor = None; covered = None; continue; }
                _ = reviews.changed() => { cursor = None; covered = None; continue; }
                result = tokio::time::timeout(Duration::from_secs(30), service.batch(setting, cursor.clone())) => result.unwrap_or_else(|_| Err(MemoryError::Backend("The search helper timed out. Choose it again to retry.".into()))),
            };
            match result {
                Ok((next, added)) => {
                    cursor = next;
                    let current = service
                        .store
                        .memory_semantics()
                        .await
                        .unwrap_or(state.clone());
                    if !service.allowed() || current.generation != state.generation {
                        cursor = None;
                        continue;
                    }
                    // "Updating" means something is being added, not that an
                    // up-to-date index is being looked over again.
                    let phase = if cursor.is_none() {
                        covered = pass_revision.map(|revision| (state.generation, revision));
                        MemorySemanticPhase::Ready
                    } else if added || phase == MemorySemanticPhase::Updating {
                        MemorySemanticPhase::Updating
                    } else {
                        MemorySemanticPhase::Ready
                    };
                    publish(&events, &mut previous, current, phase).await;
                }
                Err(error) => {
                    let message = format!(
                        "Search by meaning is unavailable: {error} Matching words still work. Choose the search helper again to retry."
                    );
                    failure = Some((state.generation, message.clone()));
                    publish(
                        &events,
                        &mut previous,
                        state,
                        MemorySemanticPhase::Failed(message),
                    )
                    .await;
                }
            }
        }
        let delay = if cursor.is_some() && failure.is_none() {
            Duration::from_millis(250)
        } else if resting {
            RESTING_CHECK
        } else {
            Duration::from_secs(2)
        };
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            _ = changes.changed() => { cursor = None; covered = None; }
            _ = settings.changed() => { cursor = None; covered = None; }
            _ = reviews.changed() => { cursor = None; covered = None; }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use sovra_core::models::{ModelError, ModelKey, ModelSecret, ProviderKind};
    use sovra_core::{
        Episode, EpisodeId, FactId, MemoryCandidate, MemoryClaim, MemoryEmbeddingInput,
        MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPage, MemoryPolicy, NewEpisode,
        NewFact, RecallQuery, RecalledFact,
    };

    use super::*;

    struct Keys;
    impl sovra_providers::CredentialStore for Keys {
        fn get(&self, _: &str) -> Result<ModelSecret, ModelError> {
            Ok(ModelSecret::default())
        }
        fn set(&self, _: &str, _: &ModelSecret) -> Result<(), ModelError> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), ModelError> {
            Ok(())
        }
    }

    /// A store whose index is already complete: every page has nothing to add.
    #[derive(Default)]
    struct Indexed {
        listed: AtomicU64,
        revision: AtomicU64,
    }

    fn unused<T>() -> Result<T, MemoryError> {
        Err(MemoryError::Backend("unused in this test".into()))
    }

    #[async_trait::async_trait]
    impl MemoryStore for Indexed {
        async fn memory_semantics(&self) -> Result<MemorySemanticState, MemoryError> {
            Ok(MemorySemanticState {
                generation: 1,
                setting: Some(MemorySemanticSetting {
                    generation: 1,
                    target: ModelDestination {
                        key: ModelKey {
                            connection_id: "local".into(),
                            model_id: "embedder".into(),
                        },
                        provider: ProviderKind::Ollama,
                        base_url: "http://127.0.0.1:1".into(),
                        organization: String::new(),
                        project: String::new(),
                        revision: None,
                    },
                    dimension: Some(4),
                }),
            })
        }
        async fn list_memories(&self, _: MemoryListQuery) -> Result<MemoryPage, MemoryError> {
            self.listed.fetch_add(1, Ordering::SeqCst);
            Ok(MemoryPage::default())
        }
        async fn memory_embedding_inputs(
            &self,
            _: &MemorySemanticSetting,
            _: &[FactId],
        ) -> Result<Vec<MemoryEmbeddingInput>, MemoryError> {
            Ok(Vec::new())
        }
        async fn memory_revision(&self) -> Result<u64, MemoryError> {
            Ok(self.revision.load(Ordering::SeqCst))
        }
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
        async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
            unused()
        }
        async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
            Ok(None)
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

    async fn settle(seconds: u64) {
        for _ in 0..seconds * 4 {
            tokio::time::advance(Duration::from_millis(250)).await;
            for _ in 0..5 {
                tokio::task::yield_now().await;
            }
        }
    }

    /// An index that is up to date used to be read through again, page by
    /// page, every two seconds for as long as Sovra was open.
    #[tokio::test(start_paused = true)]
    async fn an_up_to_date_index_is_not_read_again_until_a_detail_changes() {
        let store = Arc::new(Indexed::default());
        store.revision.store(7, Ordering::SeqCst);
        let temp = tempfile::tempdir().expect("temp");
        let (events, seen) = async_channel::unbounded();
        let control = MemoryControl::new();
        control.publish(true, None);
        let mut runtime = SemanticRuntime::start(
            Some(store.clone()),
            Some(ModelRepository::new(
                temp.path().join("models"),
                Arc::new(Keys),
                BTreeMap::new(),
            )),
            control,
            events,
            &tokio::runtime::Handle::current(),
        );
        settle(2).await;
        assert_eq!(store.listed.load(Ordering::SeqCst), 1, "one pass");
        settle(60).await;
        assert_eq!(
            store.listed.load(Ordering::SeqCst),
            1,
            "nothing changed, so nothing is read again"
        );

        store.revision.store(8, Ordering::SeqCst);
        settle(10).await;
        assert_eq!(
            store.listed.load(Ordering::SeqCst),
            2,
            "a change is noticed"
        );

        let mut phases = Vec::new();
        while let Ok(event) = seen.try_recv() {
            if let Event::Memory(MemoryEvent::Semantic(status)) = event {
                phases.push(status.phase);
            }
        }
        assert_eq!(
            phases,
            [MemorySemanticPhase::Updating, MemorySemanticPhase::Ready],
            "looking over an up-to-date index is not shown as updating"
        );
        runtime.stop().await;
    }
}
