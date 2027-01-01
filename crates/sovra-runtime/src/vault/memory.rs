//! Hot-swappable [`MemoryStore`] handle used by `VaultRuntime`.
//!
//! When local encryption is locked, no backing store is mounted and every
//! operation fails closed with [`MemoryError::Unavailable`].

use std::sync::Arc;

use async_trait::async_trait;
use sovra_core::{
    Episode, EpisodeId, Fact, FactId, MemoryCandidate, MemoryClaim, MemoryCorrection, MemoryCursor,
    MemoryEmbeddingInput, MemoryError, MemoryExtractedChunk, MemoryInput, MemoryJob,
    MemoryListQuery, MemoryNeighborhood, MemoryNote, MemoryPage, MemoryPolicy, MemorySameDetail,
    MemorySearch, MemorySearchHelper, MemorySemanticHit, MemorySemanticSetting,
    MemorySemanticState, MemorySourceAdmission, MemorySourceEvidence, MemorySourcePage,
    MemorySourceQuery, MemorySourceReceipt, MemorySourceRecord, MemoryStore, MemorySubjectPage,
    MemorySubjectQuery, MemoryVector, NewEpisode, NewFact, RecallQuery, RecalledFact, Timestamp,
};
use tokio::sync::RwLock;

const LOCKED_MESSAGE: &str = "Sovra is locked.";

/// Thread-safe, hot-swappable [`MemoryStore`] that fails closed when unmounted.
#[derive(Clone, Default)]
pub struct SwitchableMemoryStore {
    inner: Arc<RwLock<Option<Arc<dyn MemoryStore>>>>,
}

impl std::fmt::Debug for SwitchableMemoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mounted = self.inner.try_read().map_or("busy", |guard| {
            if guard.is_some() { "mounted" } else { "locked" }
        });
        f.debug_struct("SwitchableMemoryStore")
            .field("state", &mounted)
            .finish()
    }
}

impl SwitchableMemoryStore {
    /// Creates an unmounted store whose operations fail closed until [`Self::mount`] is called.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            inner: Arc::new(RwLock::new(None)),
        }
    }

    /// Creates a store initially mounted on `store`.
    #[must_use]
    pub fn new(store: Arc<dyn MemoryStore>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(Some(store))),
        }
    }

    /// Mounts `store` as the active backend, replacing any previous store.
    pub async fn mount(&self, store: Arc<dyn MemoryStore>) {
        *self.inner.write().await = Some(store);
    }

    /// Unmounts and returns the active backend so callers can flush and drop it cleanly.
    pub async fn unmount(&self) -> Option<Arc<dyn MemoryStore>> {
        self.inner.write().await.take()
    }

    /// Returns `true` while a backing store is mounted.
    pub async fn is_mounted(&self) -> bool {
        self.inner.read().await.is_some()
    }

    async fn active(&self) -> Result<Arc<dyn MemoryStore>, MemoryError> {
        self.inner
            .read()
            .await
            .clone()
            .ok_or_else(|| MemoryError::Unavailable(LOCKED_MESSAGE.to_owned()))
    }
}

#[async_trait]
impl MemoryStore for SwitchableMemoryStore {
    async fn admit_memory_source(
        &self,
        source: MemorySourceAdmission,
    ) -> Result<MemorySourceReceipt, MemoryError> {
        self.active().await?.admit_memory_source(source).await
    }

    async fn memory_semantics(&self) -> Result<MemorySemanticState, MemoryError> {
        self.active().await?.memory_semantics().await
    }

    async fn configure_memory_semantics(
        &self,
        target: Option<MemorySearchHelper>,
    ) -> Result<MemorySemanticState, MemoryError> {
        self.active()
            .await?
            .configure_memory_semantics(target)
            .await
    }

    async fn memory_embedding_inputs(
        &self,
        setting: &MemorySemanticSetting,
        ids: &[FactId],
    ) -> Result<Vec<MemoryEmbeddingInput>, MemoryError> {
        self.active()
            .await?
            .memory_embedding_inputs(setting, ids)
            .await
    }

