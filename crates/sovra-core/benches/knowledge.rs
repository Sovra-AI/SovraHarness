//! Benchmarks for knowledge retrieval, hybrid fusion, graph ranking, query terms, and secret scanning.
//!
//! Run with `cargo bench -p sovra-core --bench knowledge`.

use divan::{Bencher, black_box};
use sovra_core::file_index::semantic::{EmbeddingVector, dot_le_blob_normalized};
use sovra_core::secrets_scan::redact_secrets;
use sovra_core::{
    EpisodeId, Fact, FactId, MemorySearch, Timestamp, fuse_hybrid, score_related_ppr,
};

fn main() {
    divan::main();
}

const PROSE_BLOCK: &str = r#"{"section":"notes","title":"Quarterly planning","summary":"Sovra keeps your notes, files and chats on this computer. It answers questions, drafts letters, plans trips and explains documents in plain words while keeping credentials out of indexed text. Please check api_docs, service_name, authorization notes, and passive reminders before publishing.","url":"https://example.com/docs/knowledge-system/overview?page=2","checksum":"07609e5bd33aad37900b3fd62f4ec96f6daec88ca4d46b9d8b928bfababf6ea0"}
"#;

fn make_normalized_blobs(dim: usize, count: usize) -> (Vec<f32>, Vec<Vec<u8>>) {
    #[allow(clippy::cast_precision_loss, reason = "bench indices fit in f32")]
    let query = EmbeddingVector::new((0..dim).map(|d| ((d as f32) * 0.13 + 0.1).sin()).collect())
        .expect("valid query vector")
        .values()
        .to_vec();
    let blobs = (0..count)
        .map(|i| {
            #[allow(clippy::cast_precision_loss, reason = "bench indices fit in f32")]
            let vec = EmbeddingVector::new(
                (0..dim)
                    .map(|d| (((i * 17 + d * 31) as f32) * 0.017).cos())
                    .collect(),
            )
            .expect("valid doc vector");
            let mut blob = Vec::with_capacity(dim * 4);
            for &v in vec.values() {
                blob.extend_from_slice(&v.to_le_bytes());
            }
            blob
        })
        .collect();
    (query, blobs)
}

#[divan::bench]
fn dot_le_blob_normalized_512d_10k(bencher: Bencher) {
    let (query, blobs) = make_normalized_blobs(512, 10_000);
    bencher.bench(|| {
        let mut sum = 0.0_f32;
        for blob in &blobs {
            if let Some(score) = dot_le_blob_normalized(black_box(&query), black_box(blob)) {
                sum += score;
            }
        }
        black_box(sum)
    });
}

#[divan::bench]
fn dot_le_blob_normalized_768d_10k(bencher: Bencher) {
    let (query, blobs) = make_normalized_blobs(768, 10_000);
    bencher.bench(|| {
        let mut sum = 0.0_f32;
        for blob in &blobs {
            if let Some(score) = dot_le_blob_normalized(black_box(&query), black_box(blob)) {
                sum += score;
            }
        }
        black_box(sum)
    });
}

fn make_fact(idx: usize, entities: Vec<String>, source: Option<usize>, created_at: i64) -> Fact {
    Fact {
        id: FactId(format!("fact:{idx:04}")),
        content: format!("Recorded detail number {idx} for planning and review."),
        entities,
        source: source.map(|s| EpisodeId(format!("ep:{s:03}"))),
        replaces: None,
        extraction: None,
        created_at: Timestamp(created_at),
        valid_at: None,
        invalid_at: None,
        expired_at: None,
        stopped_at: None,
    }
}

fn make_hybrid_inputs() -> (Vec<Vec<Fact>>, Vec<(Fact, f64)>, Timestamp) {
    let day = 86_400_000_i64;
    let now = Timestamp(120 * day);
    let pool: Vec<Fact> = (0..120)
        .map(|i| {
            make_fact(
                i,
                vec![format!("Entity{}", i % 12), "user".into()],
                Some(i % 20),
                (120 - (i64::try_from(i).expect("small index") % 90)) * day,
            )
        })
        .collect();
    let lex_legs = vec![
        pool[0..40].to_vec(),
        pool[20..60].to_vec(),
        pool[10..50].to_vec(),
        pool[30..70].to_vec(),
    ];
    let sem_hits = pool[15..95]
        .iter()
        .enumerate()
        .map(|(rank, fact)| {
            #[allow(clippy::cast_precision_loss, reason = "rank fits in f64")]
            let score = 0.95 - (rank as f64) * 0.008;
            (fact.clone(), score)
        })
        .collect();
    (lex_legs, sem_hits, now)
}

