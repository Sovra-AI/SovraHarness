//! Isolated vector indexes per consent generation; facts and older indexes stay intact.

use sovra_core::{
    FactId, MEMORY_EMBEDDING_BATCH, MEMORY_SEMANTIC_CANDIDATES, MemoryEmbeddingInput, MemoryError,
    MemoryPolicy, MemorySearch, MemorySearchHelper, MemorySemanticHit, MemorySemanticSetting,
    MemorySemanticState, MemoryStore as _, MemoryVector, Timestamp,
    file_index::semantic::{EmbeddingVector, MAX_EMBEDDING_TEXT_BYTES},
    models::{ModelDestination, ProviderKind},
    validate_memory_vectors,
};
use surrealdb::types::{RecordId, SurrealValue, ToSql};

use super::{
    SurrealStore, backend, changes, parse_id,
    schema::{self, semantic_table_name as table},
};

fn destination(target: &ModelDestination) -> Result<String, MemoryError> {
    let json = serde_json::to_string(target)
        .map_err(|error| MemoryError::InvalidInput(error.to_string()))?;
    if json.len() > 8192
        || target.key.model_id.trim().is_empty()
        || target.key.connection_id.trim().is_empty()
        || target.base_url.trim().is_empty()
        || !matches!(
            target.provider,
            ProviderKind::Ollama | ProviderKind::OpenAiCompatible | ProviderKind::OpenRouter
        )
    {
        return Err(MemoryError::InvalidInput(
            "Choose a supported search helper in Models.".into(),
        ));
    }
    Ok(json)
}

/// The key a built-in helper is recorded under. A service destination has no such
/// field, so the two kinds cannot be mistaken for each other.
const BUILT_IN_KEY: &str = "built_in";

/// The recorded form of a search helper. A service keeps the destination JSON older
/// versions wrote, so an existing choice still reads back as the same choice.
fn helper_json(target: &MemorySearchHelper) -> Result<String, MemoryError> {
    target.validate()?;
    match target {
        MemorySearchHelper::BuiltIn { model } => {
            Ok(serde_json::json!({ BUILT_IN_KEY: model }).to_string())
        }
        MemorySearchHelper::Service(target) => destination(target),
    }
}

fn helper_from_json(json: &str) -> Result<MemorySearchHelper, MemoryError> {
    let invalid = |error: &dyn std::fmt::Display| {
        MemoryError::Backend(format!("Invalid semantic memory destination: {error}"))
    };
    let value: serde_json::Value = serde_json::from_str(json).map_err(|error| invalid(&error))?;
    if let Some(model) = value.get(BUILT_IN_KEY) {
        let helper = MemorySearchHelper::BuiltIn {
            model: model
                .as_str()
                .ok_or_else(|| invalid(&"the built-in helper has no name"))?
                .to_owned(),
        };
        helper.validate().map_err(|error| invalid(&error))?;
        return Ok(helper);
    }
    serde_json::from_value(value)
        .map(MemorySearchHelper::Service)
        .map_err(|error| invalid(&error))
}

