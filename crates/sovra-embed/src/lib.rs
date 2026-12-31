//! The search helper built into Sovra: sentence embeddings compiled into the binary.
//!
//! Owns [`BundledEmbedder`], a pure-Rust implementation of `Model2Vec` static embeddings
//! (after `MinishLab/model2vec-rs`, MIT) over `minishlab/potion-retrieval-32M` (MIT),
//! stored as int8 per row. Embedding is a `WordPiece` lookup plus a mean of table rows:
//! microseconds per sentence on any CPU, no network, no model download, no ONNX runtime.
//! So saved details can be found by meaning from the single installed binary, and no
//! text leaves the computer to do it.

mod table;
mod wordpiece;

use std::sync::OnceLock;

use async_trait::async_trait;
use sovra_core::file_index::{
    IndexError,
    semantic::{EmbeddingVector, TextEmbedder},
};

use crate::table::Table;
use crate::wordpiece::{WordPiece, WordPieceScratch};

/// Embedding contract id: model, pinned revision and encoding. A different model
/// means a different id, so stores prepare a new index instead of mixing vectors.
pub const MODEL_ID: &str = "potion-retrieval-32M@6fc8051-int8";

/// Output dimension of the bundled model.
pub const DIMENSION: usize = 512;

/// The `Model2Vec` default token budget per short text (pinned by `tests/golden.json`).
#[cfg(test)]
const MAX_TOKENS: usize = 512;

/// Extended token budget for long chunks so static embeddings see the entire chunk
/// (beyond the first 512 tokens) without altering output for texts `<= 512` tokens.
const LONG_MAX_TOKENS: usize = 2048;

// Statics, not consts: a const is copied into each place that names it and into the
// crate's metadata, at 33 MB a copy.
#[cfg(sovra_embed_bundled)]
static VOCAB: &str = include_str!("../assets/model/vocab.txt");
#[cfg(sovra_embed_bundled)]
static TABLE: &[u8] = include_bytes!("../assets/model/embeddings.bin");

/// The offline embedder. Cheap to share: hold it in an `Arc`.
#[derive(Debug)]
pub struct BundledEmbedder {
    vocab: &'static str,
    /// Made for the first text: the word list takes far longer to read than the table,
    /// and Sovra loads the helper before its window opens.
    wordpiece: OnceLock<WordPiece>,
    table: Table,
}

impl BundledEmbedder {
    /// Loads the model compiled into this binary; `None` when the build had no model
    /// (see `cargo xtask fetch-embedder`) or it does not parse.
    pub fn load() -> Option<Self> {
        #[cfg(sovra_embed_bundled)]
        {
            Self::from_parts(VOCAB, TABLE)
        }
        #[cfg(not(sovra_embed_bundled))]
        {
            None
        }
    }

    /// Builds an embedder from a vocabulary (one token per line, in id order) and an
    /// int8 table in the `fetch-embedder` format.
    pub fn from_parts(vocab: &'static str, table: &'static [u8]) -> Option<Self> {
        let table = Table::parse(table)?;
        (table.dim() == DIMENSION).then(|| Self {
            vocab,
            wordpiece: OnceLock::new(),
            table,
        })
    }

    fn wordpiece(&self) -> &WordPiece {
        self.wordpiece.get_or_init(|| WordPiece::new(self.vocab))
    }

    /// One text as a unit vector. Text the model has no words for (another script,
    /// only emoji) gets a direction of its own, so it only matches the same text.
    pub fn embed_text(&self, text: &str) -> Vec<f32> {
        let mut ids = Vec::new();
        let mut scratch = WordPieceScratch::default();
        let mut vector = Vec::with_capacity(self.table.dim());
        self.embed_text_with_scratch(self.wordpiece(), text, &mut ids, &mut scratch, &mut vector);
        vector
    }

    fn embed_text_with_scratch(
        &self,
        wordpiece: &WordPiece,
        text: &str,
        ids: &mut Vec<u32>,
        scratch: &mut WordPieceScratch,
        vector: &mut Vec<f32>,
    ) {
        wordpiece.encode_into(text, LONG_MAX_TOKENS, ids, scratch);
        if ids.is_empty() {
            own_direction_into(text, self.table.dim(), vector);
            return;
        }
        self.table.pool_into(ids, vector);
        if !vector.iter().any(|value| *value != 0.0) {
            own_direction_into(text, self.table.dim(), vector);
        }
    }
}

