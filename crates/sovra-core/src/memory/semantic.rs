//! Optional semantic memory indexes, scoped to an explicitly chosen search helper.

use std::sync::Arc;

use super::{Fact, FactId, MemoryError};
use crate::{
    file_index::semantic::{EmbeddingVector, TextEmbedder},
    models::ModelDestination,
};

pub const MEMORY_EMBEDDING_BATCH: usize = 8;
pub const MEMORY_SEMANTIC_CANDIDATES: usize = 24;
/// A conservative candidate gate, not a calibrated probability of relevance.
pub const MEMORY_SIMILARITY_FLOOR: f64 = 0.6;
/// The gate for the helper built into Sovra. Its small word-averaging model scores
/// far lower than a service model: unrelated chat sits under 0.15 and a genuine match
/// with no shared words ("a snack?" against a peanut allergy) clears 0.2. The
/// `sovra-embed` tests pin this value to the bundled model.
pub const BUILT_IN_SIMILARITY_FLOOR: f64 = 0.18;
/// Built-in matches trailing the best one by more than this are noise, not answers.
pub const BUILT_IN_SIMILARITY_GAP: f64 = 0.22;
/// The longest contract id a built-in helper may carry.
pub const MAX_BUILT_IN_MODEL_BYTES: usize = 128;

/// What turns saved details into vectors for search by meaning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemorySearchHelper {
    /// The small model compiled into Sovra; nothing leaves this computer. `model`
    /// is its contract id (model, revision, encoding), so a copy of Sovra that
    /// carries a different model prepares its own index instead of mixing vectors.
    BuiltIn { model: String },
    /// A model on a service the person chose in Models. Saved details are sent to it.
    Service(ModelDestination),
}

impl MemorySearchHelper {
    /// The least similarity a saved detail needs to count as a match.
    pub fn similarity_floor(&self) -> f64 {
        match self {
            Self::BuiltIn { .. } => BUILT_IN_SIMILARITY_FLOOR,
            Self::Service(_) => MEMORY_SIMILARITY_FLOOR,
        }
    }

    /// How far a match may trail the best one, where the helper needs that trim.
    pub fn similarity_gap(&self) -> Option<f64> {
        match self {
            Self::BuiltIn { .. } => Some(BUILT_IN_SIMILARITY_GAP),
            Self::Service(_) => None,
        }
    }

    /// Whether a saved detail this similar to the question counts as a match, given
    /// the best similarity any detail reached for the same question.
    pub fn admits(&self, similarity: f64, best: f64) -> bool {
        similarity.is_finite()
            && similarity >= self.similarity_floor()
            && self
                .similarity_gap()
                .is_none_or(|gap| similarity >= best - gap)
    }

    pub fn is_built_in(&self) -> bool {
        matches!(self, Self::BuiltIn { .. })
    }

    /// Rejects a helper no store should record.
    pub fn validate(&self) -> Result<(), MemoryError> {
        match self {
            Self::BuiltIn { model } => {
                if model.is_empty()
                    || model.len() > MAX_BUILT_IN_MODEL_BYTES
                    || !model.bytes().all(|byte| byte.is_ascii_graphic())
                {
                    return Err(MemoryError::InvalidInput(
                        "The built-in search helper has no usable name.".into(),
                    ));
                }
                Ok(())
            }
            Self::Service(_) => Ok(()),
        }
    }
}

/// The search helper a copy of Sovra carries, handed in by the composition root.
#[derive(Debug, Clone)]
pub struct BuiltInSearchHelper {
    /// Contract id recorded with the index (see [`MemorySearchHelper::BuiltIn`]).
    pub model: String,
    pub embedder: Arc<dyn TextEmbedder>,
}