    async fn memory_embedding_backlog(
        &self,
        setting: &MemorySemanticSetting,
        after: Option<MemoryCursor>,
    ) -> Result<(Vec<MemoryEmbeddingInput>, Option<MemoryCursor>), MemoryError> {
        self.active()
            .await?
            .memory_embedding_backlog(setting, after)
            .await
    }

    async fn commit_memory_vectors(
        &self,
        setting: &MemorySemanticSetting,
        policy: MemoryPolicy,
        vectors: Vec<MemoryVector>,
    ) -> Result<(), MemoryError> {
        self.active()
            .await?
            .commit_memory_vectors(setting, policy, vectors)
            .await
    }

    async fn semantic_memories(
        &self,
        setting: &MemorySemanticSetting,
        vector: &sovra_core::file_index::semantic::EmbeddingVector,
        search: MemorySearch,
        now: Timestamp,
    ) -> Result<Vec<MemorySemanticHit>, MemoryError> {
        self.active()
            .await?
            .semantic_memories(setting, vector, search, now)
            .await
    }

    async fn memory_revision(&self) -> Result<u64, MemoryError> {
        self.active().await?.memory_revision().await
    }

    async fn memory_revocation_revision(&self) -> Result<u64, MemoryError> {
        self.active().await?.memory_revocation_revision().await
    }

    async fn profile_facts(&self, limit: usize) -> Result<Vec<Fact>, MemoryError> {
        self.active().await?.profile_facts(limit).await
    }

    async fn memory_connections(&self, id: &FactId) -> Result<MemoryNeighborhood, MemoryError> {
        self.active().await?.memory_connections(id).await
    }

    async fn search_memory_sources(
        &self,
        query: MemorySearch,
        now: Timestamp,
    ) -> Result<Vec<MemorySourceEvidence>, MemoryError> {
        self.active().await?.search_memory_sources(query, now).await
    }

    async fn search_source_language(
        &self,
        query: MemorySearch,
        now: Timestamp,
        language: sovra_core::knowledge_analysis::Language,
    ) -> Result<Vec<MemorySourceEvidence>, MemoryError> {
        self.active()
            .await?
            .search_source_language(query, now, language)
            .await
    }

    async fn stop_memory_source(&self, id: &EpisodeId, at: Timestamp) -> Result<(), MemoryError> {
        self.active().await?.stop_memory_source(id, at).await
    }

    async fn memory_preceding_sources(&self, id: &EpisodeId) -> Result<Vec<Episode>, MemoryError> {
        self.active().await?.memory_preceding_sources(id).await
    }

    async fn memory_episodes(&self, ids: &[EpisodeId]) -> Result<Vec<Episode>, MemoryError> {
        self.active().await?.memory_episodes(ids).await
    }