#[divan::bench]
fn fuse_hybrid_nl(bencher: Bencher) {
    let (lex_legs, sem_hits, now) = make_hybrid_inputs();
    let query = "What snacks and walking notes did we plan for the Lisbon trip?";
    bencher
        .with_inputs(|| (lex_legs.clone(), sem_hits.clone()))
        .bench_values(|(lex, sem)| {
            fuse_hybrid(lex, sem, black_box(query), black_box(now), false, 24).len()
        });
}

#[divan::bench]
fn fuse_hybrid_identifier(bencher: Bencher) {
    let (lex_legs, sem_hits, now) = make_hybrid_inputs();
    let query = "ERR_4092 timeout inside `syncWorker::flush_batch` for node-17";
    bencher
        .with_inputs(|| (lex_legs.clone(), sem_hits.clone()))
        .bench_values(|(lex, sem)| {
            fuse_hybrid(lex, sem, black_box(query), black_box(now), false, 24).len()
        });
}

#[divan::bench]
fn score_related_ppr_64(bencher: Bencher) {
    let entities = [
        "Mira",
        "Nora",
        "Lisbon",
        "Reykjavik",
        "ProjectA",
        "ProjectB",
        "Budget",
        "Schedule",
        "Travel",
        "Coffee",
        "Archive",
        "Release",
    ];
    let facts: Vec<Fact> = (0..64)
        .map(|i| {
            let e1 = entities[i % entities.len()].to_owned();
            let e2 = entities[(i * 5 + 3) % entities.len()].to_owned();
            let e3 = entities[(i * 7 + 1) % entities.len()].to_owned();
            make_fact(
                i,
                vec!["user".into(), e1, e2, e3],
                Some(i % 12),
                i64::try_from(i).expect("small index") * 1_000,
            )
        })
        .collect();
    let seeds = &facts[..6];
    let candidates = &facts[6..];
    bencher.bench(|| score_related_ppr(black_box(seeds), black_box(candidates), 0.85, 2).len());
}

#[divan::bench]
fn memory_search_terms_long(bencher: Bencher) {
    let search = MemorySearch {
        text: "Please help me find the detailed itinerary notes pour le voyage dans Lisbon und über Reykjavik con reserva BH-4092 para el equipo de Investigación en 2026 مع ملاحظات حول الميزانية والتخطيط".into(),
        ..MemorySearch::default()
    };
    bencher.bench(|| black_box(&search).terms().len());
}

fn repeat_to_size(block: &str, target_bytes: usize) -> String {
    let mut out = String::with_capacity(target_bytes + block.len());
    while out.len() < target_bytes {
        out.push_str(block);
    }
    out
}

#[divan::bench]
fn secrets_scan_clean_4kb(bencher: Bencher) {
    let text = repeat_to_size(PROSE_BLOCK, 4 * 1024);
    bencher.bench(|| redact_secrets(black_box(&text)).count);
}

#[divan::bench]
fn secrets_scan_clean_64kb(bencher: Bencher) {
    let text = repeat_to_size(PROSE_BLOCK, 64 * 1024);
    bencher.bench(|| redact_secrets(black_box(&text)).count);
}

#[divan::bench]
fn secrets_scan_with_secrets_4kb(bencher: Bencher) {
    let mut text = repeat_to_size(PROSE_BLOCK, 3 * 1024);
    text.push_str("\naws_key=AKIAIOSFODNN7ABCDEFG\n");
    text.push_str("gh=ghp_1234567890abcdefghijklmnop\n");
    text.push_str("slack=xoxb-1234567890-1234567890-abcdefghij\n");
    text.push_str("token=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4ifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c\n");
    text.push_str(r#"{"api_key": "rT9!kL2#mN5$pQ8%vX1&zB4"}"#);
    text.push('\n');
    while text.len() < 4 * 1024 {
        text.push_str(PROSE_BLOCK);
    }
    bencher.bench(|| redact_secrets(black_box(&text)).count);
}
