//! Public-corpus diagnostic of the real source admission and lexical retrieval paths.
//! Labels only score returned IDs; neither answers nor labels enter the index.

use super::*;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sovra_core::{MemoryContext, MemoryInput, MemorySearch};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::time::Instant;

fn recall(expected: &BTreeSet<String>, returned: &[String], k: usize) -> Option<f64> {
    if expected.is_empty() {
        return None;
    }
    let found: BTreeSet<_> = returned.iter().take(k).collect();
    #[expect(clippy::cast_precision_loss, reason = "bounded corpus counts")]
    Some(expected.iter().filter(|id| found.contains(id)).count() as f64 / expected.len() as f64)
}

#[test]
fn recall_counts_distinct_evidence_and_leaves_unsupported_cases_unscored() {
    let expected = BTreeSet::from(["a".into(), "b".into()]);
    let returned = vec!["a".into(), "a".into(), "c".into(), "b".into()];
    assert_eq!(recall(&expected, &returned, 3), Some(0.5));
    assert_eq!(recall(&expected, &returned, 4), Some(1.0));
    assert_eq!(recall(&BTreeSet::new(), &returned, 4), None);
}

#[tokio::test]
#[ignore = "public corpus diagnostic; prepare with tests/evaluations/prepare_longmemeval.py"]
#[expect(
    clippy::disallowed_methods,
    reason = "explicit opt-in fixture paths, no app configuration"
)]
async fn longmemeval_source_retrieval_measurements() {
    let input = std::env::var("SOVRA_RETRIEVAL_EVAL_INPUT").expect("prepared fixture path");
    let output = std::env::var("SOVRA_RETRIEVAL_EVAL_OUTPUT").expect("fresh report file");
    assert!(!std::path::Path::new(&output).exists());
    let bytes = std::fs::read(input).unwrap();
    let mut fixture_hash = String::new();
    for byte in Sha256::digest(&bytes) {
        write!(fixture_hash, "{byte:02x}").unwrap();
    }
    let fixture: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(fixture["suite"], "longmemeval-s-user-source-v1");
    assert_eq!(
        fixture["upstream_sha256"],
        "d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442"
    );
    let mut report = json!({"suite":fixture["suite"], "status":"running",
        "upstream":fixture["upstream"], "revision":fixture["revision"],
        "upstream_sha256":fixture["upstream_sha256"],
        "fixture_sha256":fixture_hash,
        "selection":fixture["selection"], "scope":fixture["scope"],
        "engine":"SurrealDB / mem://", "model_calls":0,
        "limitations":["Source-ID recall does not establish that a bounded quote contains the answer.",
            "Assistant evidence is excluded because imported transcripts have no certified input lineage.",
            "Empty user turns cannot be admitted; their source keys are reported separately and must not be labeled evidence.",
            "Abstention cases report retrieval counts, not answer correctness.",
            "All upstream history is retained, including sessions dated after the question; no inferred temporal filter is applied.",
            "Latency excludes runtime scheduling, disk IO, embeddings and generation."],
        "cases":[]});
    std::fs::write(&output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
        let mut ids = BTreeMap::new();
        let mut empty_sources = Vec::new();
        let started = Instant::now();
        for source in case["sources"].as_array().unwrap() {
            let key = source["key"].as_str().unwrap();
            if source["text"].as_str().unwrap().trim().is_empty() {
                empty_sources.push(key);
                continue;
            }
            let id = store
                .enqueue_memory(MemoryInput {
                    key: key.into(),
                    episode: NewEpisode {
                        session_id: source["session"].as_str().unwrap().into(),
                        kind: EpisodeKind::UserMessage,
                        content: source["text"].as_str().unwrap().into(),
                        occurred_at: Timestamp(source["time"].as_i64().unwrap()),
                    },
                })
                .await
                .unwrap();
            ids.insert(id.0, key.to_owned());
        }
        let capture_us = started.elapsed().as_micros();
        let expected: BTreeSet<String> = case["expected_source_keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect();
        let query = MemorySearch {
            text: case["query"].as_str().unwrap().into(),
            ..Default::default()
        };
        // Import time is now; historical recorded-time filters would hide the freshly
        // admitted benchmark corpus. Event dates remain the upstream session dates.
        let started = Instant::now();
        let hits = store
            .search_memory_sources(query.clone(), Timestamp(i64::MAX))
            .await
            .unwrap();
        let search_us = started.elapsed().as_micros();
        let returned: Vec<String> = hits
            .iter()
            .map(|hit| ids[&hit.source_id.0].clone())
            .collect();
        let mut context = MemoryContext::default();
        for hit in hits {
            context.push_source(hit);
        }
        let injected: Vec<String> = context
            .sources
            .iter()
            .map(|hit| ids[&hit.source_id.0].clone())
            .collect();
        assert!(expected.iter().all(|key| ids.values().any(|id| id == key)));
        let abstention = case["category"] == "abstention";
        let scores = if abstention {
            json!(null)
        } else {
            json!({
            "recall_at_1":recall(&expected,&returned,1),
            "recall_at_4":recall(&expected,&returned,4),
            "recall_at_12":recall(&expected,&returned,12),
            "context_source_recall":recall(&expected,&injected,injected.len())})
        };
        report["cases"].as_array_mut().unwrap().push(json!({
            "id":case["id"], "category":case["category"],
            "sources":ids.len(), "capture_us":capture_us, "search_us":search_us,
            "expected_sources":expected.len(),
            "excluded_empty_source_keys":empty_sources,
            "excluded_assistant_evidence":case["excluded_assistant_evidence"],
            "returned_source_keys":returned, "expected_source_keys":expected,
            "context_source_keys":injected,
            "sources_after_question":case["sources"].as_array().unwrap().iter()
                .filter(|source| source["time"].as_i64().unwrap() > case["time"].as_i64().unwrap()).count(),
            "search_terms":query.terms(), "scores":scores}));
        std::fs::write(&output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
    report["status"] = json!("complete");
    std::fs::write(output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}

#[allow(
    clippy::cast_precision_loss,
    reason = "small evaluation counts fit in f64"
)]
fn reciprocal_rank(expected: &BTreeSet<String>, returned: &[String]) -> f64 {
    returned
        .iter()
        .position(|id| expected.contains(id))
        .map_or(0.0, |idx| 1.0 / ((idx + 1) as f64))
}

#[allow(
    clippy::cast_precision_loss,
    reason = "small evaluation counts fit in f64"
)]
fn ndcg_at_k(expected: &BTreeSet<String>, returned: &[String], k: usize) -> f64 {
    if expected.is_empty() {
        return 0.0;
    }
    let dcg: f64 = returned
        .iter()
        .take(k)
        .enumerate()
        .filter(|(_, id)| expected.contains(*id))
        .map(|(idx, _)| 1.0 / ((idx + 2) as f64).log2())
        .sum();
    let ideal_hits = expected.len().min(k);
    let idcg: f64 = (0..ideal_hits)
        .map(|idx| 1.0 / ((idx + 2) as f64).log2())
        .sum();
    if idcg == 0.0 { 0.0 } else { dcg / idcg }
}