    async fn health(&self) -> Result<(), MemoryError> {
        self.active().await?.health().await
    }

    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        self.active().await?.memory_policy().await
    }

    async fn set_memory_enabled(&self, enabled: bool) -> Result<MemoryPolicy, MemoryError> {
        self.active().await?.set_memory_enabled(enabled).await
    }

    async fn enqueue_memory(&self, input: MemoryInput) -> Result<EpisodeId, MemoryError> {
        self.active().await?.enqueue_memory(input).await
    }

    async fn claim_memory(&self, at: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        self.active().await?.claim_memory(at).await
    }

    async fn save_memory_extraction(
        &self,
        claim: &MemoryClaim,
        extracted: &MemoryExtractedChunk,
        at: Timestamp,
    ) -> Result<(), MemoryError> {
        self.active()
            .await?
            .save_memory_extraction(claim, extracted, at)
            .await
    }

    async fn complete_memory(
        &self,
        claim: &MemoryClaim,
        candidates: Vec<MemoryCandidate>,
        model: &str,
        at: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        self.active()
            .await?
            .complete_memory(claim, candidates, model, at)
            .await
    }

    async fn fail_memory(
        &self,
        claim: &MemoryClaim,
        message: &str,
        at: Timestamp,
    ) -> Result<(), MemoryError> {
        self.active().await?.fail_memory(claim, message, at).await
    }

    async fn release_memory(&self, claim: &MemoryClaim, at: Timestamp) -> Result<(), MemoryError> {
        self.active().await?.release_memory(claim, at).await
    }

    async fn extend_memory_claim(
        &self,
        claim: &MemoryClaim,
        at: Timestamp,
    ) -> Result<Timestamp, MemoryError> {
        self.active().await?.extend_memory_claim(claim, at).await
    }

    async fn memory_next_due(&self, at: Timestamp) -> Result<Option<Timestamp>, MemoryError> {
        self.active().await?.memory_next_due(at).await
    }

    async fn memory_job(&self, episode: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        self.active().await?.memory_job(episode).await
    }

    async fn retry_failed_memories(&self) -> Result<usize, MemoryError> {
        self.active().await?.retry_failed_memories().await
    }

    async fn remember_note(&self, note: MemoryNote) -> Result<FactId, MemoryError> {
        self.active().await?.remember_note(note).await
    }

    async fn record_episode(&self, episode: NewEpisode) -> Result<EpisodeId, MemoryError> {
        self.active().await?.record_episode(episode).await
    }

    async fn episode(&self, id: &EpisodeId) -> Result<Episode, MemoryError> {
        self.active().await?.episode(id).await
    }

    async fn recent_episodes(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<Episode>, MemoryError> {
        self.active()
            .await?
            .recent_episodes(session_id, limit)
            .await
    }

    async fn save_fact(&self, fact: NewFact) -> Result<FactId, MemoryError> {
        self.active().await?.save_fact(fact).await
    }

    async fn invalidate_fact(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        self.active().await?.invalidate_fact(id, at).await
    }

    async fn stop_memory(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        self.active().await?.stop_memory(id, at).await
    }

    async fn remove_memory(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        self.active().await?.remove_memory(id, at).await
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        self.active().await?.recall(query).await
    }

    async fn list_memory_sources(
        &self,
        query: MemorySourceQuery,
    ) -> Result<MemorySourcePage, MemoryError> {
        self.active().await?.list_memory_sources(query).await
    }

    async fn review_memory_source(
        &self,
        id: &EpisodeId,
    ) -> Result<MemorySourceRecord, MemoryError> {
        self.active().await?.review_memory_source(id).await
    }

    async fn list_memory_subjects(
        &self,
        query: MemorySubjectQuery,
    ) -> Result<MemorySubjectPage, MemoryError> {
        self.active().await?.list_memory_subjects(query).await
    }

    async fn list_memories(&self, query: MemoryListQuery) -> Result<MemoryPage, MemoryError> {
        self.active().await?.list_memories(query).await
    }

    async fn memory_fact(&self, id: &FactId) -> Result<Fact, MemoryError> {
        self.active().await?.memory_fact(id).await
    }

    async fn memory_facts(&self, ids: &[FactId]) -> Result<Vec<Fact>, MemoryError> {
        self.active().await?.memory_facts(ids).await
    }

    async fn correct_memory(&self, correction: MemoryCorrection) -> Result<FactId, MemoryError> {
        self.active().await?.correct_memory(correction).await
    }

    async fn keep_same_details(&self, links: &[MemorySameDetail]) -> Result<(), MemoryError> {
        self.active().await?.keep_same_details(links).await
    }

    async fn save_chat_thread(
        &self,
        thread: &sovra_core::chat_history::ChatThread,
    ) -> Result<(), MemoryError> {
        self.active().await?.save_chat_thread(thread).await
    }

    async fn list_chat_threads(
        &self,
        limit: usize,
    ) -> Result<Vec<sovra_core::chat_history::ChatThread>, MemoryError> {
        self.active().await?.list_chat_threads(limit).await
    }

    async fn chat_thread(
        &self,
        session: &str,
    ) -> Result<Option<sovra_core::chat_history::ChatThread>, MemoryError> {
        self.active().await?.chat_thread(session).await
    }

    async fn chat_summaries(
        &self,
        limit: usize,
    ) -> Result<Arc<[sovra_core::ChatSummary]>, MemoryError> {
        self.active().await?.chat_summaries(limit).await
    }

    async fn shared_chat_thread(
        &self,
        session: &str,
    ) -> Result<Option<Arc<sovra_core::ChatThread>>, MemoryError> {
        self.active().await?.shared_chat_thread(session).await
    }

    async fn delete_chat_thread(&self, session_id: &str, at: Timestamp) -> Result<(), MemoryError> {
        self.active()
            .await?
            .delete_chat_thread(session_id, at)
            .await
    }

    async fn load_team(&self) -> Result<Option<Vec<sovra_core::teams::TeamMember>>, MemoryError> {
        self.active().await?.load_team().await
    }

    async fn save_team(
        &self,
        members: &[sovra_core::teams::TeamMember],
    ) -> Result<(), MemoryError> {
        self.active().await?.save_team(members).await
    }

    async fn list_artifacts(&self) -> Result<Vec<sovra_core::artifacts::Artifact>, MemoryError> {
        self.active().await?.list_artifacts().await
    }

    async fn search_artifact_contents(
        &self,
        query: &str,
        language: sovra_core::knowledge_analysis::Language,
    ) -> Result<Option<Vec<sovra_core::knowledge_analysis::Excerpt>>, MemoryError> {
        self.active()
            .await?
            .search_artifact_contents(query, language)
            .await
    }

    async fn save_artifact(
        &self,
        artifact: &sovra_core::artifacts::Artifact,
    ) -> Result<(), MemoryError> {
        self.active().await?.save_artifact(artifact).await
    }

    async fn delete_artifact(&self, id: &str, at: Timestamp) -> Result<(), MemoryError> {
        self.active().await?.delete_artifact(id, at).await
    }

    async fn load_connections(
        &self,
    ) -> Result<Option<sovra_core::connections::ConnectionsState>, MemoryError> {
        self.active().await?.load_connections().await
    }

    async fn save_connections(
        &self,
        state: &sovra_core::connections::ConnectionsState,
    ) -> Result<(), MemoryError> {
        self.active().await?.save_connections(state).await
    }

    async fn load_auth(&self) -> Result<Option<sovra_core::auth::AuthRecords>, MemoryError> {
        self.active().await?.load_auth().await
    }

    async fn list_decisions(
        &self,
        offset: usize,
    ) -> Result<Vec<sovra_core::decisions::DecisionSummary>, MemoryError> {
        self.active().await?.list_decisions(offset).await
    }

    async fn decision(
        &self,
        id: &str,
    ) -> Result<Option<sovra_core::decisions::DecisionRecord>, MemoryError> {
        self.active().await?.decision(id).await
    }

    async fn save_decision(
        &self,
        record: &sovra_core::decisions::DecisionRecord,
        expected_revision: u64,
    ) -> Result<(), MemoryError> {
        self.active()
            .await?
            .save_decision(record, expected_revision)
            .await
    }

    async fn list_records(
        &self,
        kind: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<String>, MemoryError> {
        self.active().await?.list_records(kind, offset, limit).await
    }

    async fn record(&self, kind: &str, id: &str) -> Result<Option<String>, MemoryError> {
        self.active().await?.record(kind, id).await
    }

    async fn save_record(
        &self,
        row: &sovra_core::records::RecordRow,
        expected_revision: u64,
    ) -> Result<(), MemoryError> {
        self.active()
            .await?
            .save_record(row, expected_revision)
            .await
    }

    async fn save_auth(&self, records: &sovra_core::auth::AuthRecords) -> Result<(), MemoryError> {
        self.active().await?.save_auth(records).await
    }
}
