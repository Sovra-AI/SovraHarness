//! `SurrealDB` adapter for the [`sovra_core::MemoryStore`] port — the only crate that
//! names `SurrealDB`.
//!
//! One connection API covers every deployment via `surrealdb::engine::any`:
//! in-memory (tests), embedded on disk (the desktop default) and a remote server
//! (`ws://`) later — swapping is a [`StoreLocation`] change in the composition root,
//! and swapping the whole backend is another `sovra-store-*` crate implementing the
//! same port.
//!
//! Fact writes and their provenance/replacement edges commit together. A failed
//! correction must never leave a new belief beside an unchanged or missing source.
//!
//! The same store implements [`sovra_core::workflows::WorkflowStore`]: workflow
//! runs are kept in tables of their own beside memory (see `workflows.rs`). One
//! folder has one owner at a time, so both ports are served by one opened
//! [`SurrealStore`] and its clones, never by opening the folder twice.

mod artifact_search;
mod decisions;
mod encrypted;
mod facts;
mod ingestion;
mod lifecycle;
mod profile;
mod records;
mod removal;
mod reply_dependencies;
mod schema;
mod semantic;
mod sources;
mod workflows;

pub use workflows::{MAX_ENTRY_BYTES, MAX_INDEX_BYTES, MAX_NAME_BYTES};

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use sovra_core::artifacts::Artifact;
use sovra_core::teams::TeamMember;
use sovra_core::{
    ChatThread, ConversationKind, Embedding, Episode, EpisodeId, EpisodeKind, Fact, FactId,
    MemoryError, MemoryStore, NewEpisode, NewFact, RecallQuery, RecalledFact, Timestamp, fuse_rrf,
};
use surrealdb::IndexedResults;
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::method::IntoVariables;
use surrealdb::types::ToSql as _;
use surrealdb::types::{RecordId, SurrealValue};

/// Where the store lives. Local today; `Remote` keeps the door open without
/// changing any caller.
#[derive(Debug, Clone)]
pub enum StoreLocation {
    /// Ephemeral, for tests and previews.
    InMemory,
    /// Embedded `SurrealKV` in this directory — the desktop default.
    OnDisk(PathBuf),
    /// In-memory `SurrealDB` backed by an `SVE1`-encrypted snapshot on disk.
    /// Zero plaintext database bytes ever touch disk.
    EncryptedOnDisk {
        dir: PathBuf,
        vault: sovra_core::SharedVaultCipher,
    },
    /// A `SurrealDB` server endpoint (`ws://host:port`). Authentication is not wired
    /// yet; embedded engines need none and remote support lands with it.
    Remote { url: String },
}

/// Adapter configuration, built once in the composition root.
#[derive(Debug, Clone)]
pub struct StoreConfig {
    pub location: StoreLocation,
    pub namespace: String,
    pub database: String,
    /// Embedder identity the HNSW index is built for. `None` means "not yet chosen":
    /// the first embedding saved pins its model persistently. Reopening cannot mix models.
    pub embedding_model: Option<String>,
    /// HNSW `DIMENSION`; vectors of any other length are rejected, not padded.
    pub embedding_dimension: usize,
}

impl StoreConfig {
    /// Nomic/BGE-class local embedders use 768; change in lockstep with the embedder.
    pub const DEFAULT_EMBEDDING_DIMENSION: usize = 768;

    pub fn new(location: StoreLocation) -> Self {
        Self {
            location,
            namespace: "sovra".to_owned(),
            database: "memory".to_owned(),
            embedding_model: None,
            embedding_dimension: Self::DEFAULT_EMBEDDING_DIMENSION,
        }
    }

    pub fn in_memory() -> Self {
        Self::new(StoreLocation::InMemory)
    }

    pub fn on_disk(dir: impl Into<PathBuf>) -> Self {
        Self::new(StoreLocation::OnDisk(dir.into()))
    }

    pub fn encrypted_on_disk(
        dir: impl Into<PathBuf>,
        vault: sovra_core::SharedVaultCipher,
    ) -> Self {
        Self::new(StoreLocation::EncryptedOnDisk {
            dir: dir.into(),
            vault,
        })
    }

    fn address(&self) -> String {
        match &self.location {
            StoreLocation::InMemory | StoreLocation::EncryptedOnDisk { .. } => "mem://".to_owned(),
            StoreLocation::OnDisk(dir) => {
                let folder = format!("surrealkv://{}", dir.display());
                // The engine reads everything after the first `?` as settings,
                // so a second setting is joined with `&`.
                let joiner = if folder.contains('?') { '&' } else { '?' };
                format!("{folder}{joiner}{EVERY_COMMIT_SYNCED}")
            }
            StoreLocation::Remote { url } => url.clone(),
        }
    }
}

/// The setting that makes a commit wait until it has been synced to the disk.
///
/// It is what the pinned engine does when nothing is said, and it is said
/// anyway: a workflow journal, and every other record here, relies on "the call
/// returned" meaning "it is on the disk", and a later engine that changed its
/// default would otherwise weaken that without a line of Sovra changing.
///
/// The spelling is the engine's. `surrealdb-kvs-any` cuts the address at the
/// first `?` and puts `datastore_` before every name; `surrealdb-kvs-surrealkv`
/// reads `datastore_sync` in `SurrealKvConfig::parse` (`cnf.rs`), and
/// `SyncMode::from_str` in `surrealdb-kvs` (`config.rs`) takes `every`, `never`
/// or an interval. A word it does not know is dropped without an error and the
/// default is used, so the spelling is checked by a test that listens to what
/// the engine says it opened with.
const EVERY_COMMIT_SYNCED: &str = "sync=every";

/// The engine's own opt-in for taking over a folder that `SurrealDB` 3.x wrote.
///
/// `SurrealDB` 4 refuses such a folder, unchanged, until its host asks for the
/// upgrade. It is read only here and not from the address, where it has no
/// effect. The upgrade cannot be undone: afterwards a Sovra built on 3.3.5
/// refuses the folder. TRIAL: a release must copy the folder aside first.
const UPGRADE_FROM_3X: &str = "experimental_upgrade_from_3x";

/// What every opening of the engine is told, wherever in this crate it happens.
fn engine_settings() -> surrealdb::opt::Config {
    surrealdb::opt::Config::new().datastore_option(UPGRADE_FROM_3X, true)
}

/// The [`MemoryStore`] implementation backed by `SurrealDB`.
#[derive(Debug, Clone)]
pub struct SurrealStore {
    db: Surreal<Any>,
    config: StoreConfig,
    /// Last fact `created_at` handed out. Recency is ordered by this millisecond stamp,
    /// so two saves in the same millisecond must not tie; shared by clones of one store.
    last_fact_ms: Arc<AtomicI64>,
    encrypted: Option<Arc<encrypted::EncryptedPersistence>>,
}

impl SurrealStore {
    /// Connects, selects the namespace/database and applies the idempotent schema.
    pub async fn open(config: StoreConfig) -> Result<Self, MemoryError> {
        let encrypted = match &config.location {
            StoreLocation::EncryptedOnDisk { dir, vault } => {
                if !vault.is_unlocked() {
                    return Err(MemoryError::Unavailable("Sovra is locked".into()));
                }
                Some(Arc::new(encrypted::EncryptedPersistence::new(
                    dir.clone(),
                    vault.clone(),
                )))
            }
            StoreLocation::InMemory | StoreLocation::OnDisk(_) | StoreLocation::Remote { .. } => {
                None
            }
        };
        // The database marks itself alive with a write that waits for the disk, every
        // three seconds by default, for as long as Sovra is open. It counts as gone
        // after thirty, so this still leaves room for two that come late.
        let settings = engine_settings().node_membership_refresh_interval(HEARTBEAT);
        let db = surrealdb::engine::any::connect((config.address(), settings))
            .await
            .map_err(|e| unavailable(&e))?;
        db.use_ns(&config.namespace)
            .use_db(&config.database)
            .await
            .map_err(|e| unavailable(&e))?;
        if let Some(enc) = &encrypted
            && let Some(ciphertext) = encrypted::read_encrypted_snapshot(&enc.dir)?
        {
            let plaintext = zeroize::Zeroizing::new(
                enc.vault
                    .decrypt_strict(encrypted::VAULT_DOMAIN, encrypted::VAULT_AAD, &ciphertext)
                    .map_err(encrypted::vault_error)?,
            );
            encrypted::import_surrealql(&db, plaintext).await?;
        }
        let store = Self {
            db,
            config,
            last_fact_ms: Arc::new(AtomicI64::new(0)),
            encrypted,
        };
        store.apply_schema_with_retries().await?;
        Ok(store)
    }

