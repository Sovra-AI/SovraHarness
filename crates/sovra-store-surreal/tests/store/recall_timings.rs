//! Opt-in timing of each storage read one chat turn makes, on disk, without model calls.

use super::*;
use sovra_core::MemorySearch;
use std::time::Instant;

const WORDS: &[&str] = &[
    "garden", "piano", "invoice", "marathon", "recipe", "holiday", "budget", "dentist", "novel",
    "bicycle", "meeting", "painting", "allergy", "birthday", "mortgage", "podcast", "sailing",
    "homework", "pottery", "commute",
];

/// Facts and their sources go through the public storage port directly; the
/// extraction pipeline is timed elsewhere and needs no model here.
async fn seed(store: &SurrealStore, from: usize, to: usize) {
    for index in from..to {
        let topic = WORDS[index % WORDS.len()];
        let other = WORDS[(index / WORDS.len()) % WORDS.len()];
        let quote =
            format!("My {topic} plan number {index} involves {other} with Colleague{index}");
        let source = store
            .record_episode(episode(
                &format!("chat-{}", index / 20),
                &quote,
                1_000 + i64::try_from(index).unwrap(),
            ))
            .await
            .unwrap();
        let colleague = format!("Colleague{index}");
        let mut detail = fact(
            &format!("User's {topic} plan {index} involves {other}"),
            &["user", &colleague],
            None,
        );
        detail.source = Some(source);
        store.save_fact(detail).await.unwrap();
    }
}

fn summary(mut samples: Vec<u128>) -> serde_json::Value {
    samples.sort_unstable();
    serde_json::json!({"p50_us": samples[samples.len() / 2], "max_us": samples[samples.len() - 1]})
}

#[tokio::test]
#[ignore = "writes synthetic disk memory; set SOVRA_RECALL_TIMINGS_OUTPUT to a fresh directory"]
#[expect(
    clippy::disallowed_methods,
    reason = "opt-in test reads its explicit report destination once"
)]
async fn recall_step_timings() {
    let output = std::path::PathBuf::from(
        std::env::var("SOVRA_RECALL_TIMINGS_OUTPUT")
            .expect("set a new report directory outside the checkout"),
    );
    assert!(!output.exists());
    std::fs::create_dir_all(&output).unwrap();
    let store = SurrealStore::open(StoreConfig::on_disk(output.join("memory")))
        .await
        .unwrap();
    let mut stages = Vec::new();
    let mut seeded = 0;
    for size in [200, 2_000] {
        seed(&store, seeded, size).await;
        seeded = size;
        let now = Timestamp(9_000_000);
        let search = MemorySearch {
            text: "What did I decide about my garden budget and the piano recipe holiday?".into(),
            ..Default::default()
        };
        let mut timings = std::collections::BTreeMap::<&str, Vec<u128>>::new();
        for _ in 0..15 {
            let mut time = |name: &'static str, started: Instant| {
                timings
                    .entry(name)
                    .or_default()
                    .push(started.elapsed().as_micros());
            };
            let started = Instant::now();
            store.memory_policy().await.unwrap();
            time("policy", started);
            let started = Instant::now();
            store.memory_revision().await.unwrap();
            time("revision", started);
            let started = Instant::now();
            let hits = store
                .recall(search.query("garden".into(), now))
                .await
                .unwrap();
            time("one_word", started);
            let started = Instant::now();
            for term in search.terms() {
                store.recall(search.query(term, now)).await.unwrap();
            }
            time("every_word_in_turn", started);
            let started = Instant::now();
            store
                .recall(search.background_query(now).unwrap())
                .await
                .unwrap();
            time("recent_background", started);
            let started = Instant::now();
            store
                .profile_facts(sovra_core::MAX_PROFILE_CANDIDATES)
                .await
                .unwrap();
            time("about_you", started);
            let started = Instant::now();
            store
                .search_memory_sources(search.clone(), now)
                .await
                .unwrap();
            time("sources", started);
            let ids = hits
                .iter()
                .filter_map(|hit| hit.fact.source.clone())
                .collect::<Vec<_>>();
            let started = Instant::now();
            store.memory_episodes(&ids).await.unwrap();
            time("evidence", started);
            let mut entity = RecallQuery::recent(8);
            entity.entity = Some("Colleague7".into());
            let started = Instant::now();
            store.recall(entity).await.unwrap();
            time("related_entity", started);
        }
        stages.push(serde_json::json!({"facts": size, "steps": timings
            .into_iter()
            .map(|(name, samples)| (name, summary(samples)))
            .collect::<std::collections::BTreeMap<_, _>>()}));
    }
    let report =
        serde_json::json!({"suite":"recall-step-timings-v1","engine":"SurrealKV","stages":stages});
    std::fs::write(
        output.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}
