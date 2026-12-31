//! Versioned, idempotent schema. Checked on every open, applied when it changed.
//!
//! Every statement uses `OVERWRITE` so re-applying converges on the current definition
//! (`IF NOT EXISTS` silently keeps a stale definition — never use it here). In the pinned
//! engine an `OVERWRITE` of an existing index retires it and rebuilds it over every stored
//! row, so the statements run only when their text differs from the fingerprint saved
//! beside the schema version ([`fingerprint`]). Tables are
//! SCHEMALESS because memory records evolve as we iterate; constraints we rely on
//! (uniqueness, indexes) are explicit. Data-shape changes bump `SCHEMA_VERSION` and get a
//! migration arm in [`super::SurrealStore::open`].

/// Bump when stored data (not just indexes) needs migrating.
pub(crate) const SCHEMA_VERSION: i64 = 16;

/// Statements that don't depend on configuration.
pub(crate) const STATIC_SCHEMA: &str = "
DEFINE TABLE OVERWRITE memory_job SCHEMALESS;
DEFINE INDEX OVERWRITE memory_job_due ON memory_job FIELDS state, retry_at;
DEFINE INDEX OVERWRITE memory_job_episode ON memory_job FIELDS episode;
DEFINE INDEX OVERWRITE memory_job_conversation ON memory_job FIELDS session_id, state, created_at;
DEFINE INDEX OVERWRITE memory_job_lease ON memory_job FIELDS state, lease_until;
DEFINE INDEX OVERWRITE memory_job_created ON memory_job FIELDS created_at;

DEFINE TABLE OVERWRITE episode SCHEMALESS;
DEFINE INDEX OVERWRITE episode_session ON episode FIELDS session_id, occurred_at;
DEFINE INDEX OVERWRITE episode_occurred ON episode FIELDS occurred_at;
DEFINE INDEX OVERWRITE episode_source_family ON episode FIELDS source_family, source_version;

DEFINE TABLE OVERWRITE chat_thread SCHEMALESS;
DEFINE INDEX OVERWRITE chat_thread_session ON chat_thread FIELDS session_id UNIQUE;
DEFINE INDEX OVERWRITE chat_thread_updated ON chat_thread FIELDS updated_at;

DEFINE TABLE OVERWRITE team SCHEMALESS;

DEFINE TABLE OVERWRITE artifact SCHEMALESS;
DEFINE TABLE OVERWRITE decision SCHEMALESS;
DEFINE INDEX OVERWRITE decision_id ON decision FIELDS decision_id UNIQUE;
DEFINE TABLE OVERWRITE company_record SCHEMALESS;
DEFINE INDEX OVERWRITE company_record_key ON company_record FIELDS record_key UNIQUE;
DEFINE INDEX OVERWRITE company_record_kind ON company_record FIELDS kind, sort;
DEFINE INDEX OVERWRITE artifact_updated ON artifact FIELDS updated_at;

DEFINE TABLE OVERWRITE fact SCHEMALESS;
DEFINE INDEX OVERWRITE fact_created ON fact FIELDS created_at;
DEFINE INDEX OVERWRITE fact_content ON fact FIELDS content;

DEFINE TABLE OVERWRITE memory_alias SCHEMALESS;
DEFINE INDEX OVERWRITE memory_alias_content ON memory_alias FIELDS content;

DEFINE TABLE OVERWRITE entity SCHEMALESS;
DEFINE INDEX OVERWRITE entity_name ON entity FIELDS name UNIQUE;
DEFINE INDEX OVERWRITE entity_name_lower ON entity FIELDS name_lower;

DEFINE TABLE OVERWRITE mentions TYPE RELATION IN fact OUT entity;
DEFINE TABLE OVERWRITE derived_from TYPE RELATION IN fact OUT episode;
DEFINE TABLE OVERWRITE supersedes TYPE RELATION IN fact OUT fact;
DEFINE TABLE OVERWRITE repeats TYPE RELATION IN fact OUT fact;
DEFINE TABLE OVERWRITE produced TYPE RELATION IN memory_job OUT fact;

DEFINE ANALYZER OVERWRITE memory_text TOKENIZERS blank,class FILTERS lowercase,snowball(english);
DEFINE INDEX OVERWRITE fact_text ON fact FIELDS content FULLTEXT ANALYZER memory_text BM25;
DEFINE INDEX OVERWRITE episode_text ON episode FIELDS content FULLTEXT ANALYZER memory_text BM25;
DEFINE INDEX OVERWRITE artifact_text ON artifact FIELDS searchable FULLTEXT ANALYZER memory_text BM25;
";

