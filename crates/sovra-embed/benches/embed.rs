//! Divan benchmarks for `sovra-embed` tokenisation, pooling, and batch embedding.
//!
//! Run with `cargo bench -p sovra-embed --bench embed`.

use divan::{Bencher, black_box};
use sovra_embed::BundledEmbedder;

fn main() {
    divan::main();
}

const SHORT_QUERY: &str = "where did we keep the passport renewal notes";

const FACT: &str = "Granddaughter Lily turns seven next April, loves painting watercolours \
at the kitchen table, and prefers chocolate cake without peanuts or almonds.";

const CHUNK_PARA: &str = "Sovra keeps your notes, files and conversations on this computer. \
It answers questions, drafts letters, plans trips and explains documents in plain words, \
while remembering the preferences that matter to you so you do not have to repeat yourself. \
When you search a folder for a phrase such as a passport renewal, a tax receipt, or a lease \
agreement, the built-in search helper turns each passage into a compact vector offline. ";

fn make_chunk(repeats: usize) -> String {
    CHUNK_PARA.repeat(repeats)
}

fn make_batch() -> Vec<String> {
    (0..8)
        .map(|i| format!("Section {i}: {}", make_chunk(4)))
        .collect()
}

/// Cold initialization: loading the bundled model and building `WordPiece` on first embed.
#[divan::bench(sample_count = 10)]
fn wordpiece_cold_init(bencher: Bencher) {
    bencher.bench(|| {
        if let Some(embedder) = BundledEmbedder::load() {
            black_box(embedder.embed_text(black_box(SHORT_QUERY)));
        }
    });
}

/// Warm embedder on a short 6-10 word query.
#[divan::bench]
fn embed_short_query(bencher: Bencher) {
    let embedder = BundledEmbedder::load();
    if let Some(embedder) = &embedder {
        black_box(embedder.embed_text("warmup"));
    }
    bencher.bench(|| {
        if let Some(embedder) = &embedder {
            black_box(embedder.embed_text(black_box(SHORT_QUERY)));
        }
    });
}

/// Warm embedder on a ~25 word memory fact.
#[divan::bench]
fn embed_fact(bencher: Bencher) {
    let embedder = BundledEmbedder::load();
    if let Some(embedder) = &embedder {
        black_box(embedder.embed_text("warmup"));
    }
    bencher.bench(|| {
        if let Some(embedder) = &embedder {
            black_box(embedder.embed_text(black_box(FACT)));
        }
    });
}

/// Warm embedder on a ~450 token chunk.
#[divan::bench]
fn embed_chunk_512(bencher: Bencher) {
    let embedder = BundledEmbedder::load();
    let chunk = make_chunk(6);
    if let Some(embedder) = &embedder {
        black_box(embedder.embed_text("warmup"));
    }
    bencher.bench(|| {
        if let Some(embedder) = &embedder {
            black_box(embedder.embed_text(black_box(&chunk)));
        }
    });
}

/// Warm embedder on a ~1,800 token chunk.
#[divan::bench]
fn embed_long_chunk_2048(bencher: Bencher) {
    let embedder = BundledEmbedder::load();
    let chunk = make_chunk(24);
    if let Some(embedder) = &embedder {
        black_box(embedder.embed_text("warmup"));
    }
    bencher.bench(|| {
        if let Some(embedder) = &embedder {
            black_box(embedder.embed_text(black_box(&chunk)));
        }
    });
}

/// Warm embedder on a batch of 8 realistic chunks via `embed_text`.
#[divan::bench]
fn embed_batch_8_chunks(bencher: Bencher) {
    let embedder = BundledEmbedder::load();
    let batch = make_batch();
    if let Some(embedder) = &embedder {
        black_box(embedder.embed_text("warmup"));
    }
    bencher.bench(|| {
        if let Some(embedder) = &embedder {
            let mut total = 0.0_f32;
            for chunk in &batch {
                let vector = embedder.embed_text(black_box(chunk));
                if let Some(&first) = vector.first() {
                    total += first;
                }
            }
            black_box(total);
        }
    });
}
