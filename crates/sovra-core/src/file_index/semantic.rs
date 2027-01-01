//! Explicit embedding destinations, validated vectors and deterministic rank fusion.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{FileIndex, IndexError, IndexPassage, IndexQuery, PassageRef};
pub use crate::models::ModelDestination as EmbeddingTarget;

pub const EMBEDDING_BATCH: usize = 8;
pub const MAX_EMBEDDING_DIMENSIONS: usize = 4096;
pub const MAX_EMBEDDING_TEXT_BYTES: usize = 8196;

pub fn embedding_targets(state: &crate::models::ModelsState, query: &str) -> Vec<EmbeddingTarget> {
    crate::models::model_destinations(state, query, crate::models::ModelWork::Embeddings)
}

/// A local helper or an explicitly approved service. Untagged service values keep
/// the on-disk format used before the local helper was available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FolderSearchHelper {
    BuiltIn {
        #[serde(rename = "built_in")]
        model: String,
    },
    Service(EmbeddingTarget),
}

impl From<EmbeddingTarget> for FolderSearchHelper {
    fn from(target: EmbeddingTarget) -> Self {
        Self::Service(target)
    }
}

impl FolderSearchHelper {
    pub fn label(&self) -> String {
        match self {
            Self::BuiltIn { .. } => "Built into Sovra · on this computer".into(),
            Self::Service(target) => format!("{} · {}", target.key.model_id, target.base_url),
        }
    }