/// Real embedded `SurrealDB` evaluation suite covering hybrid lexical+semantic
/// fusion, bi-temporal validity, abstention, stemmed snippet centering,
/// case-insensitive entity normalization, and sparse-entity semantic recall.
#[allow(clippy::too_many_arguments, reason = "test helper")]
async fn add(
    store: &SurrealStore,
    setting: &sovra_core::MemorySemanticSetting,
    policy: sovra_core::MemoryPolicy,
    key: &str,
    content: &str,
    entities: &[&str],
    occurred_at: i64,
    valid_at: i64,
    replaces: Option<sovra_core::FactId>,
    vec: [f32; 4],
) -> sovra_core::FactId {
    use sovra_core::{MemoryVector, file_index::semantic::EmbeddingVector};
    let ep = store
        .enqueue_memory(MemoryInput {
            key: key.into(),
            episode: NewEpisode {
                session_id: "eval-chat".into(),
                kind: EpisodeKind::UserMessage,
                content: content.into(),
                occurred_at: Timestamp(occurred_at),
            },
        })
        .await
        .expect("enqueue eval episode");
    let mut nf = fact(content, entities, None);
    nf.source = Some(ep);
    nf.valid_at = Some(Timestamp(valid_at));
    nf.replaces = replaces;
    let fid = store.save_fact(nf).await.expect("save eval fact");
    store
        .commit_memory_vectors(
            setting,
            policy,
            vec![MemoryVector {
                fact_id: fid.clone(),
                vector: EmbeddingVector::new(vec.to_vec()).expect("valid eval vector"),
            }],
        )
        .await
        .expect("commit eval vector");
    fid
}