    pub(crate) async fn apply_schema_with_retries(&self) -> Result<(), MemoryError> {
        // Two Sovra processes opening the same store at once (the app and a helper
        // command such as a board bridge) race on the schema write; the loser's commit
        // fails with a transaction conflict that passes on the next try. Without this
        // the app started "without memory" and the Code helper lost its knowledge tool.
        let mut attempt = 0;
        loop {
            // The workflow tables come after the ones every store carries, so
            // `meta` is there to hold their fingerprint. A folder written before
            // workflows existed gains them here and loses nothing.
            let applied = match self.apply_schema().await {
                Ok(()) => self.apply_workflow_schema().await,
                failed => failed,
            };
            match applied {
                Ok(()) => return Ok(()),
                Err(error) if attempt < SCHEMA_RETRIES && is_write_conflict(&error) => {
                    // The other writer's commit is already through by the time the
                    // conflict is reported, so the next try runs at once.
                    attempt += 1;
                    tracing::warn!(%error, attempt, "memory schema write conflicted; retrying");
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Wall-clock milliseconds, bumped past the previous stamp so newer facts always sort first.
    fn next_fact_ms(&self) -> i64 {
        let now = now_ms();
        let previous = self
            .last_fact_ms
            .update(Ordering::SeqCst, Ordering::SeqCst, |last| {
                now.max(last.saturating_add(1))
            });
        now.max(previous.saturating_add(1))
    }

    async fn apply_schema(&self) -> Result<(), MemoryError> {
        if self.config.embedding_dimension == 0 || self.config.embedding_dimension > 16_384 {
            return Err(MemoryError::InvalidInput(
                "unsupported embedding dimension".into(),
            ));
        }
        let tables: Option<surrealdb::types::Object> = self
            .query("INFO FOR DB;", surrealdb::types::Object::default())
            .await?
            .take("tables")
            .map_err(|e| backend(&e))?;
        let has_table = |name: &str| {
            tables
                .as_ref()
                .is_some_and(|tables| tables.contains_key(name))
        };
        let applied: Option<SchemaRow> = if has_table("meta") {
            self.query(
                "SELECT version, definitions, semantic FROM ONLY meta:schema;",
                surrealdb::types::Object::default(),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?
        } else {
            None
        };
        let version = applied.as_ref().and_then(|row| row.version);
        let stored = match version {
            None | Some(1) => {
                if has_table("fact") {
                    self.legacy_embedding_index().await?
                } else {
                    None
                }
            }
            Some(2..=15 | schema::SCHEMA_VERSION) => Some(
                self.embedding_index()
                    .await?
                    .ok_or_else(|| MemoryError::Backend("missing memory index metadata".into()))?,
            ),
            Some(other) => {
                return Err(MemoryError::Backend(format!(
                    "unsupported memory schema {other}; open it with a compatible Sovra version"
                )));
            }
        };
        let stored_model = stored.as_ref().map(|index| index.model.clone());
        let model = if let Some(index) = stored {
            if index.dimension != self.config.embedding_dimension
                || index
                    .model
                    .as_ref()
                    .zip(self.config.embedding_model.as_ref())
                    .is_some_and(|(a, b)| a != b)
            {
                return Err(MemoryError::InvalidInput("memory index configuration changed; reindex before changing embedding models or dimensions".into()));
            }
            index.model.or_else(|| self.config.embedding_model.clone())
        } else {
            self.config.embedding_model.clone()
        };
        let definitions = schema::static_fingerprint();
        // Re-running the definitions rebuilds every index over all stored rows, so an
        // open that finds this version, these exact definitions and this model writes
        // nothing. That also leaves two processes opening together nothing to race on.
        let unchanged = version == Some(schema::SCHEMA_VERSION)
            && applied
                .as_ref()
                .is_some_and(|row| row.definitions.as_deref() == Some(definitions.as_str()))
            && stored_model.as_ref() == Some(&model);
        if !unchanged {
            self.apply_definitions(
                version,
                has_table("fact"),
                has_table("artifact"),
                model,
                definitions,
            )
            .await?;
        }
        let recorded = if unchanged {
            applied.and_then(|row| row.semantic)
        } else {
            // The static definitions may have replaced what these build on.
            None
        };
        if let Some(setting) = self.semantic_state().await?.setting {
            let statements = schema::semantic_definitions(setting.generation, setting.dimension);
            let wanted = schema::fingerprint(&[&statements]);
            if recorded.as_deref() != Some(wanted.as_str()) {
                self.query(
                    &format!(
                        "BEGIN TRANSACTION;\n{statements}\nUPSERT meta:schema SET semantic = $semantic;\nCOMMIT TRANSACTION;"
                    ),
                    ("semantic", wanted),
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Runs every definition and pending migration in one transaction and records what
    /// was applied, so the next open can tell that nothing changed.
    async fn apply_definitions(
        &self,
        version: Option<i64>,
        has_facts: bool,
        has_artifacts: bool,
        model: Option<String>,
        definitions: String,
    ) -> Result<(), MemoryError> {
        let withdrawal_migration = if version.is_none_or(|version| version < 5) && has_facts {
            schema::MIGRATE_WITHDRAWALS
        } else {
            ""
        };
        let source_migration = if version.is_none_or(|version| version < 7) {
            schema::MIGRATE_SOURCES
        } else {
            ""
        };
        let attribution_migration = if version.is_none_or(|version| version < 9) {
            schema::MIGRATE_SOURCE_IDENTITIES
        } else {
            ""
        };
        let dependency_migration = if version.is_none_or(|version| version < 10) {
            schema::MIGRATE_REPLY_DEPENDENCIES
        } else {
            ""
        };
        let artifact_migration = if version.is_some_and(|v| v < 14) && has_artifacts {
            "UPDATE artifact SET search_title=(encoding::json::decode(artifact_json)).title, searchable=string::concat((encoding::json::decode(artifact_json)).title,'\\n',(encoding::json::decode(artifact_json)).content) WHERE deleted_at IS NONE;"
        } else {
            ""
        };
        // Version 15 adds the company record table; existing records need no data rewrite.
        // Version 13 adds the decision table; existing records need no data rewrite.
        // Version 12 separates whole-source revocation from raw wording withdrawn by a fact edit.
        // Existing revocations remain conservative; missing raw_withdrawn_at means none.
        // Version 11 adds optional source/time fields inside serialized chat messages.
        // Serde defaults preserve legacy unknown provenance; no evidence is invented.
        // The saved-work rewrite commits before the definitions run. It changes the
        // field `artifact_text` indexes, and the pinned engine refuses to commit rows
        // rewritten in the transaction that replaces their full-text index. It only
        // recomputes two fields from the saved work, so running it again after a
        // failed definition step changes nothing.
        if !artifact_migration.is_empty() {
            self.query(
                &format!("BEGIN TRANSACTION;\n{artifact_migration}\nCOMMIT TRANSACTION;"),
                surrealdb::types::Object::default(),
            )
            .await?;
        }
        let v16_migration = if version.is_none_or(|v| v < 16) {
            if has_facts {
                self.query(
                    schema::DROP_LEGACY_FACT_EMBEDDING,
                    surrealdb::types::Object::default(),
                )
                .await?;
            }
            schema::MIGRATE_V16_RELATIONS
        } else {
            ""
        };
        let statements = format!(
            "BEGIN TRANSACTION;\n{}\nUPSERT meta:embedding SET model = $model, dimension = $dimension;\nUPSERT meta:remembering SET enabled = enabled ?? true, generation = generation ?? 0, revision = revision ?? 0;\nUPSERT meta:memory_semantic SET generation = generation ?? 0, revision = revision ?? 0;\n{withdrawal_migration}\n{source_migration}\n{attribution_migration}\n{dependency_migration}\n{v16_migration}\nUPSERT meta:memory_facts SET revision = revision ?? 0, revocation_revision = revocation_revision ?? 0;\nUPSERT meta:schema SET version = $version, definitions = $definitions;\nCOMMIT TRANSACTION;",
            schema::STATIC_SCHEMA,
        );
        self.query(
            &statements,
            SchemaBindings {
                version: schema::SCHEMA_VERSION,
                model,
                dimension: self.config.embedding_dimension,
                definitions,
            },
        )
        .await?;
        Ok(())
    }

    /// Defines a word-stem index for a language the first time it is searched, and again
    /// only when its definition changes. The saved fingerprint is what tells them apart.
    async fn language_index(
        &self,
        index: &str,
        table: &str,
        field: &str,
        lang: &str,
    ) -> Result<(), MemoryError> {
        let statements = schema::language_index(index, table, field, lang);
        let wanted = schema::fingerprint(&[&statements]);
        let record = RecordId::new("meta", format!("index_{index}"));
        let recorded: Option<String> = self
            .query(
                "SELECT VALUE definitions FROM ONLY $record;",
                ("record", record.clone()),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        if recorded.as_deref() == Some(wanted.as_str()) {
            return Ok(());
        }
        // Not one transaction: the pinned engine does not show an analyzer to an
        // index defined in the transaction that creates it. The fingerprint is
        // written last, so a failure part-way is simply tried again.
        self.query(
            &format!("{statements}\nUPSERT $record SET definitions = $definitions;"),
            ("record", record, "definitions", wanted),
        )
        .await?;
        Ok(())
    }

    /// The record that holds `id` in `table`. The readable key is kept wherever it
    /// is free or already holds this id, so every record saved before this check
    /// existed is found where it was. Only an id whose readable key belongs to a
    /// different id gets a key made from the whole id; before, the second save
    /// silently replaced the first.
    async fn record_key(
        &self,
        table: &'static str,
        field: &'static str,
        id: &str,
    ) -> Result<RecordId, MemoryError> {
        let readable = RecordId::new(table, entity_key(id));
        let holder: Option<String> = self
            .query(
                &format!("SELECT VALUE {field} FROM ONLY $record;"),
                ("record", readable.clone()),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        Ok(match holder {
            Some(other) if other != id => {
                RecordId::new(table, format!("id_{}", schema::fingerprint(&[id])))
            }
            Some(_) | None => readable,
        })
    }

    async fn embedding_index(&self) -> Result<Option<EmbeddingIndexRow>, MemoryError> {
        self.query(
            "SELECT model, dimension FROM ONLY meta:embedding;",
            surrealdb::types::Object::default(),
        )
        .await?
        .take(0)
        .map_err(|e| backend(&e))
    }

    /// v1 did not persist index identity. Inspect existing vectors once; refusing a
    /// mixed legacy index is safer than silently accepting meaningless distances.
    async fn legacy_embedding_index(&self) -> Result<Option<EmbeddingIndexRow>, MemoryError> {
        let mut rows: Vec<EmbeddingIndexRow> = self.query(
            "SELECT embed_model AS model, array::len(embedding) AS dimension FROM fact WHERE embedding IS NOT NONE GROUP BY model, dimension LIMIT 2;", surrealdb::types::Object::default(),
        ).await?.take(0).map_err(|e| backend(&e))?;
        if rows.len() > 1
            || rows.first().is_some_and(|index| {
                index
                    .model
                    .as_ref()
                    .is_none_or(|model| model.trim().is_empty())
            })
        {
            return Err(MemoryError::InvalidInput("legacy memory contains incompatible embeddings; reindex before using semantic search".into()));
        }
        Ok(rows.pop())
    }

    async fn query(
        &self,
        statements: &str,
        bindings: impl IntoVariables,
    ) -> Result<IndexedResults, MemoryError> {
        self.ensure_unlocked()?;
        let bindings =
            surrealdb::types::Object::from(bindings.into_variables().map_err(|e| backend(&e))?);
        // Only an explicit, fully rolled-back transaction is safe to replay.
        // Parallel extraction can contend with policy and revision fences.
        let transactional = statements.trim_start().starts_with("BEGIN TRANSACTION;");
        for attempt in 0..8 {
            let response = self.db.query(statements).bind(bindings.clone()).await;
            let mut response = match response {
                Err(error) if transactional && attempt < 7 && transaction_conflict(&error) => {
                    tracing::debug!(attempt, "retrying rolled-back memory transaction conflict");
                    conflict_backoff(attempt).await;
                    continue;
                }
                Err(error) => return Err(backend(&error)),
                Ok(response) => response,
            };
            let errors = response.take_errors();
            if transactional && attempt < 7 && errors.values().any(transaction_conflict) {
                tracing::debug!(attempt, "retrying rolled-back memory transaction conflict");
                conflict_backoff(attempt).await;
                continue;
            }
            // A rolled-back transaction also reports cancelled sibling statements.
            // Keep the original cause so callers can reconcile a stale revision.
            if let Some((index, error)) = errors.into_iter().min_by_key(|(index, error)| {
                (
                    matches!(
                        error.query_details(),
                        Some(
                            surrealdb::types::QueryError::NotExecuted
                                | surrealdb::types::QueryError::Cancelled
                        )
                    ),
                    *index,
                )
            }) {
                return Err(MemoryError::Backend(format!("statement {index}: {error}")));
            }
            return Ok(response);
        }
        Err(MemoryError::Backend(
            "Memory transaction remained busy; retry this operation.".into(),
        ))
    }

    async fn check_embedding(&self, embedding: &Embedding) -> Result<(), MemoryError> {
        embedding.validate()?;
        let dimension_ok = embedding.dimension() == self.config.embedding_dimension;
        let indexed = self
            .embedding_index()
            .await?
            .and_then(|index| index.model)
            .or_else(|| self.config.embedding_model.clone());
        let model_ok = indexed
            .as_ref()
            .is_none_or(|model| *model == embedding.model);
        if dimension_ok && model_ok {
            Ok(())
        } else {
            Err(MemoryError::EmbeddingMismatch {
                indexed: indexed.unwrap_or_else(|| "unspecified".to_owned()),
                dimension: self.config.embedding_dimension,
                got: format!("{} ({} dims)", embedding.model, embedding.dimension()),
            })
        }
    }

    /// Runs one recall leg and converts its rows.
    async fn fact_leg(
        &self,
        statements: &str,
        bindings: impl IntoVariables,
    ) -> Result<Vec<Fact>, MemoryError> {
        let rows: Vec<FactRow> = self
            .query(statements, bindings)
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        Ok(rows.into_iter().map(FactRow::into_fact).collect())
    }
}

#[async_trait]
impl MemoryStore for SurrealStore {
    async fn admit_memory_source(
        &self,
        source: sovra_core::MemorySourceAdmission,
    ) -> Result<sovra_core::MemorySourceReceipt, MemoryError> {
        let receipt = self.admit_source(source).await?;
        self.maybe_flush_encrypted().await?;
        Ok(receipt)
    }

    async fn memory_semantics(&self) -> Result<sovra_core::MemorySemanticState, MemoryError> {
        self.semantic_state().await
    }
    async fn configure_memory_semantics(
        &self,
        target: Option<sovra_core::MemorySearchHelper>,
    ) -> Result<sovra_core::MemorySemanticState, MemoryError> {
        let state = self.configure_semantics(target).await?;
        self.maybe_flush_encrypted().await?;
        Ok(state)
    }
    async fn memory_embedding_inputs(
        &self,
        setting: &sovra_core::MemorySemanticSetting,
        ids: &[FactId],
    ) -> Result<Vec<sovra_core::MemoryEmbeddingInput>, MemoryError> {
        self.embedding_inputs(setting, ids).await
    }
    async fn memory_embedding_backlog(
        &self,
        setting: &sovra_core::MemorySemanticSetting,
        after: Option<sovra_core::MemoryCursor>,
    ) -> Result<
        (
            Vec<sovra_core::MemoryEmbeddingInput>,
            Option<sovra_core::MemoryCursor>,
        ),
        MemoryError,
    > {
        self.embedding_backlog(setting, after).await
    }
    async fn commit_memory_vectors(
        &self,
        setting: &sovra_core::MemorySemanticSetting,
        policy: sovra_core::MemoryPolicy,
        vectors: Vec<sovra_core::MemoryVector>,
    ) -> Result<(), MemoryError> {
        self.save_vectors(setting, policy, vectors).await?;
        self.maybe_flush_encrypted().await
    }
    async fn semantic_memories(
        &self,
        setting: &sovra_core::MemorySemanticSetting,
        vector: &sovra_core::file_index::semantic::EmbeddingVector,
        search: sovra_core::MemorySearch,
        now: Timestamp,
    ) -> Result<Vec<sovra_core::MemorySemanticHit>, MemoryError> {
        self.nearest_memories(setting, vector, search, now).await
    }
    async fn health(&self) -> Result<(), MemoryError> {
        self.ensure_unlocked()?;
        // No .bind(): the unit type is not an object-like variable set.
        let response = self
            .db
            .query("RETURN true;")
            .await
            .map_err(|e| backend(&e))?;
        ensure_ok(response).map(|_| ())
    }

    async fn search_memory_sources(
        &self,
        query: sovra_core::MemorySearch,
        now: Timestamp,
    ) -> Result<Vec<sovra_core::MemorySourceEvidence>, MemoryError> {
        self.evidence_sources(
            query,
            now,
            sovra_core::knowledge_analysis::Language::English,
            true,
        )
        .await
    }
    async fn search_source_language(
        &self,
        query: sovra_core::MemorySearch,
        now: Timestamp,
        language: sovra_core::knowledge_analysis::Language,
    ) -> Result<Vec<sovra_core::MemorySourceEvidence>, MemoryError> {
        self.evidence_sources(query, now, language, false).await
    }
    async fn stop_memory_source(&self, id: &EpisodeId, at: Timestamp) -> Result<(), MemoryError> {
        self.revoke_evidence(id, at).await?;
        self.maybe_flush_encrypted().await
    }
    async fn memory_episodes(&self, ids: &[EpisodeId]) -> Result<Vec<Episode>, MemoryError> {
        self.evidence_batch(ids).await
    }
    async fn memory_preceding_sources(&self, id: &EpisodeId) -> Result<Vec<Episode>, MemoryError> {
        self.preceding_evidence(id).await
    }
    async fn memory_revision(&self) -> Result<u64, MemoryError> {
        self.query(
            "SELECT VALUE revision FROM ONLY meta:memory_facts;",
            surrealdb::types::Object::default(),
        )
        .await?
        .take::<Option<u64>>(0)
        .map_err(|error| backend(&error))?
        .ok_or_else(|| MemoryError::Backend("missing fact revision".into()))
    }
    async fn memory_revocation_revision(&self) -> Result<u64, MemoryError> {
        self.query(
            "SELECT VALUE revocation_revision ?? 0 FROM ONLY meta:memory_facts;",
            surrealdb::types::Object::default(),
        )
        .await?
        .take::<Option<u64>>(0)
        .map_err(|error| backend(&error))?
        .ok_or_else(|| MemoryError::Backend("missing fact revocation revision".into()))
    }
    async fn profile_facts(&self, limit: usize) -> Result<Vec<Fact>, MemoryError> {
        if limit > sovra_core::MAX_RECALL_RESULTS {
            return Err(MemoryError::InvalidInput(
                "too many profile details requested".into(),
            ));
        }
        if limit == 0 {
            return Ok(Vec::new());
        }
        // Typed notes have no extractor; extracted details name the person `user`.
        // Core re-checks every row (`is_about_person`, validity) before use.
        let sql = format!(
            "SELECT {} FROM fact WHERE stopped_at IS NONE AND invalid_at IS NONE \
             AND expired_at IS NONE AND (extractor IS NONE OR entities CONTAINSANY \
             ['user', 'User', 'USER', 'you', 'You']) ORDER BY created_at DESC LIMIT {limit};",
            facts::FIELDS
        );
        self.fact_leg(&sql, surrealdb::types::Object::default())
            .await
    }

    async fn memory_connections(
        &self,
        id: &FactId,
    ) -> Result<sovra_core::MemoryNeighborhood, MemoryError> {
        self.connected_memories(id).await
    }
    async fn save_memory_extraction(
        &self,
        claim: &sovra_core::MemoryClaim,
        extracted: &sovra_core::MemoryExtractedChunk,
        at: Timestamp,
    ) -> Result<(), MemoryError> {
        self.stage_extraction(claim, extracted, at).await?;
        self.maybe_flush_encrypted().await
    }
    async fn memory_policy(&self) -> Result<sovra_core::MemoryPolicy, MemoryError> {
        self.read_memory_policy().await
    }
    async fn set_memory_enabled(
        &self,
        enabled: bool,
    ) -> Result<sovra_core::MemoryPolicy, MemoryError> {
        let policy = self.change_memory_policy(enabled).await?;
        self.maybe_flush_encrypted().await?;
        Ok(policy)
    }
    async fn enqueue_memory(
        &self,
        input: sovra_core::MemoryInput,
    ) -> Result<EpisodeId, MemoryError> {
        let id = self.enqueue(input).await?;
        self.maybe_flush_encrypted().await?;
        Ok(id)
    }
    async fn claim_memory(
        &self,
        at: Timestamp,
    ) -> Result<Option<sovra_core::MemoryClaim>, MemoryError> {
        let claim = self.claim(at).await?;
        self.maybe_flush_encrypted().await?;
        Ok(claim)
    }
    async fn complete_memory(
        &self,
        claim: &sovra_core::MemoryClaim,
        candidates: Vec<sovra_core::MemoryCandidate>,
        model: &str,
        at: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        let ids = self.finish(claim, candidates, model, at).await?;
        self.maybe_flush_encrypted().await?;
        Ok(ids)
    }
    async fn fail_memory(
        &self,
        claim: &sovra_core::MemoryClaim,
        message: &str,
        at: Timestamp,
    ) -> Result<(), MemoryError> {
        self.fail(claim, message, at).await?;
        self.maybe_flush_encrypted().await
    }
    async fn release_memory(
        &self,
        claim: &sovra_core::MemoryClaim,
        at: Timestamp,
    ) -> Result<(), MemoryError> {
        self.release(claim, at).await?;
        self.maybe_flush_encrypted().await
    }
    async fn extend_memory_claim(
        &self,
        claim: &sovra_core::MemoryClaim,
        at: Timestamp,
    ) -> Result<Timestamp, MemoryError> {
        let ts = self.extend_claim(claim, at).await?;
        self.maybe_flush_encrypted().await?;
        Ok(ts)
    }
    async fn memory_next_due(&self, at: Timestamp) -> Result<Option<Timestamp>, MemoryError> {
        self.next_due(at).await
    }
    async fn memory_job(&self, episode: &EpisodeId) -> Result<sovra_core::MemoryJob, MemoryError> {
        self.read_job(episode).await
    }

    async fn retry_failed_memories(&self) -> Result<usize, MemoryError> {
        let count = self.retry_failed().await?;
        self.maybe_flush_encrypted().await?;
        Ok(count)
    }

    async fn remember_note(&self, note: sovra_core::MemoryNote) -> Result<FactId, MemoryError> {
        let id = self.save_note(note).await?;
        self.maybe_flush_encrypted().await?;
        Ok(id)
    }

    async fn record_episode(&self, episode: NewEpisode) -> Result<EpisodeId, MemoryError> {
        episode.validate()?;
        let row = NewEpisodeRow {
            session_id: episode.session_id,
            kind: kind_to_str(episode.kind).to_owned(),
            content: episode.content,
            occurred_at: episode.occurred_at.millis(),
        };
        let mut response = self.query(
            "BEGIN TRANSACTION;
             IF !(SELECT VALUE enabled FROM ONLY meta:remembering) { THROW 'remembering is paused'; };
             UPDATE meta:remembering SET revision += 1;
             LET $created = (CREATE ONLY episode CONTENT $data RETURN VALUE id);
             RETURN $created;
             COMMIT TRANSACTION;",
            ("data", row),
        ).await?;
        let index = response.num_statements().saturating_sub(2);
        let id: Option<RecordId> = response.take(index).map_err(|e| backend(&e))?;
        let episode_id = id
            .map(|id| EpisodeId(id.to_sql()))
            .ok_or_else(|| MemoryError::Backend("CREATE episode returned nothing".to_owned()))?;
        self.maybe_flush_encrypted().await?;
        Ok(episode_id)
    }

    async fn episode(&self, id: &EpisodeId) -> Result<Episode, MemoryError> {
        let row: Option<EpisodeRow> = self
            .query(
                "SELECT id, session_id, kind, content, occurred_at FROM ONLY $episode;",
                ("episode", parse_id(&id.0, "episode")?),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        row.ok_or_else(|| MemoryError::NotFound(id.0.clone()))?
            .into_episode()
    }

    async fn recent_episodes(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<Episode>, MemoryError> {
        if limit > sovra_core::MAX_RECALL_RESULTS
            || session_id.trim().is_empty()
            || session_id.len() > 512
        {
            return Err(MemoryError::InvalidInput(
                "invalid episode history request".into(),
            ));
        }
        if limit == 0 {
            return Ok(Vec::new());
        }
        let rows: Vec<EpisodeRow> = self
            .query(
                "SELECT id, session_id, kind, content, occurred_at FROM episode \
                 WHERE session_id = $session_id ORDER BY occurred_at DESC LIMIT $limit;",
                (
                    "session_id",
                    session_id.to_owned(),
                    "limit",
                    i64::try_from(limit).unwrap_or(i64::MAX),
                ),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        rows.into_iter().map(EpisodeRow::into_episode).collect()
    }

    async fn save_fact(&self, fact: NewFact) -> Result<FactId, MemoryError> {
        fact.validate()?;
        if let Some(embedding) = &fact.embedding {
            self.check_embedding(embedding).await?;
        }
        let write = facts::prepare(fact, self.next_fact_ms(), None)?;
        let mut response = self
            .query(
                &format!(
                    "BEGIN TRANSACTION; {} RETURN $created; COMMIT TRANSACTION;",
                    facts::WRITE
                ),
                ("write", write),
            )
            .await?;
        // The SDK includes BEGIN/COMMIT responses; RETURN is immediately before COMMIT.
        let result_index = response.num_statements().saturating_sub(2);
        let id: Option<RecordId> = response.take(result_index).map_err(|e| backend(&e))?;
        let fact_id = id
            .map(|id| FactId(id.to_sql()))
            .ok_or_else(|| MemoryError::Backend("CREATE fact returned nothing".to_owned()))?;
        self.maybe_flush_encrypted().await?;
        Ok(fact_id)
    }

    async fn invalidate_fact(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        let record_id = parse_id(&id.0, "fact")?;
        let updated: Vec<RecordId> = self
            .query(
                "BEGIN TRANSACTION; UPDATE meta:memory_facts SET revision += 1, revocation_revision = (revocation_revision ?? 0) + 1; UPDATE $fact SET invalid_at = invalid_at ?? $at, expired_at = expired_at ?? $at RETURN VALUE id; COMMIT TRANSACTION;",
                ("fact", record_id, "at", at.millis()),
            )
            .await?
            .take(2)
            .map_err(|e| backend(&e))?;
        if updated.is_empty() {
            return Err(MemoryError::NotFound(id.0.clone()));
        }
        // Keep the vector row for bi-temporal historical recall (`valid_at` / `known_at`).
        // Only explicit withdrawal (`stop_memory`, `remove_memory`, `stop_memory_source`)
        // prunes vectors from the active semantic index.
        self.maybe_flush_encrypted().await
    }

    async fn stop_memory(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        let record_id = parse_id(&id.0, "fact")?;
        let updated: Vec<RecordId> = self.query(
            "BEGIN TRANSACTION; UPDATE meta:memory_facts SET revision += 1, revocation_revision = (revocation_revision ?? 0) + 1; UPDATE $fact SET stopped_at = stopped_at ?? $at, invalid_at = invalid_at ?? $at, expired_at = expired_at ?? $at RETURN VALUE id;
             UPDATE (SELECT VALUE episode FROM $fact<-produced<-memory_job) SET raw_withdrawn_at = raw_withdrawn_at ?? $at;
             UPDATE memory_job SET state = 'cancelled', token = NONE
                 WHERE state IN ['pending', 'processing'] AND (episode.revoked_at IS NOT NONE OR episode.raw_withdrawn_at IS NOT NONE);
             COMMIT TRANSACTION;",
            ("fact", record_id.clone(), "at", at.millis()),
        ).await?.take(2).map_err(|error| backend(&error))?;
        if updated.is_empty() {
            return Err(MemoryError::NotFound(id.0.clone()));
        }
        if let Err(error) = self.delete_fact_vectors(&[record_id]).await {
            tracing::warn!(%error, "failed to prune stopped fact vector");
        }
        self.maybe_flush_encrypted().await
    }

    async fn remove_memory(&self, id: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        self.remove_history(id, at).await?;
        self.maybe_flush_encrypted().await
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        const FACT_FIELDS: &str = facts::FIELDS;
        query.validate()?;
        if query.limit == 0 {
            return Ok(Vec::new());
        }
        // Over-fetch when KNN post-filtering or multi-leg RRF fusion needs depth.
        // Single-leg text/recency/entity queries filter before LIMIT, so fetching
        // more than `query.limit` only discards extra rows and graph-edge lookups.
        let fetch = if query.embedding.is_some() {
            (query.limit * 4).max(10)
        } else {
            query.limit
        };
        let current = if query.include_expired {
            "stopped_at IS NONE"
        } else {
            "stopped_at IS NONE AND invalid_at IS NONE AND expired_at IS NONE"
        };
        let entity = query
            .entity
            .as_ref()
            .map_or("", |_| " AND $entity IN entities");
        let entity_value = query.entity.clone().unwrap_or_default();
        let valid = match (query.valid_at, query.include_expired) {
            (None, _) => "",
            (Some(_), false) => " AND (valid_at IS NONE OR valid_at <= $valid)",
            (Some(_), true) => {
                " AND (valid_at IS NONE OR valid_at <= $valid) AND (invalid_at IS NONE OR invalid_at > $valid OR ($has_known AND expired_at > $known))"
            }
        };
        let known = match (query.known_at, query.include_expired) {
            (None, _) => "",
            (Some(_), false) => " AND created_at <= $known",
            (Some(_), true) => {
                " AND created_at <= $known AND (expired_at IS NONE OR expired_at > $known)"
            }
        };
        let valid_value = query.valid_at.map_or(0, Timestamp::millis);
        let known_value = query.known_at.map_or(0, Timestamp::millis);

        let mut legs = Vec::new();
        if let Some(embedding) = &query.embedding {
            self.check_embedding(embedding).await?;
            let sql = format!(
                "SELECT {FACT_FIELDS}, vector::distance::knn() AS knn_distance FROM fact WITH NOINDEX \
                 WHERE embedding <|{fetch},COSINE|> $vector AND {current}{entity}{valid}{known} \
                 ORDER BY knn_distance ASC;"
            );
            legs.push(
                self.fact_leg(
                    &sql,
                    (
                        "vector",
                        embedding.vector.clone(),
                        "entity",
                        entity_value.clone(),
                        "valid",
                        valid_value,
                        "known",
                        known_value,
                        "has_known",
                        query.known_at.is_some(),
                    ),
                )
                .await?,
            );
        }
        if let Some(text) = &query.text {
            let sql = format!(
                "SELECT {FACT_FIELDS}, search::score(1) AS text_score FROM fact \
                 WHERE content @1@ $text AND {current}{entity}{valid}{known} \
                 ORDER BY text_score DESC LIMIT {fetch};"
            );
            legs.push(
                self.fact_leg(
                    &sql,
                    (
                        "text",
                        text.clone(),
                        "entity",
                        entity_value.clone(),
                        "valid",
                        valid_value,
                        "known",
                        known_value,
                        "has_known",
                        query.known_at.is_some(),
                    ),
                )
                .await?,
            );
        }
        if legs.is_empty() {
            if let Some(entity_name) = &query.entity {
                // Start from the indexed entity node(s) and follow `<-mentions<-fact`
                // instead of scanning every fact. Keep `$entity IN entities` so exact
                // case matching stays identical when spellings share a node.
                let sql = format!(
                    "LET $candidates = array::distinct(array::flatten(\
                         (SELECT VALUE <-mentions<-fact FROM entity WHERE name_lower = $entity_lower)\
                     ));\
                     SELECT {FACT_FIELDS} FROM $candidates \
                     WHERE {current}{entity}{valid}{known} ORDER BY created_at DESC LIMIT {fetch};"
                );
                let rows: Vec<FactRow> = self
                    .query(
                        &sql,
                        (
                            "entity_lower",
                            entity_name.trim().to_lowercase(),
                            "entity",
                            entity_value,
                            "valid",
                            valid_value,
                            "known",
                            known_value,
                            "has_known",
                            query.known_at.is_some(),
                        ),
                    )
                    .await?
                    .take(1)
                    .map_err(|e| backend(&e))?;
                legs.push(rows.into_iter().map(FactRow::into_fact).collect());
            } else {
                let sql = format!(
                    "SELECT {FACT_FIELDS} FROM fact \
                     WHERE {current}{valid}{known} ORDER BY created_at DESC LIMIT {fetch};"
                );
                legs.push(
                    self.fact_leg(
                        &sql,
                        (
                            "valid",
                            valid_value,
                            "known",
                            known_value,
                            "has_known",
                            query.known_at.is_some(),
                        ),
                    )
                    .await?,
                );
            }
        }
        Ok(fuse_rrf(legs, query.limit))
    }

    async fn list_memory_sources(
        &self,
        query: sovra_core::MemorySourceQuery,
    ) -> Result<sovra_core::MemorySourcePage, MemoryError> {
        self.source_page(query).await
    }

    async fn review_memory_source(
        &self,
        id: &EpisodeId,
    ) -> Result<sovra_core::MemorySourceRecord, MemoryError> {
        self.source_record(id).await
    }

    async fn list_memory_subjects(
        &self,
        query: sovra_core::MemorySubjectQuery,
    ) -> Result<sovra_core::MemorySubjectPage, MemoryError> {
        self.subject_page(query).await
    }

    async fn list_memories(
        &self,
        query: sovra_core::MemoryListQuery,
    ) -> Result<sovra_core::MemoryPage, MemoryError> {
        self.memory_page(query).await
    }

    async fn memory_fact(&self, id: &FactId) -> Result<Fact, MemoryError> {
        self.exact_fact(id).await
    }

    async fn correct_memory(
        &self,
        correction: sovra_core::MemoryCorrection,
    ) -> Result<FactId, MemoryError> {
        let id = self.user_correction(correction).await?;
        self.maybe_flush_encrypted().await?;
        Ok(id)
    }

    async fn keep_same_details(
        &self,
        links: &[sovra_core::MemorySameDetail],
    ) -> Result<(), MemoryError> {
        self.link_repeated_details(links).await?;
        self.maybe_flush_encrypted().await
    }

    async fn save_chat_thread(&self, thread: &ChatThread) -> Result<(), MemoryError> {
        let messages_json = serde_json::to_string(&thread.messages)
            .map_err(|e| MemoryError::Backend(format!("serialize chat messages: {e}")))?;
        let room_json = sovra_core::teams::room_to_json(&thread.room);
        let record_id = self
            .record_key("chat_thread", "session_id", &thread.id)
            .await?;
        let row = ChatThreadRow {
            session_id: thread.id.clone(),
            title: thread.title.clone(),
            kind: match thread.kind {
                ConversationKind::Chat => "chat".to_owned(),
                ConversationKind::Scheduled => "scheduled".to_owned(),
            },
            schedule_id: thread.schedule_id.clone(),
            pinned: thread.pinned,
            created_at: thread.created_at.millis(),
            updated_at: thread.updated_at.millis(),
            last_message_preview: thread.last_message_preview.clone(),
            messages_json,
            deleted_at: thread.deleted_at.map(Timestamp::millis),
            room_json,
        };
        self.query(
            "UPSERT $record CONTENT $data;",
            ("record", record_id, "data", row),
        )
        .await?;
        self.maybe_flush_encrypted().await
    }

    async fn list_chat_threads(&self, limit: usize) -> Result<Vec<ChatThread>, MemoryError> {
        // Pinned conversations are kept whatever their age: listing only the most
        // recent ones made a pinned conversation unreachable once enough newer ones
        // existed. Both reads walk the `updated_at` index; the rest of the list is
        // the most recent of the others.
        const FIELDS: &str = "session_id, title, kind, schedule_id, pinned, created_at, updated_at, \
                 last_message_preview, messages_json, deleted_at, room_json";
        let mut found = self
            .query(
                &format!(
                    "SELECT {FIELDS} FROM chat_thread WHERE deleted_at IS NONE AND pinned = true \
                     ORDER BY updated_at DESC LIMIT $limit; \
                     SELECT {FIELDS} FROM chat_thread WHERE deleted_at IS NONE \
                     ORDER BY updated_at DESC LIMIT $limit;"
                ),
                ("limit", i64::try_from(limit).unwrap_or(i64::MAX)),
            )
            .await?;
        let mut rows: Vec<ChatThreadRow> = found.take(0).map_err(|e| backend(&e))?;
        let recent: Vec<ChatThreadRow> = found.take(1).map_err(|e| backend(&e))?;
        for row in recent {
            if rows.len() >= limit {
                break;
            }
            if !row.pinned {
                rows.push(row);
            }
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.updated_at));
        rows.into_iter().map(ChatThreadRow::into_thread).collect()
    }

    async fn chat_thread(&self, session: &str) -> Result<Option<ChatThread>, MemoryError> {
        let mut found = self.query(
            "SELECT session_id, title, kind, schedule_id, pinned, created_at, updated_at, last_message_preview, messages_json, deleted_at, room_json FROM chat_thread WHERE session_id = $chat_id AND deleted_at IS NONE LIMIT 1;",
            ("chat_id", session.to_owned()),
        ).await?;
        let rows: Vec<ChatThreadRow> = found.take(0).map_err(|e| backend(&e))?;
        rows.into_iter()
            .next()
            .map(ChatThreadRow::into_thread)
            .transpose()
    }

    async fn delete_chat_thread(&self, session_id: &str, at: Timestamp) -> Result<(), MemoryError> {
        let record_id = self
            .record_key("chat_thread", "session_id", session_id)
            .await?;
        self.query(
            "UPDATE $record SET deleted_at = $at;",
            ("record", record_id, "at", at.millis()),
        )
        .await?;
        self.maybe_flush_encrypted().await
    }

    async fn load_team(&self) -> Result<Option<Vec<TeamMember>>, MemoryError> {
        let rows: Vec<TeamRow> = self
            .query(
                "SELECT members_json FROM $record;",
                ("record", RecordId::new("team", "roster")),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        rows.into_iter()
            .next()
            .map(|row| {
                serde_json::from_str(&row.members_json)
                    .map_err(|e| MemoryError::Backend(format!("deserialize team: {e}")))
            })
            .transpose()
    }

    async fn save_team(&self, members: &[TeamMember]) -> Result<(), MemoryError> {
        let members_json = serde_json::to_string(members)
            .map_err(|e| MemoryError::Backend(format!("serialize team: {e}")))?;
        self.query(
            "UPSERT $record CONTENT $data;",
            (
                "record",
                RecordId::new("team", "roster"),
                "data",
                TeamRow { members_json },
            ),
        )
        .await?;
        self.maybe_flush_encrypted().await
    }

    async fn search_artifact_contents(
        &self,
        query: &str,
        language: sovra_core::knowledge_analysis::Language,
    ) -> Result<Option<Vec<sovra_core::knowledge_analysis::Excerpt>>, MemoryError> {
        self.artifact_excerpts(query, language).await.map(Some)
    }
    async fn list_artifacts(&self) -> Result<Vec<Artifact>, MemoryError> {
        let rows: Vec<ArtifactRow> = self
            .query(
                "SELECT artifact_id, updated_at, artifact_json, deleted_at FROM artifact \
                 WHERE deleted_at IS NONE ORDER BY updated_at DESC LIMIT $limit;",
                // A library far beyond any desktop user's; bounds one query's memory.
                ("limit", 10_000_i64),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        rows.into_iter()
            .map(|row| {
                serde_json::from_str(&row.artifact_json)
                    .map_err(|e| MemoryError::Backend(format!("deserialize artifact: {e}")))
            })
            .collect()
    }

    async fn list_decisions(
        &self,
        offset: usize,
    ) -> Result<Vec<sovra_core::decisions::DecisionSummary>, MemoryError> {
        self.decision_list(offset).await
    }

    async fn decision(
        &self,
        id: &str,
    ) -> Result<Option<sovra_core::decisions::DecisionRecord>, MemoryError> {
        self.decision_get(id).await
    }

    async fn save_decision(
        &self,
        record: &sovra_core::decisions::DecisionRecord,
        expected_revision: u64,
    ) -> Result<(), MemoryError> {
        self.decision_save(record, expected_revision).await?;
        self.maybe_flush_encrypted().await
    }

    async fn list_records(
        &self,
        kind: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<String>, MemoryError> {
        self.record_list(kind, offset, limit).await
    }

    async fn record(&self, kind: &str, id: &str) -> Result<Option<String>, MemoryError> {
        self.record_get(kind, id).await
    }

    async fn save_record(
        &self,
        row: &sovra_core::records::RecordRow,
        expected_revision: u64,
    ) -> Result<(), MemoryError> {
        self.record_save(row, expected_revision).await?;
        self.maybe_flush_encrypted().await
    }

    async fn save_artifact(&self, artifact: &Artifact) -> Result<(), MemoryError> {
        let artifact_json = serde_json::to_string(artifact)
            .map_err(|e| MemoryError::Backend(format!("serialize artifact: {e}")))?;
        let mut data = surrealdb::types::Object::default();
        data.insert("artifact_id", artifact.id.clone());
        data.insert("updated_at", artifact.updated_at.millis());
        data.insert("artifact_json", artifact_json);
        data.insert(
            "searchable",
            format!("{}\n{}", artifact.title, artifact.content),
        );
        data.insert("search_title", artifact.title.clone());
        let record = self
            .record_key("artifact", "artifact_id", &artifact.id)
            .await?;
        self.query(
            "UPSERT $record CONTENT $data;",
            ("record", record, "data", data),
        )
        .await?;
        self.maybe_flush_encrypted().await
    }

    async fn delete_artifact(&self, id: &str, at: Timestamp) -> Result<(), MemoryError> {
        let record = self.record_key("artifact", "artifact_id", id).await?;
        self.query(
            "UPDATE $record SET deleted_at = $at, searchable=NONE, search_title=NONE;",
            ("record", record, "at", at.millis()),
        )
        .await?;
        self.maybe_flush_encrypted().await
    }

    async fn load_connections(
        &self,
    ) -> Result<Option<sovra_core::connections::ConnectionsState>, MemoryError> {
        let rows: Vec<TeamRow> = self
            .query(
                "SELECT members_json FROM $record;",
                ("record", RecordId::new("team", "connections")),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        rows.into_iter()
            .next()
            .map(|row| {
                serde_json::from_str(&row.members_json)
                    .map_err(|e| MemoryError::Backend(format!("deserialize connections: {e}")))
            })
            .transpose()
    }

    async fn save_connections(
        &self,
        state: &sovra_core::connections::ConnectionsState,
    ) -> Result<(), MemoryError> {
        let members_json = serde_json::to_string(state)
            .map_err(|e| MemoryError::Backend(format!("serialize connections: {e}")))?;
        self.query(
            "UPSERT $record CONTENT $data;",
            (
                "record",
                RecordId::new("team", "connections"),
                "data",
                TeamRow { members_json },
            ),
        )
        .await?;
        self.maybe_flush_encrypted().await
    }

    async fn load_auth(&self) -> Result<Option<sovra_core::auth::AuthRecords>, MemoryError> {
        let rows: Vec<TeamRow> = self
            .query(
                "SELECT members_json FROM $record;",
                ("record", RecordId::new("team", "auth")),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        rows.into_iter()
            .next()
            .map(|row| {
                serde_json::from_str(&row.members_json)
                    .map_err(|e| MemoryError::Backend(format!("deserialize auth: {e}")))
            })
            .transpose()
    }

    async fn save_auth(&self, records: &sovra_core::auth::AuthRecords) -> Result<(), MemoryError> {
        let members_json = serde_json::to_string(records)
            .map_err(|e| MemoryError::Backend(format!("serialize auth: {e}")))?;
        self.query(
            "UPSERT $record CONTENT $data;",
            (
                "record",
                RecordId::new("team", "auth"),
                "data",
                TeamRow { members_json },
            ),
        )
        .await?;
        self.maybe_flush_encrypted().await
    }
}

// --- rows ---------------------------------------------------------------------------

#[derive(Debug, SurrealValue)]
struct TeamRow {
    members_json: String,
}

#[derive(Debug, SurrealValue)]
struct ArtifactRow {
    artifact_id: String,
    updated_at: i64,
    artifact_json: String,
    deleted_at: Option<i64>,
}

#[derive(Debug, SurrealValue)]
struct ChatThreadRow {
    session_id: String,
    title: String,
    kind: String,
    schedule_id: Option<String>,
    pinned: bool,
    created_at: i64,
    updated_at: i64,
    last_message_preview: String,
    messages_json: String,
    deleted_at: Option<i64>,
    room_json: Option<String>,
}

impl ChatThreadRow {
    fn into_thread(self) -> Result<ChatThread, MemoryError> {
        let messages = serde_json::from_str(&self.messages_json)
            .map_err(|e| MemoryError::Backend(format!("deserialize chat messages: {e}")))?;
        let kind = match self.kind.as_str() {
            "scheduled" => ConversationKind::Scheduled,
            _ => ConversationKind::Chat,
        };
        let mut thread = ChatThread {
            id: self.session_id,
            title: self.title,
            kind,
            schedule_id: self.schedule_id,
            pinned: self.pinned,
            created_at: Timestamp(self.created_at),
            updated_at: Timestamp(self.updated_at),
            last_message_preview: self.last_message_preview,
            messages,
            deleted_at: self.deleted_at.map(Timestamp),
            room: sovra_core::teams::room_from_json(self.room_json.as_deref()),
        };
        thread.restore_legacy_team_title();
        thread.name_after_its_workflow();
        Ok(thread)
    }
}

#[derive(Debug, SurrealValue)]
struct NewEpisodeRow {
    session_id: String,
    kind: String,
    content: String,
    occurred_at: i64,
}

#[derive(Debug, SurrealValue)]
struct EpisodeRow {
    id: RecordId,
    session_id: String,
    kind: String,
    content: String,
    occurred_at: i64,
}

impl EpisodeRow {
    fn into_episode(self) -> Result<Episode, MemoryError> {
        Ok(Episode {
            id: EpisodeId(self.id.to_sql()),
            session_id: self.session_id,
            kind: kind_from_str(&self.kind)?,
            content: self.content,
            occurred_at: Timestamp(self.occurred_at),
        })
    }
}

/// What the last successful schema write recorded.
#[derive(Debug, SurrealValue)]
struct SchemaRow {
    version: Option<i64>,
    /// Fingerprint of the static definitions; absent in stores written before it existed.
    definitions: Option<String>,
    /// Fingerprint of the search helper's table and index definitions.
    semantic: Option<String>,
}

#[derive(SurrealValue)]
struct SchemaBindings {
    version: i64,
    model: Option<String>,
    dimension: usize,
    definitions: String,
}

#[derive(Debug, SurrealValue)]
struct EmbeddingIndexRow {
    model: Option<String>,
    dimension: usize,
}

#[derive(Debug, SurrealValue)]
struct FactRow {
    evidence: Option<String>,
    extractor: Option<String>,
    id: RecordId,
    content: String,
    entities: Option<Vec<String>>,
    source: Option<RecordId>,
    replaces: Option<RecordId>,
    created_at: i64,
    valid_at: Option<i64>,
    invalid_at: Option<i64>,
    expired_at: Option<i64>,
    stopped_at: Option<i64>,
}

impl FactRow {
    fn into_fact(self) -> Fact {
        Fact {
            id: FactId(self.id.to_sql()),
            content: self.content,
            entities: self.entities.unwrap_or_default(),
            source: self.source.map(|id| EpisodeId(id.to_sql())),
            replaces: self.replaces.map(|id| FactId(id.to_sql())),
            extraction: self
                .extractor
                .zip(self.evidence)
                .map(|(model, evidence)| sovra_core::MemoryExtraction { model, evidence }),
            created_at: Timestamp(self.created_at),
            valid_at: self.valid_at.map(Timestamp),
            invalid_at: self.invalid_at.map(Timestamp),
            expired_at: self.expired_at.map(Timestamp),
            stopped_at: self.stopped_at.map(Timestamp),
        }
    }
}

// --- helpers ------------------------------------------------------------------------

fn kind_to_str(kind: EpisodeKind) -> &'static str {
    match kind {
        EpisodeKind::UserMessage => "user_message",
        EpisodeKind::AgentMessage => "agent_message",
        EpisodeKind::ToolCall => "tool_call",
        EpisodeKind::ToolResult => "tool_result",
        EpisodeKind::Note => "note",
    }
}

fn kind_from_str(kind: &str) -> Result<EpisodeKind, MemoryError> {
    match kind {
        "user_message" => Ok(EpisodeKind::UserMessage),
        "agent_message" => Ok(EpisodeKind::AgentMessage),
        "tool_call" => Ok(EpisodeKind::ToolCall),
        "tool_result" => Ok(EpisodeKind::ToolResult),
        "note" => Ok(EpisodeKind::Note),
        other => Err(MemoryError::Backend(format!(
            "unknown episode kind `{other}`"
        ))),
    }
}

/// Deterministic entity record key so the same name always upserts one record.
/// It folds case and punctuation and keeps 64 characters, so two different ids can
/// share it: records stored by id go through [`SurrealStore::record_key`].
fn entity_key(name: &str) -> String {
    let mut key: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    key.truncate(64);
    if key.is_empty() {
        key.push('_');
    }
    key
}

fn parse_id(id: &str, table: &str) -> Result<RecordId, MemoryError> {
    let record = RecordId::parse_simple(id)
        .map_err(|_| MemoryError::InvalidInput("invalid memory record id".into()))?;
    if record.table != table.into() {
        return Err(MemoryError::InvalidInput("wrong memory record type".into()));
    }
    Ok(record)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn backend(error: &surrealdb::Error) -> MemoryError {
    MemoryError::Backend(error.to_string())
}

/// How often the schema write is retried when another process commits at the same time.
const SCHEMA_RETRIES: u32 = 3;

/// How often the open database marks itself alive.
const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(10);

/// A commit that lost to another writer; the same statements pass when run again.
fn is_write_conflict(error: &MemoryError) -> bool {
    match error {
        MemoryError::Backend(text) | MemoryError::Unavailable(text) => {
            let text = text.to_lowercase();
            text.contains("transaction conflict") || text.contains("write conflict")
        }
        MemoryError::InvalidInput(_)
        | MemoryError::NotFound(_)
        | MemoryError::EmbeddingMismatch { .. } => false,
    }
}

fn transaction_conflict(error: &surrealdb::Error) -> bool {
    matches!(
        error.query_details(),
        Some(surrealdb::types::QueryError::TransactionConflict)
    )
}

/// Deterministic jittered exponential backoff for rolled-back MVCC conflicts.
/// Uses a dedicated sleeper thread with `park_timeout` so the caller's async
/// worker thread is never blocked and `sovra-store-surreal` remains free of `tokio`.
async fn conflict_backoff(attempt: usize) {
    const SCHEDULE_MS: [u64; 7] = [2, 5, 12, 25, 50, 100, 150];
    let base = SCHEDULE_MS[attempt.min(SCHEDULE_MS.len() - 1)];
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::from(d.subsec_nanos()));
    let jitter = nanos % (base / 2 + 1);
    let delay = std::time::Duration::from_millis(base + jitter);
    let state = Arc::new(std::sync::Mutex::new((false, None::<std::task::Waker>)));
    let thread_state = Arc::clone(&state);
    if std::thread::Builder::new()
        .name("sovra-mvcc-backoff".into())
        .spawn(move || {
            let deadline = std::time::Instant::now() + delay;
            loop {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                std::thread::park_timeout(remaining);
            }
            if let Ok(mut guard) = thread_state.lock() {
                guard.0 = true;
                if let Some(waker) = guard.1.take() {
                    waker.wake();
                }
            }
        })
        .is_err()
    {
        return;
    }
    futures::future::poll_fn(|cx| {
        if let Ok(mut guard) = state.lock() {
            if guard.0 {
                return std::task::Poll::Ready(());
            }
            guard.1 = Some(cx.waker().clone());
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
}

fn unavailable(error: &surrealdb::Error) -> MemoryError {
    MemoryError::Unavailable(error.to_string())
}

/// Surfaces per-statement errors, which `.await` alone does not.
fn ensure_ok(mut response: IndexedResults) -> Result<IndexedResults, MemoryError> {
    let errors = response.take_errors();
    if let Some((index, error)) = errors.into_iter().next() {
        return Err(MemoryError::Backend(format!("statement {index}: {error}")));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lost_commit_is_retried_at_open() {
        assert!(is_write_conflict(&MemoryError::Backend(
            "statement 39: Cannot COMMIT: Transaction conflict: Transaction write conflict".into()
        )));
        assert!(is_write_conflict(&MemoryError::Unavailable(
            "write conflict".into()
        )));
        assert!(!is_write_conflict(&MemoryError::Backend(
            "unsupported memory schema 99".into()
        )));
        assert!(!is_write_conflict(&MemoryError::InvalidInput(
            "conflict".into()
        )));
    }

    fn search_helper() -> sovra_core::MemorySearchHelper {
        use sovra_core::models::{ModelConnection, ModelDestination, ModelInfo, ProviderKind};
        let mut connection = ModelConnection::new("search", ProviderKind::OpenAiCompatible);
        connection.base_url = "http://localhost:1234/v1".into();
        sovra_core::MemorySearchHelper::Service(
            ModelDestination::for_embeddings(
                &connection,
                &ModelInfo {
                    id: "embed".into(),
                    output_modalities: vec!["embeddings".into()],
                    ..Default::default()
                },
            )
            .unwrap(),
        )
    }

    /// A comment put on an index by hand survives only while nobody redefines the
    /// index, so it shows whether an open ran the definitions again.
    const MARK: &str =
        "DEFINE INDEX OVERWRITE fact_created ON fact FIELDS created_at COMMENT 'kept';";

    async fn marked(store: &SurrealStore) -> bool {
        let indexes: Option<surrealdb::types::Object> = store
            .db
            .query("INFO FOR TABLE fact;")
            .await
            .unwrap()
            .take("indexes")
            .unwrap();
        indexes
            .unwrap()
            .get("fact_created")
            .unwrap()
            .to_sql()
            .contains("kept")
    }

    #[tokio::test]
    async fn unchanged_definitions_are_not_rebuilt_but_changed_ones_converge() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        store.db.query(MARK).await.unwrap().check().unwrap();
        store.apply_schema().await.unwrap();
        assert!(marked(&store).await, "an unchanged index was redefined");

        // A different saved fingerprint is what a changed definition looks like.
        store
            .db
            .query("UPDATE meta:schema SET definitions = 'an earlier build';")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.apply_schema().await.unwrap();
        assert!(!marked(&store).await, "a changed definition was kept");
        store.db.query(MARK).await.unwrap().check().unwrap();
        store.apply_schema().await.unwrap();
        assert!(marked(&store).await);

        // A store written before fingerprints existed is brought up to date once.
        store
            .db
            .query("UPDATE meta:schema UNSET definitions;")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.apply_schema().await.unwrap();
        assert!(!marked(&store).await);
    }

    #[tokio::test]
    async fn a_store_opened_twice_keeps_its_indexes_and_its_data() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-store-reopen-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let config = StoreConfig::on_disk(&dir);
        let store = SurrealStore::open(config.clone()).await.unwrap();
        let id = store
            .save_fact(NewFact {
                content: "Kept across a restart".into(),
                entities: vec!["Maya".into()],
                source: None,
                embedding: None,
                valid_at: None,
                replaces: None,
            })
            .await
            .unwrap();
        store.db.query(MARK).await.unwrap().check().unwrap();
        drop(store);

        // The embedded engine lets go of its folder a moment after the handle drops.
        let store = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                match SurrealStore::open(config.clone()).await {
                    Ok(store) => return store,
                    Err(MemoryError::Unavailable(_)) => {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                    Err(error) => panic!("reopen: {error}"),
                }
            }
        })
        .await
        .expect("the store reopens");
        assert!(marked(&store).await, "reopening redefined an index");
        assert_eq!(
            store.memory_fact(&id).await.unwrap().content,
            "Kept across a restart"
        );
        // The untouched full-text index still answers.
        let mut query = RecallQuery::recent(5);
        query.text = Some("restart".into());
        assert_eq!(store.recall(query).await.unwrap().len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_search_helper_index_is_not_rebuilt_on_the_next_open() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let state = store
            .configure_memory_semantics(Some(search_helper()))
            .await
            .unwrap();
        let table = schema::semantic_table_name(state.generation);
        let recorded = || async {
            let value: Option<String> = store
                .db
                .query("SELECT VALUE semantic FROM ONLY meta:schema;")
                .await
                .unwrap()
                .take(0)
                .unwrap();
            value
        };
        let wanted = schema::fingerprint(&[&schema::semantic_definitions(state.generation, None)]);
        assert_eq!(recorded().await, Some(wanted.clone()));
        store
            .db
            .query(format!(
                "DEFINE INDEX OVERWRITE memory_vector_fact ON {table} FIELDS fact UNIQUE COMMENT 'kept';"
            ))
            .await
            .unwrap()
            .check()
            .unwrap();
        let kept = || async {
            let indexes: Option<surrealdb::types::Object> = store
                .db
                .query(format!("INFO FOR TABLE {table};"))
                .await
                .unwrap()
                .take("indexes")
                .unwrap();
            indexes
                .unwrap()
                .get("memory_vector_fact")
                .unwrap()
                .to_sql()
                .contains("kept")
        };
        store.apply_schema().await.unwrap();
        assert!(kept().await, "the search helper's index was redefined");
        store
            .db
            .query("UPDATE meta:schema SET semantic = 'an earlier build';")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.apply_schema().await.unwrap();
        assert!(!kept().await);
        assert_eq!(recorded().await, Some(wanted));
    }

    #[tokio::test]
    async fn a_language_index_is_defined_once_and_converges_when_its_definition_changes() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        store
            .language_index("episode_stems_french", "episode", "content", "french")
            .await
            .unwrap();
        // An index left by an earlier build with another analyzer, and no fingerprint.
        store
            .db
            .query("DEFINE INDEX OVERWRITE artifact_stems_french ON artifact FIELDS searchable FULLTEXT ANALYZER memory_text BM25;")
            .await
            .unwrap()
            .check()
            .unwrap();
        let definition = || async {
            let indexes: Option<surrealdb::types::Object> = store
                .db
                .query("INFO FOR TABLE artifact;")
                .await
                .unwrap()
                .take("indexes")
                .unwrap();
            indexes
                .unwrap()
                .get("artifact_stems_french")
                .unwrap()
                .to_sql()
        };
        assert!(definition().await.contains("memory_text"));
        store
            .language_index("artifact_stems_french", "artifact", "searchable", "french")
            .await
            .unwrap();
        assert!(definition().await.contains("words_french"));

        store
            .db
            .query("DEFINE INDEX OVERWRITE artifact_stems_french ON artifact FIELDS searchable FULLTEXT ANALYZER words_french BM25 COMMENT 'kept';")
            .await
            .unwrap()
            .check()
            .unwrap();
        store
            .language_index("artifact_stems_french", "artifact", "searchable", "french")
            .await
            .unwrap();
        assert!(
            definition().await.contains("kept"),
            "an unchanged index was redefined"
        );
    }

    #[tokio::test]
    async fn ids_that_differ_only_in_case_or_punctuation_keep_separate_records() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let long = "x".repeat(70);
        let ids = [
            "A-1".to_owned(),
            "a_1".to_owned(),
            format!("{long}1"),
            format!("{long}2"),
        ];
        for (at, id) in (1_i64..).zip(&ids) {
            let mut thread = ChatThread::new(id.clone(), Timestamp(at));
            thread.title = format!("title {id}");
            store.save_chat_thread(&thread).await.unwrap();
        }
        // Saving again finds the same record, not a third one.
        let mut again = ChatThread::new("a_1", Timestamp(2));
        again.title = "renamed".into();
        store.save_chat_thread(&again).await.unwrap();
        let listed = store.list_chat_threads(50).await.unwrap();
        assert_eq!(listed.len(), 4, "{listed:?}");
        let title = |id: &str| {
            listed
                .iter()
                .find(|thread| thread.id == id)
                .map(|thread| thread.title.clone())
        };
        assert_eq!(title("A-1").as_deref(), Some("title A-1"));
        assert_eq!(title("a_1").as_deref(), Some("renamed"));
        store.delete_chat_thread("a_1", Timestamp(9)).await.unwrap();
        let listed = store.list_chat_threads(50).await.unwrap();
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().any(|thread| thread.id == "A-1"));
    }

    #[tokio::test]
    async fn a_pinned_conversation_stays_listed_behind_many_newer_ones() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        for n in 0..60_i64 {
            let mut thread = ChatThread::new(format!("chat-{n}"), Timestamp(n + 1));
            thread.updated_at = Timestamp(n + 1);
            thread.pinned = n == 0;
            store.save_chat_thread(&thread).await.unwrap();
        }
        let listed = store.list_chat_threads(50).await.unwrap();
        assert_eq!(listed.len(), 50);
        assert!(listed.iter().any(|thread| thread.id == "chat-0"));
        assert_eq!(listed[0].id, "chat-59", "newest first");
        assert!(
            listed
                .windows(2)
                .all(|pair| pair[0].updated_at >= pair[1].updated_at)
        );
    }

    #[tokio::test]
    async fn version_eight_adds_identity_without_inventing_legacy_attribution() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let episode = store
            .record_episode(NewEpisode {
                session_id: "legacy".into(),
                kind: EpisodeKind::AgentMessage,
                content: "A legacy reply.".into(),
                occurred_at: Timestamp(1),
            })
            .await
            .unwrap();
        let fact = store
            .save_fact(NewFact {
                content: "A legacy detail.".into(),
                entities: vec![],
                source: Some(episode.clone()),
                embedding: None,
                valid_at: None,
                replaces: None,
            })
            .await
            .unwrap();
        store
            .db
            .query("UPDATE meta:schema SET version = 8;")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.apply_schema().await.unwrap();
        let record = store.review_memory_source(&episode).await.unwrap();
        assert_eq!(
            record.metadata.origin,
            sovra_core::MemorySourceOrigin::LegacyUnknown
        );
        assert_eq!(
            record.metadata.scope,
            sovra_core::MemorySourceScope::Unknown
        );
        assert!(record.metadata.attribution.is_none());
        assert!(record.metadata.admitted_at.is_none());
        assert_eq!(
            store.memory_fact(&fact).await.unwrap().source,
            Some(episode.clone())
        );
        let family: Option<RecordId> = store
            .db
            .query("SELECT VALUE source_family FROM ONLY $source;")
            .bind(("source", parse_id(&episode.0, "episode").unwrap()))
            .await
            .unwrap()
            .take(0)
            .unwrap();
        assert_eq!(family.unwrap().to_sql(), episode.0);
        store.apply_schema().await.unwrap();
        assert_eq!(store.review_memory_source(&episode).await.unwrap(), record);
    }

    #[tokio::test]
    async fn version_five_keeps_expiration_distinct_from_withdrawal_when_adding_aliases() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let id = store
            .save_fact(NewFact {
                content: "Known expiration".into(),
                entities: vec![],
                source: None,
                embedding: None,
                valid_at: Some(Timestamp(1)),
                replaces: None,
            })
            .await
            .unwrap();
        store.invalidate_fact(&id, Timestamp(2)).await.unwrap();
        store
            .db
            .query("UPDATE meta:schema SET version = 5;")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.apply_schema().await.unwrap();
        let fact = store.memory_fact(&id).await.unwrap();
        assert_eq!(fact.stopped_at, None);
        assert_eq!(fact.expired_at, Some(Timestamp(2)));
        let version: Option<i64> = store
            .db
            .query("SELECT VALUE version FROM ONLY meta:schema;")
            .await
            .unwrap()
            .take(0)
            .unwrap();
        assert_eq!(version, Some(schema::SCHEMA_VERSION));
    }

    #[tokio::test]
    async fn version_four_migrates_old_stops_without_suppressing_correction_history() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let old = store
            .save_fact(NewFact {
                content: "Old preference".into(),
                entities: vec![],
                source: None,
                embedding: None,
                valid_at: Some(Timestamp(1)),
                replaces: None,
            })
            .await
            .unwrap();
        let new = store
            .save_fact(NewFact {
                content: "New preference".into(),
                entities: vec![],
                source: None,
                embedding: None,
                valid_at: Some(Timestamp(2)),
                replaces: Some(old.clone()),
            })
            .await
            .unwrap();
        store.invalidate_fact(&new, Timestamp(3)).await.unwrap();
        store
            .db
            .query("UPDATE meta:schema SET version = 4;")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.apply_schema().await.unwrap();
        assert_eq!(
            store.memory_fact(&new).await.unwrap().stopped_at,
            Some(Timestamp(3))
        );
        assert_eq!(store.memory_fact(&old).await.unwrap().stopped_at, None);
        let mut query = RecallQuery::recent(10);
        query.include_expired = true;
        assert_eq!(
            store
                .recall(query)
                .await
                .unwrap()
                .iter()
                .map(|hit| hit.fact.id.clone())
                .collect::<Vec<_>>(),
            vec![old]
        );
        store.apply_schema().await.unwrap();
        assert_eq!(
            store.memory_fact(&new).await.unwrap().stopped_at,
            Some(Timestamp(3))
        );
    }

    #[tokio::test]
    async fn version_three_adds_semantic_memory_without_consent_or_policy_changes() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let id = store
            .save_fact(NewFact {
                content: "Existing saved detail".into(),
                entities: vec![],
                embedding: None,
                source: None,
                valid_at: None,
                replaces: None,
            })
            .await
            .unwrap();
        store.set_memory_enabled(false).await.unwrap();
        let policy = store.memory_policy().await.unwrap();
        store
            .db
            .query("UPDATE meta:schema SET version = 3; DELETE meta:memory_semantic;")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.apply_schema().await.unwrap();
        assert_eq!(store.memory_policy().await.unwrap(), policy);
        assert_eq!(
            store.memory_semantics().await.unwrap(),
            sovra_core::MemorySemanticState::default()
        );
        assert_eq!(
            store.memory_fact(&id).await.unwrap().content,
            "Existing saved detail"
        );
        store.apply_schema().await.unwrap();
        assert_eq!(
            store.memory_semantics().await.unwrap(),
            sovra_core::MemorySemanticState::default()
        );
    }

    #[tokio::test]
    async fn version_two_adds_ingestion_without_changing_existing_evidence() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let source = store
            .record_episode(NewEpisode {
                session_id: "legacy".into(),
                kind: EpisodeKind::UserMessage,
                content: "Original evidence".into(),
                occurred_at: Timestamp(1),
            })
            .await
            .unwrap();
        store.db.query("UPDATE meta:schema SET version = 2; DELETE meta:remembering; REMOVE TABLE memory_job;")
            .await.unwrap().check().unwrap();
        store.apply_schema().await.unwrap();
        assert_eq!(
            store.episode(&source).await.unwrap().content,
            "Original evidence"
        );
        assert!(store.memory_policy().await.unwrap().enabled);
        assert!(store.claim_memory(Timestamp(2)).await.unwrap().is_none());
        store.set_memory_enabled(false).await.unwrap();
        store.apply_schema().await.unwrap();
        assert!(!store.memory_policy().await.unwrap().enabled);
    }

    #[tokio::test]
    async fn failed_write_rolls_back_entities_edges_and_embedding_pin() {
        let mut config = StoreConfig::in_memory();
        config.embedding_dimension = 4;
        let store = SurrealStore::open(config).await.unwrap();
        let result = store
            .save_fact(NewFact {
                content: "must be rolled back".into(),
                entities: vec!["Maya".into()],
                embedding: Some(Embedding {
                    model: "first-model".into(),
                    vector: vec![1.0; 4],
                }),
                source: Some(EpisodeId("episode:missing".into())),
                valid_at: None,
                replaces: None,
            })
            .await;
        assert!(result.is_err());
        for table in ["fact", "entity", "mentions", "derived_from", "supersedes"] {
            let count: Option<i64> = store
                .db
                .query(format!("SELECT count() AS count FROM {table} GROUP ALL;"))
                .await
                .unwrap()
                .check()
                .unwrap()
                .take("count")
                .unwrap();
            assert_eq!(count.unwrap_or(0), 0, "partial rows in {table}");
        }
        assert!(
            store
                .embedding_index()
                .await
                .unwrap()
                .unwrap()
                .model
                .is_none()
        );
    }

    #[tokio::test]
    async fn migration_rejects_mixed_legacy_models_without_changing_schema() {
        let mut config = StoreConfig::in_memory();
        config.embedding_dimension = 4;
        let store = SurrealStore::open(config).await.unwrap();
        store.db.query(
            "UPDATE meta:schema SET version = 1; DELETE meta:embedding;
             CREATE fact:a SET content = 'one', embedding = [1,0,0,0], embed_model = 'a', created_at = 1;
             CREATE fact:b SET content = 'two', embedding = [0,1,0,0], embed_model = 'b', created_at = 2;"
        ).await.unwrap().check().unwrap();
        assert!(matches!(
            store.apply_schema().await,
            Err(MemoryError::InvalidInput(_))
        ));
        let version: Option<i64> = store
            .db
            .query("SELECT VALUE version FROM ONLY meta:schema;")
            .await
            .unwrap()
            .check()
            .unwrap()
            .take(0)
            .unwrap();
        assert_eq!(version, Some(1));
        assert_eq!(
            store.recall(RecallQuery::recent(10)).await.unwrap().len(),
            2
        );
    }

    #[tokio::test]
    async fn entity_edges_preserve_distinct_names_and_legacy_links() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        store
            .db
            .query("CREATE entity:maya SET name = 'Maya';")
            .await
            .unwrap()
            .check()
            .unwrap();
        let mut expected = vec!["A-B", "A B", "Māya", "李", "王", "Maya"];
        for name in &expected {
            store
                .save_fact(NewFact {
                    content: format!("about {name}"),
                    entities: vec![(*name).into()],
                    source: None,
                    embedding: None,
                    valid_at: None,
                    replaces: None,
                })
                .await
                .unwrap();
        }
        let rows: Vec<Vec<String>> = store
            .db
            .query("SELECT VALUE ->mentions->entity.name FROM fact;")
            .await
            .unwrap()
            .check()
            .unwrap()
            .take(0)
            .unwrap();
        let mut actual: Vec<String> = rows.into_iter().flatten().collect();
        actual.sort();
        expected.sort_unstable();
        assert_eq!(actual, expected);
        let names: Vec<String> = store
            .db
            .query("SELECT VALUE name FROM entity;")
            .await
            .unwrap()
            .check()
            .unwrap()
            .take(0)
            .unwrap();
        assert_eq!(
            names.len(),
            expected.len(),
            "legacy names must be reused, not duplicated"
        );
    }

    #[tokio::test]
    async fn schema_reapplication_rejects_incompatible_indexes_and_newer_versions() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let mut changed = store.clone();
        changed.config.embedding_dimension = 4;
        assert!(
            changed.apply_schema().await.is_err(),
            "never rebuild an existing index at another dimension"
        );
        store
            .db
            .query("UPDATE meta:schema SET version = 999;")
            .await
            .unwrap()
            .check()
            .unwrap();
        assert!(
            store.apply_schema().await.is_err(),
            "never downgrade a newer schema"
        );
        let version: Option<i64> = store
            .db
            .query("SELECT VALUE version FROM ONLY meta:schema;")
            .await
            .unwrap()
            .take(0)
            .unwrap();
        assert_eq!(version, Some(999));
    }

    #[tokio::test]
    async fn legacy_index_adopts_its_existing_model_without_rewriting_facts() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        store
            .db
            .query("UPDATE meta:schema SET version = 1; DELETE meta:embedding;")
            .await
            .unwrap()
            .check()
            .unwrap();
        store.db.query("CREATE fact:legacy SET content = 'legacy', embedding = $vector, embed_model = 'old-model', created_at = 1;")
            .bind(("vector", vec![1.0_f32; 768])).await.unwrap().check().unwrap();
        store.apply_schema().await.unwrap();
        let model: Option<String> = store
            .db
            .query("SELECT VALUE model FROM ONLY meta:embedding;")
            .await
            .unwrap()
            .take(0)
            .unwrap();
        assert_eq!(model.as_deref(), Some("old-model"));
        assert_eq!(
            store.recall(RecallQuery::recent(1)).await.unwrap()[0]
                .fact
                .content,
            "legacy"
        );
    }

    #[test]
    fn entity_keys_are_deterministic_and_safe() {
        assert_eq!(entity_key("Shaun Barney"), "shaun_barney");
        assert_eq!(entity_key("Shaun Barney"), entity_key("Shaun Barney"));
        assert_eq!(entity_key("??"), "__");
        assert_eq!(entity_key(""), "_");
    }

    #[test]
    fn episode_kinds_round_trip() {
        for kind in [
            EpisodeKind::UserMessage,
            EpisodeKind::AgentMessage,
            EpisodeKind::ToolCall,
            EpisodeKind::ToolResult,
            EpisodeKind::Note,
        ] {
            assert_eq!(kind_from_str(kind_to_str(kind)).unwrap(), kind);
        }
    }

    #[test]
    fn addresses_map_to_engine_schemes() {
        assert_eq!(StoreConfig::in_memory().address(), "mem://");
        // The folder, then the setting that makes every commit wait for the disk.
        assert_eq!(
            StoreConfig::on_disk("/tmp/db").address(),
            "surrealkv:///tmp/db?sync=every"
        );
        let remote = StoreConfig::new(StoreLocation::Remote {
            url: "ws://localhost:8000".into(),
        });
        assert_eq!(remote.address(), "ws://localhost:8000");
    }
}
#[cfg(test)]
mod crash_durability_tests;
#[cfg(test)]
mod traversal_tests;
#[cfg(test)]
mod workflow_encryption_tests;
#[cfg(test)]
mod workflow_history_tests;
#[cfg(test)]
mod workflow_list_tests;
#[cfg(test)]
mod workflows_tests;