impl SurrealStore {
    pub(super) async fn semantic_state(&self) -> Result<MemorySemanticState, MemoryError> {
        let row: Option<StateRow> = self
            .query(
                "SELECT generation, target_json, dimension FROM ONLY meta:memory_semantic;",
                surrealdb::types::Object::default(),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        let row =
            row.ok_or_else(|| MemoryError::Backend("Missing semantic memory metadata.".into()))?;
        let target = row
            .target_json
            .as_deref()
            .map(helper_from_json)
            .transpose()?;
        Ok(MemorySemanticState {
            generation: row.generation,
            setting: target.map(|target| MemorySemanticSetting {
                generation: row.generation,
                target,
                dimension: row.dimension,
            }),
        })
    }

    pub(super) async fn configure_semantics(
        &self,
        target: Option<MemorySearchHelper>,
    ) -> Result<MemorySemanticState, MemoryError> {
        let json = target.as_ref().map(helper_json).transpose()?;
        let previous = self.semantic_state().await?;
        let generation = previous
            .generation
            .checked_add(1)
            .filter(|value| *value <= i64::MAX.unsigned_abs())
            .ok_or_else(|| {
                MemoryError::InvalidInput("Semantic memory generation exhausted.".into())
            })?;
        let mut schema = target
            .as_ref()
            .map_or_else(String::new, |_| schema::semantic_table(generation));
        if target.is_some() && self.encrypted.is_some() {
            // With the table itself, so that no row of it changes unnoted.
            schema.push_str(&changes::marking(&table(generation)));
        }
        // Recorded so the next open sees these definitions as applied and leaves them be.
        let recorded = target
            .as_ref()
            .map(|_| schema::fingerprint(&[&schema::semantic_definitions(generation, None)]));
        self.query(&format!("BEGIN TRANSACTION;
            IF (SELECT VALUE generation FROM ONLY meta:memory_semantic) != $previous {{ THROW 'semantic memory selection changed'; }};
            UPDATE meta:memory_semantic SET generation = $generation, target_json = $target, dimension = NONE, revision += 1;
            {schema}
            UPSERT meta:schema SET semantic = $semantic;
            COMMIT TRANSACTION;"), ("previous", previous.generation, "generation", generation, "target", json, "semantic", recorded)).await?;
        // Drop the previous generation's vector table so old HNSW indexes do not
        // leak RAM/disk across helper switches. Done after commit so a rolled-back
        // selection change leaves the active table intact.
        if previous.setting.is_some() {
            let old_table = table(previous.generation);
            if let Err(error) = self
                .query(
                    &format!("REMOVE TABLE IF EXISTS {old_table};"),
                    surrealdb::types::Object::default(),
                )
                .await
            {
                tracing::warn!(%error, old_table, "failed to remove previous semantic vector table");
            }
        }
        Ok(MemorySemanticState {
            generation,
            setting: target.map(|target| MemorySemanticSetting {
                generation,
                target,
                dimension: None,
            }),
        })
    }

    async fn active_semantics(
        &self,
        setting: &MemorySemanticSetting,
    ) -> Result<MemorySemanticSetting, MemoryError> {
        self.semantic_state()
            .await?
            .setting
            .filter(|current| {
                current.generation == setting.generation && current.target == setting.target
            })
            .ok_or_else(|| MemoryError::InvalidInput("Semantic memory selection changed.".into()))
    }

    pub(super) async fn embedding_inputs(
        &self,
        setting: &MemorySemanticSetting,
        ids: &[FactId],
    ) -> Result<Vec<MemoryEmbeddingInput>, MemoryError> {
        self.active_semantics(setting).await?;
        let policy = self.memory_policy().await?;
        if !policy.enabled || ids.len() > MEMORY_EMBEDDING_BATCH {
            return Err(MemoryError::InvalidInput(
                "Remembering is paused or the embedding page is too large.".into(),
            ));
        }
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = ids
            .iter()
            .map(|id| parse_id(&id.0, "fact"))
            .collect::<Result<_, _>>()?;
        let indexed: Vec<RecordId> = self
            .query(
                &format!(
                    "SELECT VALUE fact FROM {} WHERE fact IN $ids;",
                    table(setting.generation)
                ),
                ("ids", ids.clone()),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        let pending: Vec<_> = ids.into_iter().filter(|id| !indexed.contains(id)).collect();
        if pending.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<InputRow> = self.query(
            "SELECT id, content FROM $ids WHERE stopped_at IS NONE AND (->derived_from->episode.kind)[0] IN ['user_message', 'note'];",
            ("ids", pending),
        ).await?.take(0).map_err(|error| backend(&error))?;
        self.active_semantics(setting).await?;
        if self.memory_policy().await? != policy {
            return Err(MemoryError::InvalidInput(
                "Remembering permission changed.".into(),
            ));
        }
        Ok(rows
            .into_iter()
            .filter(|row| {
                !row.content.trim().is_empty() && row.content.len() <= MAX_EMBEDDING_TEXT_BYTES
            })
            .map(|row| MemoryEmbeddingInput {
                fact_id: FactId(row.id.to_sql()),
                text: row.content,
            })
            .collect())
    }

    /// Looks over the next stretch of saved details and returns the first few that
    /// have no vector yet. Reading a stretch at a time means an index that is up
    /// to date is checked in a handful of reads, not one read per eight details.
    pub(super) async fn embedding_backlog(
        &self,
        setting: &MemorySemanticSetting,
        after: Option<sovra_core::MemoryCursor>,
    ) -> Result<(Vec<MemoryEmbeddingInput>, Option<sovra_core::MemoryCursor>), MemoryError> {
        self.active_semantics(setting).await?;
        let before_id = after
            .as_ref()
            .map(|cursor| parse_id(&cursor.id.0, "fact"))
            .transpose()?;
        let before_time = after.as_ref().map(|cursor| cursor.created_at.millis());
        // The same details `embedding_inputs` accepts, in the order the review
        // list pages them, so a place to continue means the same in both.
        let rows: Vec<BacklogRow> = self
            .query(
                "SELECT id, created_at FROM fact WHERE stopped_at IS NONE \
                 AND (->derived_from->episode.kind)[0] IN ['user_message', 'note'] \
                 AND ($before_time = NONE OR created_at < $before_time \
                     OR (created_at = $before_time AND id < $before_id)) \
                 ORDER BY created_at DESC, id DESC LIMIT $limit;",
                (
                    "before_time",
                    before_time,
                    "before_id",
                    before_id,
                    "limit",
                    BACKLOG_STRETCH,
                ),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        if rows.is_empty() {
            return Ok((Vec::new(), None));
        }
        let indexed: Vec<RecordId> = self
            .query(
                &format!(
                    "SELECT VALUE fact FROM {} WHERE fact IN $ids;",
                    table(setting.generation)
                ),
                (
                    "ids",
                    rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
                ),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        let indexed: std::collections::HashSet<String> =
            indexed.iter().map(ToSql::to_sql).collect();
        let mut wanted = Vec::new();
        let mut reached = rows.len() - 1;
        for (position, row) in rows.iter().enumerate() {
            if indexed.contains(&row.id.to_sql()) {
                continue;
            }
            wanted.push(FactId(row.id.to_sql()));
            if wanted.len() == MEMORY_EMBEDDING_BATCH {
                reached = position;
                break;
            }
        }
        // A short stretch read to its end is the end of the saved details.
        let next = (reached + 1 < rows.len() || rows.len() == BACKLOG_STRETCH).then(|| {
            sovra_core::MemoryCursor {
                created_at: Timestamp(rows[reached].created_at),
                id: FactId(rows[reached].id.to_sql()),
            }
        });
        let inputs = if wanted.is_empty() {
            Vec::new()
        } else {
            self.embedding_inputs(setting, &wanted).await?
        };
        Ok((inputs, next))
    }

    pub(super) async fn save_vectors(
        &self,
        setting: &MemorySemanticSetting,
        policy: MemoryPolicy,
        vectors: Vec<MemoryVector>,
    ) -> Result<(), MemoryError> {
        let dimension = validate_memory_vectors(&vectors)?;
        let current = self.active_semantics(setting).await?;
        if !policy.enabled || current.dimension.is_some_and(|known| known != dimension) {
            return Err(MemoryError::InvalidInput(
                "Remembering is paused or the search helper changed vector dimensions.".into(),
            ));
        }
        let table = table(setting.generation);
        let (index, recorded) = if current.dimension.is_none() {
            // Recorded so the next open does not rebuild the index it finds here.
            (
                format!(
                    "{}\nUPSERT meta:schema SET semantic = $semantic;",
                    schema::semantic_index(setting.generation, dimension)
                ),
                Some(schema::fingerprint(&[&schema::semantic_definitions(
                    setting.generation,
                    Some(dimension),
                )])),
            )
        } else {
            (String::new(), None)
        };
        let rows: Vec<_> = vectors
            .into_iter()
            .map(|item| {
                Ok(VectorRow {
                    id: RecordId::new(table.clone(), item.fact_id.0.clone()),
                    fact: parse_id(&item.fact_id.0, "fact")?,
                    vector: item.vector.values().to_vec(),
                })
            })
            .collect::<Result<_, MemoryError>>()?;
        self.query(&format!("BEGIN TRANSACTION;
            LET $selection = (SELECT * FROM ONLY meta:memory_semantic);
            LET $policy = (SELECT * FROM ONLY meta:remembering);
            IF $selection.generation != $generation OR $selection.target_json != $target OR !$policy.enabled OR $policy.generation != $policy_generation {{ THROW 'semantic memory permission changed'; }};
            IF $selection.dimension != NONE AND $selection.dimension != $dimension {{ THROW 'semantic memory dimensions changed'; }};
            UPDATE meta:memory_semantic SET dimension = $dimension, revision += 1;
            UPDATE meta:remembering SET revision += 1;
            {index}
            FOR $row IN $rows {{
                LET $fact = (SELECT * FROM ONLY $row.fact);
                IF $fact = NONE OR $fact.stopped_at != NONE {{ THROW 'memory was withdrawn or missing'; }};
                IF (SELECT VALUE (->derived_from->episode.kind)[0] FROM ONLY $row.fact) NOT IN ['user_message', 'note'] {{ THROW 'memory has no user evidence'; }};
                LET $existing = (SELECT VALUE vector FROM ONLY $row.id);
                IF $existing != NONE AND $existing != $row.vector {{ THROW 'memory vector already recorded'; }};
                UPSERT $row.id CONTENT {{ fact: $row.fact, vector: $row.vector }};
            }};
            COMMIT TRANSACTION;"), VectorBindings {
                generation: setting.generation, target: helper_json(&setting.target)?, policy_generation: policy.generation, dimension, rows, semantic: recorded,
            }).await?;
        Ok(())
    }

    pub(super) async fn nearest_memories(
        &self,
        setting: &MemorySemanticSetting,
        vector: &EmbeddingVector,
        search: MemorySearch,
        now: Timestamp,
    ) -> Result<Vec<MemorySemanticHit>, MemoryError> {
        search.validate()?;
        let current = self.active_semantics(setting).await?;
        let policy = self.memory_policy().await?;
        if !policy.enabled {
            return Ok(Vec::new());
        }
        let Some(dimension) = current.dimension else {
            return Ok(Vec::new());
        };
        if vector.values().len() != dimension {
            return Err(MemoryError::InvalidInput(
                "The search helper changed vector dimensions.".into(),
            ));
        }
        let historical = search.valid_at.is_some() || search.known_at.is_some();
        let rows: Vec<HitRow> = self.query(&format!("SELECT fact, vector::distance::knn() AS distance FROM {} WHERE vector <|96,120|> $vector
            AND fact.stopped_at IS NONE
            AND ($historical OR (fact.invalid_at IS NONE AND fact.expired_at IS NONE))
            AND (fact.valid_at IS NONE OR fact.valid_at <= $valid)
            AND (fact.invalid_at IS NONE OR fact.invalid_at > $valid OR ($has_known AND fact.expired_at > $known))
            AND fact.created_at <= $known
            AND (!$has_known OR fact.expired_at IS NONE OR fact.expired_at > $known)
            AND ($entity = NONE OR $entity IN fact.entities)
            ORDER BY distance ASC LIMIT 96;", table(setting.generation)), SearchBindings {
                vector: vector.values().to_vec(), historical,
                valid: search.valid_at.or(search.known_at).unwrap_or(now).millis(),
                known: search.known_at.unwrap_or(now).millis(), has_known: search.known_at.is_some(), entity: search.entity.clone(),
            }).await?.take(0).map_err(|error| backend(&error))?;
        let mut rows = rows;
        // Post-filter starvation defense: sparse entity filters can fall below
        // useful recall when HNSW top-K is dominated by other entities. Fall back
        // to exact cosine scoring over that entity's active vectors.
        if let Some(entity_name) = search.entity.as_ref()
            && rows.len() < MEMORY_SEMANTIC_CANDIDATES / 2
        {
            let entity_vectors: Vec<StoredVectorRow> = self
                .query(
                    &format!(
                        "SELECT fact, vector FROM {} WHERE fact.stopped_at IS NONE \
                         AND ($historical OR (fact.invalid_at IS NONE AND fact.expired_at IS NONE)) \
                         AND (fact.valid_at IS NONE OR fact.valid_at <= $valid) \
                         AND (fact.invalid_at IS NONE OR fact.invalid_at > $valid OR ($has_known AND fact.expired_at > $known)) \
                         AND fact.created_at <= $known \
                         AND (!$has_known OR fact.expired_at IS NONE OR fact.expired_at > $known) \
                         AND $entity IN fact.entities LIMIT 256;",
                        table(setting.generation)
                    ),
                    SearchBindings {
                        vector: Vec::new(),
                        historical,
                        valid: search.valid_at.or(search.known_at).unwrap_or(now).millis(),
                        known: search.known_at.unwrap_or(now).millis(),
                        has_known: search.known_at.is_some(),
                        entity: Some(entity_name.clone()),
                    },
                )
                .await?
                .take(0)
                .map_err(|error| backend(&error))?;
            let q = vector.values();
            let mut seen: std::collections::HashSet<String> =
                rows.iter().map(|r| r.fact.to_sql()).collect();
            for item in entity_vectors {
                if seen.insert(item.fact.to_sql()) {
                    let sim = cosine_similarity(q, &item.vector);
                    if sim.is_finite() {
                        rows.push(HitRow {
                            fact: item.fact,
                            distance: 1.0 - sim,
                        });
                    }
                }
            }
            rows.sort_by(|a, b| {
                a.distance
                    .partial_cmp(&b.distance)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        // Nearest first, so the first finite row is the best match for this question.
        let best = rows
            .iter()
            .map(|row| 1. - row.distance)
            .find(|similarity| similarity.is_finite())
            .unwrap_or(f64::NEG_INFINITY);
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|row| setting.target.admits(1. - row.distance, best))
            .take(MEMORY_SEMANTIC_CANDIDATES)
            .collect();
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let facts = self
            .fact_leg(
                &format!("SELECT {} FROM $ids;", super::facts::FIELDS),
                (
                    "ids",
                    rows.iter().map(|row| row.fact.clone()).collect::<Vec<_>>(),
                ),
            )
            .await?;
        let mut hits = Vec::new();
        for row in rows {
            if let Some(fact) = facts
                .iter()
                .find(|fact| fact.id.0 == row.fact.to_sql())
                .filter(|fact| search.accepts(fact, now))
            {
                hits.push(MemorySemanticHit {
                    fact: search.as_known(fact.clone()),
                    similarity: (1. - row.distance).clamp(-1., 1.),
                });
            }
        }
        self.active_semantics(setting).await?;
        if self.memory_policy().await? != policy {
            return Ok(Vec::new());
        }
        Ok(hits)
    }

    /// Removes derived vector-index rows for explicitly withdrawn (stopped,
    /// removed, or source-revoked) facts from the active semantic generation
    /// table so HNSW space and top-K slots stay clean. Superseded/invalidated
    /// facts keep their vectors so historical `valid_at`/`known_at` recall works.
    /// Facts themselves are never deleted.
    pub(super) async fn delete_fact_vectors(
        &self,
        fact_ids: &[RecordId],
    ) -> Result<(), MemoryError> {
        if fact_ids.is_empty() {
            return Ok(());
        }
        let Some(setting) = self.semantic_state().await?.setting else {
            return Ok(());
        };
        if setting.dimension.is_none() {
            return Ok(());
        }
        let tbl = table(setting.generation);
        self.query(
            &format!("DELETE FROM {tbl} WHERE fact IN $ids;"),
            ("ids", fact_ids.to_vec()),
        )
        .await?;
        Ok(())
    }
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return f64::NAN;
    }
    let mut dot = 0.0_f64;
    let mut na = 0.0_f64;
    let mut nb = 0.0_f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = f64::from(x);
        let yf = f64::from(y);
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    if na == 0.0 || nb == 0.0 {
        return f64::NAN;
    }
    dot / (na.sqrt() * nb.sqrt())
}

#[derive(Debug, SurrealValue)]
struct StoredVectorRow {
    fact: RecordId,
    vector: Vec<f32>,
}

#[derive(Debug, SurrealValue)]
struct StateRow {
    generation: u64,
    target_json: Option<String>,
    dimension: Option<usize>,
}
/// How many saved details one look for missing vectors reads.
const BACKLOG_STRETCH: usize = 256;

#[derive(Debug, SurrealValue)]
struct BacklogRow {
    id: RecordId,
    created_at: i64,
}
#[derive(Debug, SurrealValue)]
struct InputRow {
    id: RecordId,
    content: String,
}
#[derive(Debug, SurrealValue)]
struct VectorRow {
    id: RecordId,
    fact: RecordId,
    vector: Vec<f32>,
}
#[derive(Debug, SurrealValue)]
struct VectorBindings {
    generation: u64,
    target: String,
    policy_generation: u64,
    dimension: usize,
    rows: Vec<VectorRow>,
    semantic: Option<String>,
}
#[derive(Debug, SurrealValue)]
struct HitRow {
    fact: RecordId,
    distance: f64,
}
#[derive(Debug, SurrealValue)]
struct SearchBindings {
    vector: Vec<f32>,
    historical: bool,
    valid: i64,
    known: i64,
    has_known: bool,
    entity: Option<String>,
}