#[async_trait]
impl TextEmbedder for BundledEmbedder {
    // Static embeddings are symmetric: questions and saved details share one encoder.
    // A lookup and a mean per text, so there is nothing to wait for or hand off.
    async fn embed(&self, input: &[String]) -> Result<Vec<EmbeddingVector>, IndexError> {
        if input.is_empty() {
            return Ok(Vec::new());
        }
        let wordpiece = self.wordpiece();
        let mut ids = Vec::new();
        let mut scratch = WordPieceScratch::default();
        let mut out = Vec::with_capacity(input.len());
        for text in input {
            let mut vector = Vec::with_capacity(self.table.dim());
            self.embed_text_with_scratch(wordpiece, text, &mut ids, &mut scratch, &mut vector);
            out.push(EmbeddingVector::from_unit_norm(vector)?);
        }
        Ok(out)
    }
}

/// A repeatable unit vector chosen by the text alone. Directions picked this way sit
/// about 0.04 from any other vector in 512 dimensions, far under the match floor, so
/// such text is kept and found again by the same words, never by something else.
fn own_direction_into(text: &str, dim: usize, values: &mut Vec<f32>) {
    // FNV-1a over the bytes seeds a SplitMix64 stream; neither needs to be secret.
    let mut state = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    values.clear();
    values.reserve(dim);
    let mut norm_sq = 0.0_f32;
    for _ in 0..dim {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        // The top 16 bits, centred: a value in -1.0..1.0 that is never exactly zero.
        let top = u16::try_from(mixed >> 48).unwrap_or(u16::MAX);
        let value = (f32::from(top) - 32767.5) / 32767.5;
        norm_sq += value * value;
        values.push(value);
    }
    let inv_norm = 1.0_f32 / norm_sq.sqrt().max(1e-12);
    for value in values {
        *value *= inv_norm;
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    use super::*;

    /// Embedding never waits, so one poll finishes it; no async runtime is needed.
    pub(crate) fn finish<F: Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("embedding does not wait"),
        }
    }

    pub(crate) fn cosine(a: &[f32], b: &[f32]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(x, y)| f64::from(*x) * f64::from(*y))
            .sum()
    }

    /// Two known words pointing along different axes, in the bundled model's shape.
    fn toy() -> BundledEmbedder {
        let mut bytes = b"SVE1".to_vec();
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(u32::try_from(DIMENSION).expect("fits").to_le_bytes());
        bytes.extend(1.0_f32.to_le_bytes());
        bytes.extend(1.0_f32.to_le_bytes());
        for axis in [0, 1] {
            let mut row = vec![0_u8; DIMENSION];
            row[axis] = 100;
            bytes.extend(row);
        }
        BundledEmbedder::from_parts("tea\nbicycle\n", Vec::leak(bytes)).expect("toy model parses")
    }

    #[test]
    fn known_words_are_pooled_into_unit_vectors() {
        let embedder = toy();
        let tea = embedder.embed_text("Tea!");
        assert!((tea[0] - 1.0).abs() < 1e-6);
        let both = embedder.embed_text("tea bicycle zebra");
        assert!((both[0] - both[1]).abs() < 1e-6);
        assert!((cosine(&both, &both) - 1.0).abs() < 1e-5);
        let vectors = finish(embedder.embed(&["tea".into(), "bicycle".into()])).expect("embeds");
        assert_eq!(vectors.len(), 2);
        assert_eq!(vectors[0].values().len(), DIMENSION);
        assert!(vectors[0].cosine(&vectors[1]).expect("same size").abs() < 1e-6);
    }

    #[test]
    fn text_without_known_words_only_matches_itself() {
        let embedder = toy();
        let floor = sovra_core::BUILT_IN_SIMILARITY_FLOOR;
        let unknown = ["", "🙂", "مرحبا بالعالم", "zebra", "42", "ZEBRA"];
        let vectors: Vec<_> = unknown
            .iter()
            .map(|text| embedder.embed_text(text))
            .collect();
        for (at, vector) in vectors.iter().enumerate() {
            assert!((cosine(vector, vector) - 1.0).abs() < 1e-5, "unit length");
            assert_eq!(vector, &embedder.embed_text(unknown[at]), "repeatable");
            assert!(cosine(vector, &embedder.embed_text("tea")).abs() < floor);
            for other in &vectors[at + 1..] {
                assert!(cosine(vector, other).abs() < floor);
            }
        }
        // Still a valid vector for the store, which refuses an all-zero one.
        let stored = finish(embedder.embed(&["🙂".into()])).expect("embeds");
        assert_eq!(stored[0].values().len(), DIMENSION);
    }

    #[test]
    fn a_model_of_another_shape_is_refused() {
        let mut bytes = b"SVE1".to_vec();
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(1.0_f32.to_le_bytes());
        bytes.extend([1_u8, 0]);
        assert!(BundledEmbedder::from_parts("tea\n", Vec::leak(bytes)).is_none());
        assert!(BundledEmbedder::from_parts("tea\n", b"not a table").is_none());
    }

    #[test]
    fn keyword_past_token_512_is_included_in_long_chunk_pooling() {
        let embedder = toy();
        let mut long_text = "tea ".repeat(700);
        long_text.push_str("bicycle");
        let long_vec = embedder.embed_text(&long_text);
        let tea_only = embedder.embed_text(&"tea ".repeat(700));
        let query = embedder.embed_text("bicycle");
        assert!(
            cosine(&long_vec, &query) > 0.0,
            "keyword at token #701 must contribute to pooled vector"
        );
        assert!(cosine(&long_vec, &query) > cosine(&tea_only, &query));
    }
}