/// The helper to switch on without being asked, if any. The built-in helper sends
/// nothing anywhere, so it is the starting choice for someone who has never chosen
/// (generation 0), and it follows the model this copy of Sovra carries. A person who
/// chose a service, or turned search by meaning off, keeps that choice.
pub fn default_search_helper(
    state: &MemorySemanticState,
    built_in: Option<&str>,
) -> Option<MemorySearchHelper> {
    let model = built_in?;
    let adopt = match &state.setting {
        None => state.generation == 0,
        Some(setting) => match &setting.target {
            MemorySearchHelper::BuiltIn { model: recorded } => recorded != model,
            MemorySearchHelper::Service(_) => false,
        },
    };
    adopt.then(|| MemorySearchHelper::BuiltIn {
        model: model.to_owned(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySemanticSetting {
    pub generation: u64,
    pub target: MemorySearchHelper,
    /// Learned from the first valid batch, then fixed for this index generation.
    pub dimension: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemorySemanticState {
    pub generation: u64,
    pub setting: Option<MemorySemanticSetting>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MemorySemanticPhase {
    #[default]
    Disabled,
    Paused,
    Updating,
    Ready,
    Failed(String),
}

impl MemorySemanticPhase {
    pub fn label(&self) -> &str {
        match self {
            Self::Disabled => "Search by meaning is off. Matching words still work.",
            Self::Paused => "Search by meaning is paused with remembering.",
            Self::Updating => "Preparing saved details for search by meaning…",
            Self::Ready => "Search by meaning is ready.",
            Self::Failed(message) => message,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemorySemanticStatus {
    pub state: MemorySemanticState,
    pub phase: MemorySemanticPhase,
    /// Contract id of the helper built into this copy of Sovra, when it carries one.
    pub built_in: Option<String>,
}

impl MemorySemanticStatus {
    pub fn apply(&mut self, status: &Self) {
        if status.state.generation >= self.state.generation {
            *self = status.clone();
        }
    }
}

/// Text is omitted from diagnostics; this is user-authored conversation evidence.
#[derive(Clone)]
pub struct MemoryEmbeddingInput {
    pub fact_id: FactId,
    pub text: String,
}
impl std::fmt::Debug for MemoryEmbeddingInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryEmbeddingInput")
            .field("fact_id", &self.fact_id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct MemoryVector {
    pub fact_id: FactId,
    pub vector: EmbeddingVector,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemorySemanticHit {
    pub fact: Fact,
    pub similarity: f64,
}

/// Vectors share the transport's finite, nonzero, normalized representation.
pub fn validate_memory_vectors(vectors: &[MemoryVector]) -> Result<usize, MemoryError> {
    if vectors.is_empty() || vectors.len() > MEMORY_EMBEDDING_BATCH {
        return Err(MemoryError::InvalidInput(
            "invalid memory embedding batch".into(),
        ));
    }
    let dimension = vectors[0].vector.values().len();
    let mut seen = std::collections::HashSet::new();
    for item in vectors {
        if item.vector.values().len() != dimension
            || !seen.insert(&item.fact_id)
            || item.fact_id.0.trim().is_empty()
            || item.fact_id.0.len() > 512
        {
            return Err(MemoryError::InvalidInput(
                "inconsistent memory embedding batch".into(),
            ));
        }
    }
    Ok(dimension)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_index_status_cannot_override_a_newer_selection() {
        let mut status = MemorySemanticStatus {
            state: MemorySemanticState {
                generation: 2,
                setting: None,
            },
            phase: MemorySemanticPhase::Disabled,
            built_in: None,
        };
        status.apply(&MemorySemanticStatus {
            state: MemorySemanticState {
                generation: 1,
                setting: None,
            },
            phase: MemorySemanticPhase::Ready,
            built_in: None,
        });
        assert_eq!(status.phase, MemorySemanticPhase::Disabled);
        assert!(status.phase.label().contains("Matching words"));
        for phase in [
            MemorySemanticPhase::Paused,
            MemorySemanticPhase::Updating,
            MemorySemanticPhase::Ready,
            MemorySemanticPhase::Failed("Unavailable".into()),
        ] {
            assert_ne!(phase.label(), "");
        }
    }
    fn service() -> MemorySearchHelper {
        MemorySearchHelper::Service(ModelDestination {
            key: crate::models::ModelKey {
                connection_id: "local".into(),
                model_id: "embedder".into(),
            },
            provider: crate::models::ProviderKind::Ollama,
            base_url: "http://127.0.0.1:11434".into(),
            organization: String::new(),
            project: String::new(),
            revision: None,
        })
    }
    fn built_in(model: &str) -> MemorySearchHelper {
        MemorySearchHelper::BuiltIn {
            model: model.into(),
        }
    }
    fn chosen(generation: u64, target: MemorySearchHelper) -> MemorySemanticState {
        MemorySemanticState {
            generation,
            setting: Some(MemorySemanticSetting {
                generation,
                target,
                dimension: None,
            }),
        }
    }

    #[test]
    fn the_built_in_helper_starts_on_only_for_someone_who_never_chose() {
        let never = MemorySemanticState::default();
        assert_eq!(
            default_search_helper(&never, Some("small@1")),
            Some(built_in("small@1"))
        );
        // A copy of Sovra without the helper has nothing to switch on.
        assert_eq!(default_search_helper(&never, None), None);
        // Turned off on purpose: the generation moved, so it stays off.
        let turned_off = MemorySemanticState {
            generation: 3,
            setting: None,
        };
        assert_eq!(default_search_helper(&turned_off, Some("small@1")), None);
        // A chosen service is never replaced.
        assert_eq!(
            default_search_helper(&chosen(1, service()), Some("small@1")),
            None
        );
        // The same built-in model is left alone; a newer one prepares its own index.
        assert_eq!(
            default_search_helper(&chosen(1, built_in("small@1")), Some("small@1")),
            None
        );
        assert_eq!(
            default_search_helper(&chosen(1, built_in("small@1")), Some("small@2")),
            Some(built_in("small@2"))
        );
    }

    #[test]
    fn each_kind_of_helper_has_its_own_match_gate() {
        let small = built_in("small@1");
        assert!(small.is_built_in());
        assert!(small.similarity_floor() < service().similarity_floor());
        assert_eq!(small.similarity_gap(), Some(BUILT_IN_SIMILARITY_GAP));
        assert_eq!(service().similarity_gap(), None);
        assert!(!service().is_built_in());
        // The small model: above its floor, and not far behind the best match.
        assert!(small.admits(0.45, 0.5));
        assert!(!small.admits(0.17, 0.17));
        assert!(small.admits(0.3, 0.5));
        assert!(!small.admits(0.27, 0.5));
        assert!(!small.admits(f64::NAN, 0.5));
        // A service model keeps its one conservative floor, however far it trails.
        assert!(service().admits(0.61, 0.99));
        assert!(!service().admits(0.45, 0.5));
        assert!(small.validate().is_ok());
        assert!(service().validate().is_ok());
        for bad in ["", "two words", "caf\u{e9}", &"x".repeat(129)] {
            assert!(built_in(bad).validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn vector_batches_reject_mixed_dimensions_duplicates_and_unbounded_inputs() {
        let vector = MemoryVector {
            fact_id: FactId("fact:one".into()),
            vector: EmbeddingVector::new(vec![1., 0.]).unwrap(),
        };
        assert_eq!(
            validate_memory_vectors(std::slice::from_ref(&vector)).unwrap(),
            2
        );
        assert!(validate_memory_vectors(&[]).is_err());
        assert!(validate_memory_vectors(&vec![vector.clone(); 9]).is_err());
        assert!(validate_memory_vectors(&[vector.clone(), vector.clone()]).is_err());
        assert!(
            validate_memory_vectors(&[
                vector,
                MemoryVector {
                    fact_id: FactId("fact:two".into()),
                    vector: EmbeddingVector::new(vec![1.]).unwrap()
                }
            ])
            .is_err()
        );
        let input = MemoryEmbeddingInput {
            fact_id: FactId("fact:one".into()),
            text: "private memory".into(),
        };
        assert!(!format!("{input:?}").contains("private memory"));
    }
}
