//! Real bundled model, persisted folder index, and both public search journeys.
#![allow(clippy::unwrap_used, reason = "integration fixtures fail loudly")]

use sovra_core::{
    AgentConfig, BuiltInSearchHelper, Command, Event,
    file_index::{
        FileIndex, IndexCommand, IndexEvent, IndexQuery, IndexedRoot, ScanCancellation,
        ScanObserver,
    },
    knowledge_analysis::{AnalysisOptions, ExploreRequest},
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
struct Observer;
impl ScanObserver for Observer {
    fn cancellation(&self) -> Option<ScanCancellation> {
        None
    }
    fn progress(&self, _: &IndexedRoot) {}
}

async fn wait(client: &sovra_runtime::Client, matches: impl Fn(&Event) -> bool) -> Event {
    tokio::time::timeout(Duration::from_secs(30), async {
        while let Ok(event) = client.events().recv().await {
            if matches(&event) {
                return event;
            }
        }
        panic!("runtime stopped before the requested search finished");
    })
    .await
    .expect("runtime did not finish the requested search")
}

#[tokio::test]
async fn cv_finds_a_profile_in_chat_and_knowledge_without_a_service() {
    let Some(embedder) = sovra_embed::BundledEmbedder::load() else {
        assert!(
            std::env::var_os("SOVRA_REQUIRE_EMBEDDER").is_none(),
            "the real-model check needs the bundled search helper"
        );
        return;
    };
    let fixture = Fixture(std::env::temp_dir().join(format!(
            "sovra-folder-meaning-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    let folder = fixture.0.join("documents");
    std::fs::create_dir_all(&folder).unwrap();
    let profile = "Professional resume. Employment history: software engineer and technical director. Education: Bachelor of Computer Science. Skills, qualifications and career experience.";
    std::fs::write(folder.join("Profile.txt"), profile).unwrap();
    std::fs::write(folder.join("Profile copy.txt"), profile).unwrap();
    std::fs::write(folder.join("Audit.txt"), "Certificate of independent technical audit. The Jito analytical software processes financial transactions and produces quantitative reports.").unwrap();
    // More than one local preparation round. The old service-paced loop took
    // over a minute here, despite every embedding being computed locally.
    for number in 0..300 {
        std::fs::write(
            folder.join(format!("garden-{number}.txt")),
            format!("Garden note {number}. Flowers and trees need sunshine and water."),
        )
        .unwrap();
    }
    let index = Arc::new(sovra_files::LocalFileIndex::new(fixture.0.join("index")));
    let root = index.add_root(&folder).unwrap();
    index.set_auto_refresh(&root.id, false).unwrap();
    index.scan(&root.id, &Observer).unwrap();
    let query = IndexQuery {
        text: "my CV".into(),
        roots: vec![],
        path_prefix: None,
        limit: 6,
    };
    assert!(
        index.search(&query).unwrap().is_empty(),
        "fixture must require meaning search"
    );
    let client = sovra_runtime::start_with_services(
        "test",
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            index: Some(index),
            search_helper: Some(BuiltInSearchHelper {
                model: sovra_embed::MODEL_ID.into(),
                embedder: Arc::new(embedder),
            }),
            ..Default::default()
        },
    )
    .unwrap();
    wait(
        &client,
        |event| matches!(event, Event::FileIndex(IndexEvent::Semantic(statuses)) if statuses.iter().any(|s| s.total == 303 && s.embedded == 303 && s.message.is_none())),
    ).await;
    client
        .send(Command::FileIndex(IndexCommand::Search {
            request_id: 1,
            query,
        }))
        .unwrap();
    let Event::FileIndex(IndexEvent::Results { passages, .. }) = wait(&client, |event| {
        matches!(
            event,
            Event::FileIndex(IndexEvent::Results { request_id: 1, .. })
        )
    })
    .await
    else {
        panic!("folder search failed");
    };
    if passages.is_empty() {
        let notice = wait(&client, |event| {
            matches!(
                event,
                Event::FileIndex(IndexEvent::SearchNotice { request_id: 1, .. })
            )
        })
        .await;
        panic!("The profile was missed: {notice:?}");
    }
    assert_eq!(passages.len(), 1, "{passages:?}");
    assert!(passages[0].path.starts_with("Profile"));
    client
        .send(Command::Explore(ExploreRequest {
            id: 2,
            query: "my CV".into(),
            options: AnalysisOptions::default(),
        }))
        .unwrap();
    let Event::Explored {
        result: Ok(report), ..
    } = wait(&client, |event| {
        matches!(event, Event::Explored { request_id: 2, .. })
    })
    .await
    else {
        panic!("knowledge search failed");
    };
    assert_eq!(report.readings.len(), 1, "{report:?}");
    assert!(
        report.readings[0]
            .excerpt
            .wording
            .contains("Professional resume")
    );
    client.send(Command::Shutdown).unwrap();
    wait(&client, |event| matches!(event, Event::Stopped)).await;
}