/// Parity with the Python reference (`model2vec` + `tokenizers`) on golden sentences.
#[cfg(all(test, sovra_embed_bundled))]
mod parity {
    use super::tests::{cosine, finish};
    use super::*;

    #[derive(serde::Deserialize)]
    struct Golden {
        text: String,
        ids: Vec<u32>,
        vector: Vec<f32>,
    }

    fn bundled() -> BundledEmbedder {
        BundledEmbedder::load().expect("bundled model parses")
    }

    #[test]
    fn matches_reference_token_ids_and_vectors() {
        let embedder = bundled();
        let golden: Vec<Golden> =
            serde_json::from_str(include_str!("../tests/golden.json")).expect("fixture");
        for case in golden {
            let ids = embedder.wordpiece().encode(&case.text, MAX_TOKENS);
            assert_eq!(ids, case.ids, "token ids for {:?}", case.text);
            let vector = embedder.table.pool(&ids);
            if case.ids.is_empty() {
                assert!(vector.iter().all(|v| *v == 0.0));
                continue;
            }
            let similarity = cosine(&vector, &case.vector);
            assert!(similarity > 0.999, "{:?}: cosine {similarity}", case.text);
        }
    }

    #[test]
    fn related_sentences_score_higher_than_unrelated_ones() {
        let embedder = bundled();
        let texts = [
            "Lives in Porto",
            "Where does the user live?",
            "Enjoys jazz piano",
        ]
        .map(String::from);
        let vectors = finish(embedder.embed(&texts)).expect("embeds");
        let related = vectors[0].cosine(&vectors[1]).expect("same size");
        let unrelated = vectors[2].cosine(&vectors[1]).expect("same size");
        assert!(related > unrelated, "{related} vs {unrelated}");
        assert_eq!(vectors[0].values().len(), DIMENSION);
    }

    /// Pins `sovra_core::BUILT_IN_SIMILARITY_FLOOR` to this model: small talk stays
    /// below it, and a genuine match with no shared words clears it.
    #[test]
    fn the_match_floor_separates_small_talk_from_real_matches() {
        let embedder = bundled();
        let floor = sovra_core::BUILT_IN_SIMILARITY_FLOOR;
        let similarity =
            |a: &str, b: &str| cosine(&embedder.embed_text(a), &embedder.embed_text(b));
        let facts = [
            "Granddaughter Lily is 7 years old",
            "Prefers short answers",
            "Allergic to peanuts",
            "Has a dog called Biscuit",
        ];
        for chat in [
            "hello",
            "thanks!",
            "how was your day",
            "what's the weather like",
        ] {
            for fact in facts {
                let score = similarity(chat, fact);
                assert!(score < floor, "{chat:?} vs {fact:?}: {score}");
            }
        }
        for (query, fact) in [
            ("can you suggest a snack for me", "Allergic to peanuts"),
            ("my pet is sick what do I do", "Has a dog called Biscuit"),
            ("what should I get Lily for her birthday", facts[0]),
        ] {
            let score = similarity(query, fact);
            assert!(score > floor, "{query:?} vs {fact:?}: {score}");
        }
    }
    #[test]
    fn cv_query_finds_a_resume_without_admitting_a_technical_audit() {
        use sovra_core::file_index::semantic::FolderSearchHelper;
        let embedder = bundled();
        let helper = FolderSearchHelper::BuiltIn {
            model: MODEL_ID.into(),
        };
        let query = embedder.embed_text("my CV");
        let resume = embedder.embed_text("Professional resume. Employment history: software engineer and technical director. Education: Bachelor of Computer Science. Skills, qualifications and career experience.");
        let audit = embedder.embed_text("Certificate of independent technical audit. The Jito analytical software processes financial transactions and produces quantitative reports.");
        let matched = cosine(&query, &resume);
        let unrelated = cosine(&query, &audit);
        assert!(
            helper.admits(matched, matched),
            "CV/resume score: {matched}"
        );
        assert!(
            !helper.admits(unrelated, matched),
            "CV/audit: {unrelated}; CV/resume: {matched}"
        );
    }
}