    pub fn admits(&self, similarity: f64, best: f64) -> bool {
        match self {
            Self::BuiltIn { .. } => {
                similarity >= crate::BUILT_IN_SIMILARITY_FLOOR
                    && similarity >= best - crate::BUILT_IN_SIMILARITY_GAP
            }
            // Chosen services use different score scales. Preserve their existing
            // retrieval policy rather than applying the local model's calibration.
            Self::Service(_) => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticSetting {
    /// Monotonic consent generation; disabling/re-enabling never resurrects work.
    pub id: u64,
    pub root_id: String,
    pub target: FolderSearchHelper,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticStatus {
    pub setting: SemanticSetting,
    pub embedded: u64,
    pub total: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct SearchReport {
    pub passages: Vec<IndexPassage>,
    pub notices: Vec<String>,
}

/// Where a look for passages to embed stopped: the file, and the passage in it.
/// Kept by the caller between batches so a folder being filled is not read
/// again from its first file for every batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCursor {
    pub path: String,
    pub ordinal: i64,
}

/// Text is intentionally omitted from Debug output.
#[derive(Clone)]
pub struct EmbeddingInput {
    pub chunk_id: String,
    pub text: String,
}

impl std::fmt::Debug for EmbeddingInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmbeddingInput")
            .field("chunk_id", &self.chunk_id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct EmbeddingVector(Vec<f32>);

impl std::fmt::Debug for EmbeddingVector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmbeddingVector")
            .field("dimensions", &self.0.len())
            .finish()
    }
}

impl EmbeddingVector {
    pub fn new(values: Vec<f32>) -> Result<Self, IndexError> {
        if values.is_empty()
            || values.len() > MAX_EMBEDDING_DIMENSIONS
            || values.iter().any(|v| !v.is_finite())
        {
            return Err(IndexError(
                "The embedding must contain 1–4,096 finite values.".into(),
            ));
        }
        let scale = values.iter().map(|v| v.abs()).fold(0.0_f32, f32::max);
        if scale == 0. {
            return Err(IndexError(
                "The embedding server returned a zero vector.".into(),
            ));
        }
        // Scaling before summing squares prevents overflow for finite f32 inputs.
        let scaled: Vec<_> = values.into_iter().map(|v| v / scale).collect();
        let norm = scaled.iter().map(|v| v * v).sum::<f32>().sqrt();
        Ok(Self(scaled.into_iter().map(|v| v / norm).collect()))
    }

    /// Accepts a vector produced by a trusted local encoder that already L2-normalized it,
    /// validating finiteness and unit length without a second allocation/pass when valid.
    pub fn from_unit_norm(values: Vec<f32>) -> Result<Self, IndexError> {
        if values.is_empty()
            || values.len() > MAX_EMBEDDING_DIMENSIONS
            || values.iter().any(|v| !v.is_finite())
        {
            return Err(IndexError(
                "The embedding must contain 1–4,096 finite values.".into(),
            ));
        }
        let norm_sq: f32 = values.iter().map(|v| v * v).sum();
        if norm_sq.is_finite() && (norm_sq - 1.0).abs() <= 1e-3 {
            return Ok(Self(values));
        }
        Self::new(values)
    }

    pub fn values(&self) -> &[f32] {
        &self.0
    }

    pub fn cosine(&self, other: &Self) -> Result<f64, IndexError> {
        if self.0.len() != other.0.len() {
            return Err(IndexError("The embedding dimensions changed. Re-enable semantic search to rebuild this folder.".into()));
        }
        Ok(self
            .0
            .iter()
            .zip(&other.0)
            .map(|(a, b)| f64::from(*a) * f64::from(*b))
            .sum::<f64>()
            .clamp(-1., 1.))
    }
}

/// Safe, auto-vectorizable dot product between a unit-normalized `query` and a raw
/// little-endian `f32` embedding blob. Returns `None` on empty input, mismatched length,
/// or non-finite output.
pub fn dot_le_blob_normalized(query: &[f32], blob: &[u8]) -> Option<f32> {
    if query.is_empty() || blob.len() != query.len().checked_mul(4)? {
        return None;
    }
    let (q_chunks, q_rem) = query.as_chunks::<8>();
    let (b_chunks, b_rem) = blob.as_chunks::<32>();
    let (mut s0, mut s1, mut s2, mut s3) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    let (mut s4, mut s5, mut s6, mut s7) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    for (qc, bc) in q_chunks.iter().zip(b_chunks) {
        let v0 = f32::from_le_bytes([bc[0], bc[1], bc[2], bc[3]]);
        let v1 = f32::from_le_bytes([bc[4], bc[5], bc[6], bc[7]]);
        let v2 = f32::from_le_bytes([bc[8], bc[9], bc[10], bc[11]]);
        let v3 = f32::from_le_bytes([bc[12], bc[13], bc[14], bc[15]]);
        let v4 = f32::from_le_bytes([bc[16], bc[17], bc[18], bc[19]]);
        let v5 = f32::from_le_bytes([bc[20], bc[21], bc[22], bc[23]]);
        let v6 = f32::from_le_bytes([bc[24], bc[25], bc[26], bc[27]]);
        let v7 = f32::from_le_bytes([bc[28], bc[29], bc[30], bc[31]]);
        s0 += qc[0] * v0;
        s1 += qc[1] * v1;
        s2 += qc[2] * v2;
        s3 += qc[3] * v3;
        s4 += qc[4] * v4;
        s5 += qc[5] * v5;
        s6 += qc[6] * v6;
        s7 += qc[7] * v7;
    }
    let mut tail = 0.0_f32;
    for (&q, bc) in q_rem.iter().zip(b_rem.as_chunks::<4>().0) {
        tail += q * f32::from_le_bytes(*bc);
    }
    let dot = ((s0 + s1) + (s2 + s3)) + ((s4 + s5) + (s6 + s7)) + tail;
    dot.is_finite().then(|| dot.clamp(-1.0, 1.0))
}

#[async_trait::async_trait]
pub trait TextEmbedder: Send + Sync + std::fmt::Debug {
    async fn embed(&self, input: &[String]) -> Result<Vec<EmbeddingVector>, IndexError>;
}

/// Optional capability of the local index. All operations run on blocking workers.
pub trait SemanticIndex: Send + Sync {
    /// Adopt the local helper for folders without a saved choice. Explicit off
    /// and service choices must survive restarts; a changed local model rebuilds.
    fn initialize_built_in(&self, _model: &str) -> Result<(), IndexError> {
        Ok(())
    }
    fn settings(&self) -> Result<Vec<SemanticSetting>, IndexError>;
    fn configure(
        &self,
        root_id: &str,
        target: Option<&FolderSearchHelper>,
    ) -> Result<(), IndexError>;
    /// How much of the folder is prepared. Cheap to ask: a folder too large to count
    /// at once answers with its last finished count.
    fn status(&self, setting: &SemanticSetting) -> Result<SemanticStatus, IndexError>;
    /// Counts one short part of a folder whose files changed since the last count.
    /// Returns whether to go on; an index that counts at once never asks for that.
    fn recount(&self, _setting: &SemanticSetting) -> Result<bool, IndexError> {
        Ok(false)
    }
    fn pending(&self, setting: &SemanticSetting) -> Result<Vec<EmbeddingInput>, IndexError>;
    /// The next passages to embed, looking on from `after`, with where the look
    /// stopped. No place to continue means the folder was read to its end; the
    /// caller then starts again from the beginning, which is also when vectors of
    /// passages no longer in the folder are dropped. A look takes a short time only:
    /// it may find nothing and still name a place to go on from. An index that keeps
    /// no place looks from the beginning every time.
    fn pending_after(
        &self,
        setting: &SemanticSetting,
        _after: Option<&PendingCursor>,
    ) -> Result<(Vec<EmbeddingInput>, Option<PendingCursor>), IndexError> {
        Ok((self.pending(setting)?, None))
    }
    fn commit(
        &self,
        setting: &SemanticSetting,
        inputs: &[EmbeddingInput],
        vectors: &[EmbeddingVector],
    ) -> Result<(), IndexError>;
    fn nearest(
        &self,
        setting: &SemanticSetting,
        query: &IndexQuery,
        vector: &EmbeddingVector,
    ) -> Result<Vec<IndexPassage>, IndexError>;
}

/// One consented vector ranking, or the reason that ranking could not be used.
#[derive(Debug)]
pub struct SemanticLeg {
    pub passages: Vec<IndexPassage>,
    pub embedded: u64,
    pub total: u64,
    pub unavailable: Option<String>,
}

pub fn vector_off_notice() -> &'static str {
    "Search by meaning is off for these folders. Only matching words are available. Search coverage is incomplete; no match is not proof a file or detail is absent."
}

pub fn vector_partial_notice(embedded: u64, total: u64) -> String {
    format!(
        "Preparing search by meaning: {embedded} of {total} passages ready in a connected folder. Word matches still work. Search coverage is incomplete; no match is not proof a file or detail is absent."
    )
}

pub fn vector_unavailable_notice(reason: &str) -> String {
    format!(
        "Search by meaning could not finish ({reason}). Word matches still work. Search coverage is incomplete; no match is not proof a file or detail is absent."
    )
}

pub fn empty_result_notice() -> &'static str {
    "No indexed passage matched this question. That is not proof the fact is absent."
}

const FOLDER_UNFINISHED: &str = ": folder reading is incomplete or has items to review. Open Knowledge → Folders to check progress and retry unread files.";

pub fn folder_unfinished_notice(folder: &std::path::Path) -> String {
    format!("{}{FOLDER_UNFINISHED}", folder.display())
}

const FOLDERS_NOT_CHECKED: &str = "Folder coverage could not be checked (";

pub fn folders_not_checked_notice(reason: &str) -> String {
    format!(
        "{FOLDERS_NOT_CHECKED}{reason}). Available matches are included; no match is not proof a file is absent."
    )
}

/// What a person who searches is told of one of these notices, which are worded
/// for a helper. `None` where the page says it already: how far reading and
/// getting ready are, and that nothing was found. Any other note is not one of
/// these and comes back as it is.
pub fn for_person(notice: &str) -> Option<Cow<'_, str>> {
    let told = if notice == vector_off_notice() {
        "Search by meaning is off for your folders. Your files were searched for the words alone."
    } else if notice.starts_with("Search by meaning could not finish (") {
        "Search by meaning did not work this time. Your files were searched for the words alone."
    } else if let Some(folder) = notice.strip_suffix(FOLDER_UNFINISHED) {
        let name = std::path::Path::new(folder)
            .file_name()
            .map_or(Cow::Borrowed(folder), std::ffi::OsStr::to_string_lossy);
        return Some(Cow::Owned(format!(
            "Not everything in {name} could be read, so something may be missing. Folders says what."
        )));
    } else if notice.starts_with(FOLDERS_NOT_CHECKED) {
        "Sovra could not check whether your folders are read to the end, so something may be missing."
    } else if notice == empty_result_notice() || notice.starts_with("Preparing search by meaning: ")
    {
        return None;
    } else {
        notice
    };
    Some(Cow::Borrowed(told))
}