/// Identifies one exact set of definitions. Saved after they are applied, so an open
/// that finds the same value skips them and an open that finds another re-applies them.
pub(crate) fn fingerprint(definitions: &[&str]) -> String {
    use sha2::{Digest as _, Sha256};
    use std::fmt::Write as _;

    let mut hash = Sha256::new();
    for part in definitions {
        hash.update(part.len().to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize()
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// The definitions every store carries. The dead 768d `fact_embedding` HNSW index
/// was removed in schema v16 in favor of per-generation `memory_vectors_{gen}` tables.
pub(crate) fn static_fingerprint() -> String {
    fingerprint(&[STATIC_SCHEMA])
}

/// The search helper's table and index for one selection. `None` for the dimension
/// means the vector index does not exist yet.
pub(crate) fn semantic_definitions(generation: u64, dimension: Option<usize>) -> String {
    let mut statements = semantic_table(generation);
    if let Some(dimension) = dimension {
        statements.push_str(&semantic_index(generation, dimension));
    }
    statements
}

/// A word-stem index for one language other than English, with the analyzer it needs.
pub(crate) fn language_index(index: &str, table: &str, field: &str, lang: &str) -> String {
    format!(
        "DEFINE ANALYZER OVERWRITE words_{lang} TOKENIZERS blank,class FILTERS lowercase,snowball({lang}); \
         DEFINE INDEX OVERWRITE {index} ON {table} FIELDS {field} FULLTEXT ANALYZER words_{lang} BM25;"
    )
}

pub(crate) fn semantic_table_name(generation: u64) -> String {
    format!("memory_vectors_{generation}")
}

pub(crate) fn semantic_table(generation: u64) -> String {
    let table = semantic_table_name(generation);
    format!(
        "DEFINE TABLE OVERWRITE {table} SCHEMALESS; DEFINE INDEX OVERWRITE memory_vector_fact ON {table} FIELDS fact UNIQUE;"
    )
}

pub(crate) fn semantic_index(generation: u64, dimension: usize) -> String {
    let table = semantic_table_name(generation);
    format!(
        "DEFINE INDEX OVERWRITE memory_vector_knn ON {table} FIELDS vector HNSW DIMENSION {dimension} DIST COSINE EFC 150 M 12;"
    )
}

/// Before v5 an explicit stop was an expiration without a successor. Preserve
/// those withdrawals conservatively; correction history still has its successor.
pub(crate) const MIGRATE_WITHDRAWALS: &str = "UPDATE fact SET stopped_at = expired_at WHERE expired_at IS NOT NONE AND stopped_at IS NONE AND array::len(<-supersedes<-fact) = 0;";

/// Existing IDs, completed receipts and provenance remain unchanged. Old pending
/// jobs start at the beginning; the origin is explicitly unknown for old evidence.
pub(crate) const MIGRATE_SOURCES: &str = "
UPDATE memory_job SET cursor = 0, session_id = episode.session_id WHERE cursor IS NONE;
UPDATE episode SET origin = 'legacy_unknown', permission_scope = 'unknown', source_version = 1 WHERE origin IS NONE;
";

/// Existing record IDs are known identities; authorship and admission time remain unknown.
pub(crate) const MIGRATE_SOURCE_IDENTITIES: &str =
    "UPDATE episode SET source_family = source_family ?? id;";

/// Earlier helper replies have no complete record of their model inputs.
pub(crate) const MIGRATE_REPLY_DEPENDENCIES: &str =
    "UPDATE episode SET dependency_complete = false WHERE dependency_complete IS NONE;";

/// Schema v16 backfills `produced` edges from `memory_job.fact_ids` and lowercase
/// entity keys for case-insensitive entity matching.
pub(crate) const MIGRATE_V16_RELATIONS: &str = "
FOR $j IN (SELECT id, fact_ids FROM memory_job WHERE array::len(fact_ids) > 0) {
    LET $jid = $j.id;
    FOR $f IN $j.fact_ids {
        IF record::exists($f) AND !($jid->produced->fact CONTAINS $f) {
            RELATE ($jid)->produced->($f);
        };
    };
};
UPDATE entity SET name_lower = string::lowercase(name) WHERE name_lower IS NONE;
";

/// Removes the dead 768d `fact_embedding` HNSW index replaced by per-generation
/// `memory_vectors_{gen}` tables.
pub(crate) const DROP_LEGACY_FACT_EMBEDDING: &str =
    "REMOVE INDEX IF EXISTS fact_embedding ON fact;";