#[tokio::test]
async fn hybrid_retrieval_evaluation_meets_quality_thresholds() {
    use sovra_core::{MemorySearchHelper, file_index::semantic::EmbeddingVector, fuse_hybrid};

    let store = open_store().await;
    let helper = MemorySearchHelper::BuiltIn {
        model: "eval-embed@1".into(),
    };
    let setting = store
        .configure_memory_semantics(Some(helper))
        .await
        .unwrap()
        .setting
        .unwrap();
    let policy = store.memory_policy().await.unwrap();

    // Check additive revision split.
    let rev_before = store.memory_revision().await.unwrap();
    let revoc_before = store.memory_revocation_revision().await.unwrap();

    // Dimension 0 = food/snacks, Dim 1 = gardening, Dim 2 = travel/city, Dim 3 = distractors.
    let peanut = add(
        &store,
        &setting,
        policy,
        "peanut",
        "I have a severe peanut allergy so I carry almonds instead.",
        &["user"],
        10,
        10,
        None,
        [0.98, 0.05, 0.05, 0.0],
    )
    .await;
    assert!(store.memory_revision().await.unwrap() > rev_before);
    assert_eq!(
        store.memory_revocation_revision().await.unwrap(),
        revoc_before,
        "additive fact write must not increment revocation_revision"
    );

    let filler = "Daily routine notes without anything relevant. ".repeat(45);
    let garden_text = format!("{filler} We expanded the vegetable garden behind the shed.");
    let garden = add(
        &store,
        &setting,
        policy,
        "garden",
        &garden_text,
        &["Garden"],
        20,
        20,
        None,
        [0.05, 0.98, 0.05, 0.0],
    )
    .await;
    // Case-insensitive entity normalization preserves original display name "Garden".
    let garden_tool = add(
        &store,
        &setting,
        policy,
        "garden_tool",
        "I keep the brass trowel beside the garden bench.",
        &["garden"],
        25,
        25,
        None,
        [0.05, 0.92, 0.05, 0.0],
    )
    .await;
    let old_city = add(
        &store,
        &setting,
        policy,
        "old_city",
        "I live in Rome.",
        &["user"],
        30,
        30,
        None,
        [0.0, 0.05, 0.96, 0.0],
    )
    .await;
    // Superseding a fact DOES advance revocation_revision.
    let new_city = add(
        &store,
        &setting,
        policy,
        "new_city",
        "I moved to Lisbon.",
        &["user"],
        40,
        40,
        Some(old_city.clone()),
        [0.0, 0.05, 0.99, 0.0],
    )
    .await;
    assert!(store.memory_revocation_revision().await.unwrap() > revoc_before);

    // Add lexical-only distractors that share generic words ("snack", "trip", "carry", "notes").
    for i in 0..5 {
        add(
            &store,
            &setting,
            policy,
            &format!("noise_{i}"),
            &format!("Quick notes about packing a light snack pouch number {i} for the weekend."),
            &["user"],
            50 + i,
            50 + i,
            None,
            [0.0, 0.0, 0.0, 1.0],
        )
        .await;
    }

    // Use `i64::MAX` as `now` (matching `tests/store/semantic.rs`) because `save_fact`
    // stamps `created_at` with wall-clock milliseconds while fixture `valid_at` values are small.
    let now = Timestamp(i64::MAX);
    let mut mrr_sum = 0.0;
    let mut recall4_sum = 0.0;
    let mut ndcg10_sum = 0.0;
    let mut scored_cases = 0usize;

    // Case 1: semantic-only conceptual query ("safe snack?") should rank peanut #1 despite 5 lexical distractors.
    {
        let query = MemorySearch {
            text: "What snack is safe to carry?".into(),
            ..Default::default()
        };
        let lex_legs = {
            let mut legs = Vec::new();
            for term in query.terms() {
                let hits = store.recall(query.query(term, now)).await.unwrap();
                legs.push(hits.into_iter().map(|h| h.fact).collect());
            }
            legs
        };
        let sem_hits = store
            .semantic_memories(
                &setting,
                &EmbeddingVector::new(vec![0.99, 0.0, 0.0, 0.0]).unwrap(),
                query.clone(),
                now,
            )
            .await
            .unwrap()
            .into_iter()
            .map(|h| (h.fact, h.similarity))
            .collect();
        let fused = fuse_hybrid(lex_legs, sem_hits, &query.text, now, false, 10);
        let returned: Vec<String> = fused.into_iter().map(|r| r.fact.id.0).collect();
        let expected = BTreeSet::from([peanut.0.clone()]);
        mrr_sum += reciprocal_rank(&expected, &returned);
        recall4_sum += recall(&expected, &returned, 4).unwrap();
        ndcg10_sum += ndcg_at_k(&expected, &returned, 10);
        scored_cases += 1;
    }

    // Case 2: stemmed source snippet query ("gardening") matches "garden" and centers past byte 1500.
    {
        let query = MemorySearch {
            text: "gardening".into(),
            ..Default::default()
        };
        let sources = store.search_memory_sources(query, now).await.unwrap();
        let garden_src = sources
            .iter()
            .find(|s| s.quote.contains("vegetable garden"))
            .expect("stemmed source should match 'garden'");
        assert!(
            garden_src.start > 1500,
            "snippet should center near match, got start={}",
            garden_src.start
        );
        let returned: Vec<String> = store
            .semantic_memories(
                &setting,
                &EmbeddingVector::new(vec![0.0, 0.99, 0.0, 0.0]).unwrap(),
                MemorySearch {
                    text: "gardening".into(),
                    entity: Some("Garden".into()),
                    ..Default::default()
                },
                now,
            )
            .await
            .unwrap()
            .into_iter()
            .map(|h| h.fact.id.0)
            .collect();
        let expected = BTreeSet::from([garden.0.clone()]);
        mrr_sum += reciprocal_rank(&expected, &returned);
        recall4_sum += recall(&expected, &returned, 4).unwrap();
        ndcg10_sum += ndcg_at_k(&expected, &returned, 10);
        scored_cases += 1;
        // Also ensure the lower-cased entity fact still exists and was stored cleanly.
        assert!(store.memory_fact(&garden_tool).await.unwrap().is_current());
    }

    // Case 3: bi-temporal current belief vs historical belief.
    {
        let current_city = store
            .semantic_memories(
                &setting,
                &EmbeddingVector::new(vec![0.0, 0.0, 1.0, 0.0]).unwrap(),
                MemorySearch {
                    text: "Where do I live?".into(),
                    ..Default::default()
                },
                now,
            )
            .await
            .unwrap();
        let returned_cur: Vec<String> = current_city.into_iter().map(|h| h.fact.id.0).collect();
        assert!(!returned_cur.contains(&old_city.0));
        let expected_cur = BTreeSet::from([new_city.0.clone()]);
        mrr_sum += reciprocal_rank(&expected_cur, &returned_cur);
        recall4_sum += recall(&expected_cur, &returned_cur, 4).unwrap();
        ndcg10_sum += ndcg_at_k(&expected_cur, &returned_cur, 10);
        scored_cases += 1;

        // Historical lookup at valid_at=35 returns the old belief (Rome), not Lisbon.
        let past_city = store
            .recall(
                MemorySearch {
                    text: "Rome".into(),
                    valid_at: Some(Timestamp(35)),
                    ..Default::default()
                }
                .query("Rome".into(), now),
            )
            .await
            .unwrap();
        assert!(past_city.iter().any(|h| h.fact.id == old_city));
    }

    // Abstention cases: irrelevant queries must return 0 hits (0% false positives).
    let abstention_queries = [
        "quantum entanglement superconductivity",
        "submarine periscope calibration",
        "glacier crevasse telemetry",
    ];
    let mut abstention_false_positives = 0usize;
    for q in abstention_queries {
        let search = MemorySearch {
            text: q.into(),
            ..Default::default()
        };
        let mut lex_hits = Vec::new();
        for term in search.terms() {
            lex_hits.extend(store.recall(search.query(term, now)).await.unwrap());
        }
        let src_hits = store.search_memory_sources(search, now).await.unwrap();
        if !lex_hits.is_empty() || !src_hits.is_empty() {
            abstention_false_positives += 1;
        }
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "small evaluation counts fit in f64"
    )]
    let n = scored_cases as f64;
    let mrr = mrr_sum / n;
    let recall4 = recall4_sum / n;
    let ndcg10 = ndcg10_sum / n;
    #[allow(
        clippy::cast_precision_loss,
        reason = "small evaluation counts fit in f64"
    )]
    let abstention_fp_rate = abstention_false_positives as f64 / abstention_queries.len() as f64;

    assert!(mrr >= 0.90, "expected MRR >= 0.90, got {mrr:.3}");
    assert!(
        recall4 >= 0.95,
        "expected Recall@4 >= 0.95, got {recall4:.3}"
    );
    assert!(ndcg10 >= 0.90, "expected NDCG@10 >= 0.90, got {ndcg10:.3}");
    assert_eq!(
        abstention_fp_rate, 0.0,
        "expected 0% abstention false-positive rate, got {abstention_fp_rate:.3}"
    );
}