/// Fuse lexical and vector rankings with balanced equal weights.
/// Passages both methods rank are preferred. Notices stay in plain language and
/// never claim a partial index is fully vectorised.
pub fn retrieval_report(
    lexical: Vec<IndexPassage>,
    semantic: Vec<SemanticLeg>,
    limit: usize,
    vector_configured: bool,
) -> SearchReport {
    retrieval_report_with_weights(lexical, semantic, limit, vector_configured, 1.0, 1.0)
}

/// Fuse lexical and vector rankings with query-adaptive weights: identifier/code-heavy
/// queries tilt toward exact lexical matches while natural-language queries stay balanced.
pub fn retrieval_report_for_query(
    query: &str,
    lexical: Vec<IndexPassage>,
    semantic: Vec<SemanticLeg>,
    limit: usize,
    vector_configured: bool,
) -> SearchReport {
    let (lex_weight, sem_weight) = query_fusion_weights(query);
    retrieval_report_with_weights(
        lexical,
        semantic,
        limit,
        vector_configured,
        lex_weight,
        sem_weight,
    )
}

fn query_fusion_weights(query: &str) -> (f64, f64) {
    let identifier_heavy = query.split_whitespace().any(|token| {
        let token = token.trim_end_matches(['.', ',', ';', '!', '?']);
        token
            .chars()
            .any(|c| c.is_numeric() || matches!(c, '-' | '_' | '/' | '.' | '"' | ':' | '\\'))
    });
    if identifier_heavy {
        (1.5, 0.6)
    } else {
        (1.0, 1.0)
    }
}

fn retrieval_report_with_weights(
    lexical: Vec<IndexPassage>,
    semantic: Vec<SemanticLeg>,
    limit: usize,
    vector_configured: bool,
    lexical_weight: f64,
    semantic_weight: f64,
) -> SearchReport {
    let mut notices = Vec::new();
    if !vector_configured {
        notices.push(vector_off_notice().to_owned());
    } else if semantic.is_empty() {
        notices.push(vector_unavailable_notice(
            "no vector ranking was available for this question",
        ));
    } else {
        let mut partial = None;
        for leg in &semantic {
            if let Some(reason) = &leg.unavailable {
                notices.push(vector_unavailable_notice(reason));
            } else if leg.total > leg.embedded {
                partial = Some((leg.embedded, leg.total));
            }
        }
        if let Some((embedded, total)) = partial {
            notices.push(vector_partial_notice(embedded, total));
        }
    }
    let mut legs = Vec::with_capacity(1 + semantic.len());
    legs.push((lexical_weight, lexical));
    legs.extend(
        semantic
            .into_iter()
            .map(|leg| (semantic_weight, leg.passages)),
    );
    let passages = fuse_passages_weighted(legs, limit);
    if passages.is_empty() {
        notices.push(empty_result_notice().to_owned());
    }
    SearchReport { passages, notices }
}

/// Lexical search plus any consented vectors, then a fresh read so a removed
/// grant cannot return text that was ranked a moment earlier.
pub fn answer_from_index(
    index: &dyn FileIndex,
    query: &IndexQuery,
    vectors: &[(&SemanticSetting, &EmbeddingVector)],
) -> Result<SearchReport, IndexError> {
    query.validate()?;
    let lexical = index.search(query)?;
    let semantic_index = index.semantic();
    let configured = semantic_index
        .and_then(|semantic| semantic.settings().ok())
        .is_some_and(|settings| !settings.is_empty());
    let mut legs = Vec::new();
    if let Some(semantic) = semantic_index {
        for (setting, vector) in vectors {
            match semantic.nearest(setting, query, vector) {
                Ok(passages) => legs.push(ranked_leg(passages, semantic.status(setting))),
                Err(error) => legs.push(SemanticLeg {
                    passages: Vec::new(),
                    embedded: 0,
                    total: 0,
                    unavailable: Some(error.to_string()),
                }),
            }
        }
    }
    let mut report = retrieval_report_for_query(
        &query.text,
        lexical,
        legs,
        super::MAX_SEARCH_RESULTS,
        configured,
    );
    let references: Vec<PassageRef> = report
        .passages
        .iter()
        .map(|passage| passage.reference.clone())
        .collect();
    report.passages = index.read_distinct(&references)?;
    report.passages.truncate(query.limit);
    Ok(report)
}

/// A ranking that succeeded keeps its passages even when the count of how much
/// has been vectorised cannot be read: that failure used to fail the whole
/// search. The coverage is then unknown, so the notice says so and never
/// implies the folder is fully vectorised.
fn ranked_leg(
    passages: Vec<IndexPassage>,
    status: Result<SemanticStatus, IndexError>,
) -> SemanticLeg {
    match status {
        Ok(status) => SemanticLeg {
            passages,
            embedded: status.embedded,
            total: status.total,
            unavailable: None,
        },
        Err(error) => SemanticLeg {
            passages,
            embedded: 0,
            total: 0,
            unavailable: Some(format!("its progress could not be checked: {error}")),
        },
    }
}

/// Each retrieval method gets one vote per passage. Raw BM25 and cosine scores
/// have different scales, so only their ranks participate (RRF k=60).
pub fn fuse_passages(legs: Vec<Vec<IndexPassage>>, limit: usize) -> Vec<IndexPassage> {
    fuse_passages_weighted(legs.into_iter().map(|leg| (1.0, leg)).collect(), limit)
}

/// Weighted reciprocal rank fusion (RRF k=60). Each `(weight, leg)` votes once per passage.
pub fn fuse_passages_weighted(
    legs: Vec<(f64, Vec<IndexPassage>)>,
    limit: usize,
) -> Vec<IndexPassage> {
    use std::collections::BTreeMap;
    use std::collections::btree_map::Entry;
    type Key = (String, String, String, u32);

    let mut scores: BTreeMap<Key, (f64, IndexPassage, usize)> = BTreeMap::new();
    for (leg_idx, (weight, leg)) in legs.into_iter().enumerate() {
        for (rank, passage) in leg.into_iter().take(super::MAX_SEARCH_RESULTS).enumerate() {
            let r = &passage.reference;
            let key = (
                r.root_id.clone(),
                r.file_id.clone(),
                r.version_id.clone(),
                r.ordinal,
            );
            let contribution = weight
                / (61. + f64::from(u32::try_from(rank).expect("bounded result rank fits u32")));
            match scores.entry(key) {
                Entry::Occupied(mut occupied) => {
                    let entry = occupied.get_mut();
                    if entry.2 != leg_idx {
                        entry.0 += contribution;
                        entry.2 = leg_idx;
                    }
                }
                Entry::Vacant(vacant) => {
                    vacant.insert((contribution, passage, leg_idx));
                }
            }
        }
    }
    let mut scores: Vec<_> = scores.into_iter().collect();
    scores.sort_by(|(ka, (a, _, _)), (kb, (b, _, _))| b.total_cmp(a).then_with(|| ka.cmp(kb)));
    scores
        .into_iter()
        .take(limit)
        .map(|(_, (_, passage, _))| passage)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelConnection, ModelInfo, ProviderKind};

    /// Regression: these stood word for word under what a person had searched for.
    #[test]
    fn a_person_who_searches_reads_none_of_the_words_for_a_helper() {
        let off = for_person(vector_off_notice()).unwrap();
        let failed = vector_unavailable_notice("the provider returned 503");
        let failed = for_person(&failed).unwrap();
        let part = folder_unfinished_notice(std::path::Path::new("/home/me/Papers/Letters"));
        let part = for_person(&part).unwrap();
        assert!(part.contains("in Letters could be read"), "{part}");
        let unsure = folders_not_checked_notice("database is locked");
        let unsure = for_person(&unsure).unwrap();
        for words in [off, failed, part, unsure] {
            for old in [
                "proof", "coverage", "indexed", "passage", "503", "ranking", "/home", "retry",
                "database",
            ] {
                assert!(!words.contains(old), "{old}: {words}");
            }
        }
        assert_eq!(for_person(empty_result_notice()), None);
        assert_eq!(for_person(&vector_partial_notice(1, 2)), None);
        let other = "Folders · They could not be read.";
        assert_eq!(for_person(other).as_deref(), Some(other));
    }

    #[test]
    fn folder_helper_preserves_service_json_and_has_a_local_match_gate() {
        let target = EmbeddingTarget::for_embeddings(
            &ModelConnection::new("local", ProviderKind::Ollama),
            &ModelInfo {
                id: "embed".into(),
                output_modalities: vec!["embeddings".into()],
                ..Default::default()
            },
        )
        .unwrap();
        let old_json = serde_json::to_string(&target).unwrap();
        let helper: FolderSearchHelper = serde_json::from_str(&old_json).unwrap();
        assert_eq!(helper, FolderSearchHelper::Service(target));
        assert_eq!(serde_json::to_string(&helper).unwrap(), old_json);
        let local = FolderSearchHelper::BuiltIn {
            model: "local@1".into(),
        };
        assert_eq!(
            serde_json::from_str::<FolderSearchHelper>(&serde_json::to_string(&local).unwrap())
                .unwrap(),
            local
        );
        assert!(local.admits(0.3, 0.35));
        assert!(!local.admits(0.1, 0.35));
        assert!(!local.admits(0.2, 0.5));
    }

    #[test]
    fn equal_wording_alone_does_not_merge_independent_documents() {
        let first = passage("profile");
        let mut copy = passage("another-folder/profile-copy");
        copy.text = format!("Source: profile-copy.txt\n\n{}", first.text);
        let other = passage("letter");
        assert_eq!(
            fuse_passages(vec![vec![first.clone(), copy.clone(), other]], 2),
            vec![first, copy]
        );
    }

    /// Regression: a ranking that worked was thrown away, and the search
    /// failed, when only the progress count could not be read.
    #[test]
    fn a_ranking_is_kept_when_only_its_progress_cannot_be_read() {
        let leg = ranked_leg(Vec::new(), Err(IndexError("store busy".into())));
        let reason = leg.unavailable.clone().expect("coverage is unknown");
        assert!(reason.contains("store busy"), "{reason}");
        let report = retrieval_report(Vec::new(), vec![leg], 5, true);
        assert!(
            report
                .notices
                .iter()
                .any(|notice| notice.contains("Search coverage is incomplete")),
            "{:?}",
            report.notices
        );
    }

    #[test]
    fn catalog_metadata_overrides_incomplete_manual_embedding_entries() {
        use crate::models::{CatalogSnapshot, CatalogState, ModelsState};
        let mut connection = ModelConnection::new("local", ProviderKind::OpenAiCompatible);
        connection.manual_models.push(ModelInfo {
            id: "known-chat".into(),
            ..ModelInfo::default()
        });
        let mut state = ModelsState {
            connections: vec![connection.clone()],
            ..ModelsState::default()
        };
        state.catalogs.insert(
            connection.id,
            CatalogState {
                snapshot: CatalogSnapshot {
                    models: vec![ModelInfo {
                        id: "known-chat".into(),
                        output_modalities: vec!["text".into()],
                        ..ModelInfo::default()
                    }],
                    fetched_at: 1,
                },
                ..CatalogState::default()
            },
        );
        assert_eq!(embedding_targets(&state, ""), Vec::<EmbeddingTarget>::new());
    }
    fn passage(id: &str) -> IndexPassage {
        IndexPassage {
            reference: PassageRef {
                root_id: "root".into(),
                file_id: id.into(),
                version_id: "version".into(),
                ordinal: 0,
            },
            path: id.into(),
            text: id.into(),
            start_line: 1,
            end_line: 1,
            mime_type: "text/plain".into(),
            note: None,
            observed_at: 1,
            modified_at: None,
        }
    }

    #[test]
    fn rank_fusion_rewards_independent_evidence_and_deduplicates_each_leg() {
        let a = passage("a");
        let b = passage("b");
        let c = passage("c");
        assert_eq!(
            fuse_passages(
                vec![vec![a.clone(), b.clone()], vec![c.clone(), b.clone()]],
                2
            ),
            vec![b.clone(), a.clone()]
        );
        assert_eq!(
            fuse_passages(vec![vec![a.clone(), a.clone(), a], vec![b]], 1),
            vec![passage("a")]
        );
        assert_eq!(fuse_passages(vec![], 4), vec![]);
        assert_eq!(fuse_passages(vec![vec![c]], 0), vec![]);
    }

    #[test]
    fn embedding_choices_are_filtered_and_connection_scoped() {
        let mut first = ModelConnection::new("one", ProviderKind::OpenAiCompatible);
        first.manual_models.push(ModelInfo {
            id: "embed".into(),
            ..ModelInfo::default()
        });
        first.manual_models.push(ModelInfo {
            id: "chat".into(),
            output_modalities: vec!["text".into()],
            ..ModelInfo::default()
        });
        let mut second = first.clone();
        second.id = "two".into();
        let state = crate::models::ModelsState {
            connections: vec![first, second],
            ..crate::models::ModelsState::default()
        };
        let choices = embedding_targets(&state, "EMBED");
        assert_eq!(choices.len(), 2);
        assert_ne!(choices[0].key, choices[1].key);
        assert_eq!(embedding_targets(&state, "chat"), vec![]);
    }
    #[test]
    fn embeddings_are_finite_normalized_and_dimension_checked() {
        for values in [
            vec![],
            vec![0., 0.],
            vec![f32::NAN],
            vec![f32::INFINITY],
            vec![1.; 4097],
        ] {
            assert!(EmbeddingVector::new(values).is_err());
        }
        let v = EmbeddingVector::new(vec![f32::MAX, f32::MAX]).unwrap();
        assert!((v.cosine(&v).unwrap() - 1.).abs() < 0.00001);
        assert!(v.cosine(&EmbeddingVector::new(vec![1.]).unwrap()).is_err());
        assert_eq!(
            EmbeddingVector::new(vec![1., 0.])
                .unwrap()
                .cosine(&EmbeddingVector::new(vec![0., 1.]).unwrap())
                .unwrap(),
            0.
        );
    }

    #[test]
    fn embedding_destinations_require_supported_transport_and_preserve_identity() {
        let mut connection = ModelConnection::new("test", ProviderKind::Ollama);
        let mut model = ModelInfo {
            id: "embed".into(),
            ..ModelInfo::default()
        };
        assert!(EmbeddingTarget::for_embeddings(&connection, &model).is_none());
        model.output_modalities.push("embeddings".into());
        let target = EmbeddingTarget::for_embeddings(&connection, &model).unwrap();
        connection.base_url.push_str("/changed");
        assert_ne!(
            target,
            EmbeddingTarget::for_embeddings(&connection, &model).unwrap()
        );
        connection.kind = ProviderKind::Anthropic;
        assert!(EmbeddingTarget::for_embeddings(&connection, &model).is_none());
    }

    #[test]
    fn dot_le_blob_normalized_matches_cosine_for_512d_and_768d() {
        for dim in [512_usize, 768_usize, 515_usize] {
            #[allow(clippy::cast_precision_loss, reason = "test dims <= 768 fit in f32")]
            let raw_a: Vec<f32> = (0..dim).map(|i| ((i as f32) * 0.17).sin()).collect();
            #[allow(clippy::cast_precision_loss, reason = "test dims <= 768 fit in f32")]
            let raw_b: Vec<f32> = (0..dim).map(|i| ((i as f32) * 0.31).cos()).collect();
            let a = EmbeddingVector::new(raw_a).unwrap();
            let b = EmbeddingVector::new(raw_b).unwrap();
            let blob: Vec<u8> = b.values().iter().flat_map(|v| v.to_le_bytes()).collect();
            let expected = a.cosine(&b).unwrap();
            let actual = f64::from(dot_le_blob_normalized(a.values(), &blob).unwrap());
            assert!(
                (actual - expected).abs() < 1e-5,
                "dim={dim}: actual={actual} expected={expected}"
            );
            // Wrong length and empty inputs are rejected.
            assert!(dot_le_blob_normalized(a.values(), &blob[..blob.len() - 1]).is_none());
            assert!(dot_le_blob_normalized(&[], &[]).is_none());
            // NaN in blob is rejected.
            let mut bad = blob.clone();
            bad[..4].copy_from_slice(&f32::NAN.to_le_bytes());
            assert!(dot_le_blob_normalized(a.values(), &bad).is_none());
        }
    }

    #[test]
    fn from_unit_norm_accepts_unit_vectors_and_normalizes_non_unit_vectors() {
        let unit = EmbeddingVector::from_unit_norm(vec![0.6, 0.8]).unwrap();
        assert_eq!(unit.values(), &[0.6, 0.8]);
        let scaled = EmbeddingVector::from_unit_norm(vec![3.0, 4.0]).unwrap();
        assert!((scaled.values()[0] - 0.6).abs() < 1e-5);
        assert!((scaled.values()[1] - 0.8).abs() < 1e-5);
        assert!(EmbeddingVector::from_unit_norm(vec![0.0, 0.0]).is_err());
        assert!(EmbeddingVector::from_unit_norm(vec![f32::NAN, 1.0]).is_err());
    }

    #[test]
    fn query_adaptive_fusion_tilts_toward_lexical_on_identifiers() {
        let lex = passage("lex");
        let sem = passage("sem");
        let id_report = retrieval_report_for_query(
            "Find ZX-ORCHID-991.",
            vec![lex.clone()],
            vec![SemanticLeg {
                passages: vec![sem.clone()],
                embedded: 1,
                total: 1,
                unavailable: None,
            }],
            2,
            true,
        );
        assert_eq!(id_report.passages[0], lex);
        assert_eq!(id_report.passages[1], sem);

        let nl_report = retrieval_report_for_query(
            "Find running costs.",
            vec![lex],
            vec![SemanticLeg {
                passages: vec![sem],
                embedded: 1,
                total: 1,
                unavailable: None,
            }],
            2,
            true,
        );
        assert_eq!(nl_report.passages.len(), 2);
    }
}
