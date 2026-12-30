//! The standing profile reaches every private read, and one turn's repeated
//! read is answered without searching again until something changes.

use super::*;
use sovra_core::{
    EpisodeId, EpisodeKind, FactId, MemoryCandidate, MemoryClaim, MemoryExtractedChunk,
    MemoryExtraction, MemoryInput, MemoryJob, MemoryPolicy, NewEpisode, NewFact, RecallQuery,
    RecalledFact,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
struct Store {
    facts: Mutex<Vec<Fact>>,
    sources: Mutex<Vec<Episode>>,
    recalls: AtomicU64,
    profile_reads: AtomicU64,
    revision: AtomicU64,
}

impl Store {
    fn add(&self, id: &str, said: &str, entities: &[&str], note: bool) {
        self.add_in("earlier", id, said, entities, note);
    }

    fn add_in(&self, session: &str, id: &str, said: &str, entities: &[&str], note: bool) {
        let source = Episode {
            id: EpisodeId(format!("episode:{id}")),
            session_id: session.into(),
            kind: if note {
                EpisodeKind::Note
            } else {
                EpisodeKind::UserMessage
            },
            content: said.into(),
            occurred_at: Timestamp(1),
        };
        self.facts.lock().unwrap().push(Fact {
            id: FactId(format!("fact:{id}")),
            content: said.into(),
            entities: entities.iter().map(|&name| name.to_owned()).collect(),
            source: Some(source.id.clone()),
            replaces: None,
            extraction: (!note).then(|| MemoryExtraction {
                model: "fixture".into(),
                evidence: said.into(),
            }),
            created_at: Timestamp(2),
            valid_at: None,
            invalid_at: None,
            expired_at: None,
            stopped_at: None,
        });
        self.sources.lock().unwrap().push(source);
    }
}

#[async_trait::async_trait]
impl MemoryStore for Store {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: true,
            generation: 0,
        })
    }
    async fn memory_revision(&self) -> Result<u64, MemoryError> {
        Ok(self.revision.load(Ordering::SeqCst))
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }
    async fn profile_facts(&self, limit: usize) -> Result<Vec<Fact>, MemoryError> {
        self.profile_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .facts
            .lock()
            .unwrap()
            .iter()
            .filter(|fact| sovra_core::is_about_person(fact))
            .take(limit)
            .cloned()
            .collect())
    }
    async fn memory_episodes(&self, ids: &[EpisodeId]) -> Result<Vec<Episode>, MemoryError> {
        Ok(self
            .sources
            .lock()
            .unwrap()
            .iter()
            .filter(|source| ids.contains(&source.id))
            .cloned()
            .collect())
    }
    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        self.recalls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .facts
            .lock()
            .unwrap()
            .iter()
            .filter(|fact| {
                query
                    .text
                    .as_ref()
                    .is_none_or(|text| fact.content.to_lowercase().contains(&text.to_lowercase()))
            })
            .map(|fact| RecalledFact {
                fact: fact.clone(),
                score: 1.,
            })
            .collect())
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        Ok(None)
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        unreachable!()
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        unreachable!()
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        unreachable!()
    }
    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        unreachable!()
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        unreachable!()
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        unreachable!()
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        unreachable!()
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        unreachable!()
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        unreachable!()
    }
}

fn open(store: &Arc<Store>) -> (Arc<dyn MemoryReader>, MemoryControl) {
    let control = MemoryControl::new();
    control.publish(true, None, false);
    (turn(store, &control), control)
}

/// One chat turn's reader; zero is the "untracked" revision, so start at one.
fn turn(store: &Arc<Store>, control: &MemoryControl) -> Arc<dyn MemoryReader> {
    let _ = store
        .revision
        .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
    let store = store.clone() as Arc<dyn MemoryStore>;
    reader(
        Some(&store),
        control,
        None,
        crate::projects::Viewer::Outside,
    )
    .expect("remembering is on")
}

fn question(text: &str) -> MemorySearch {
    MemorySearch {
        text: text.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn who_the_person_is_arrives_with_every_question_but_not_with_focused_lookups() {
    let store = Arc::new(Store::default());
    store.add("name", "Please call me Sam", &["user"], false);
    store.add("diet", "I am vegetarian", &[], true);
    store.add("mira", "Mira plays the cello", &["Mira"], false);
    let (reader, _control) = open(&store);
    let context = reader
        .search(question("What should I cook tonight?"))
        .await
        .unwrap();
    let profile = context
        .about_you
        .iter()
        .map(|detail| detail.statement.as_str())
        .collect::<Vec<_>>();
    assert_eq!(profile, vec!["I am vegetarian", "Please call me Sam"]);
    assert!(context.memories.is_empty(), "no words matched the question");
    assert!(
        !context
            .background
            .iter()
            .any(|item| profile.contains(&item.statement.as_str())),
        "a profile detail is not repeated as a recent detail"
    );

    let lookups = reader
        .search_batch(vec![question("cello"), question("vegetarian")])
        .await
        .unwrap();
    assert!(lookups.iter().all(|context| context.about_you.is_empty()));
    assert_eq!(lookups[0].memories[0].statement, "Mira plays the cello");
}

#[tokio::test]
async fn a_repeated_question_in_one_turn_reuses_its_evidence_until_details_change() {
    let store = Arc::new(Store::default());
    store.add("name", "Please call me Sam", &["user"], false);
    store.add("tea", "I prefer jasmine tea", &["user"], false);
    let (reader, control) = open(&store);
    let ask = question("Which tea do I prefer?");
    let first = reader.search(ask.clone()).await.unwrap();
    let searches = store.recalls.load(Ordering::SeqCst);
    assert!(searches > 0);
    assert_eq!(first.memories[0].statement, "I prefer jasmine tea");

    // A tool call later in the same turn asks again: nothing is searched twice.
    assert_eq!(reader.search(ask.clone()).await.unwrap(), first);
    assert_eq!(store.recalls.load(Ordering::SeqCst), searches);
    assert_eq!(store.profile_reads.load(Ordering::SeqCst), 1);

    // A different question, or any saved change, reads afresh.
    reader.search(question("tea plans")).await.unwrap();
    assert!(store.recalls.load(Ordering::SeqCst) > searches);
    let searches = store.recalls.load(Ordering::SeqCst);
    reader.search(ask.clone()).await.unwrap();
    assert!(
        store.recalls.load(Ordering::SeqCst) > searches,
        "only the last read is kept"
    );
    let searches = store.recalls.load(Ordering::SeqCst);
    store.facts.lock().unwrap()[1].stopped_at = Some(Timestamp(3));
    store.revision.fetch_add(1, Ordering::SeqCst);
    let after = reader.search(ask.clone()).await.unwrap();
    assert!(store.recalls.load(Ordering::SeqCst) > searches);
    assert!(
        !after
            .memories
            .iter()
            .chain(&after.background)
            .any(|item| item.statement.contains("jasmine"))
            && !after
                .about_you
                .iter()
                .any(|detail| detail.statement.contains("jasmine")),
        "a stopped detail is never served from the earlier read"
    );

    // A pause or a user edit revokes this reader entirely.
    control.invalidate_recall();
    assert_eq!(reader.search(ask).await.unwrap(), MemoryContext::default());
}

#[tokio::test]
async fn later_turns_reuse_who_the_person_is_until_a_detail_changes_or_remembering_pauses() {
    let store = Arc::new(Store::default());
    store.add("name", "Please call me Sam", &["user"], false);
    let (first, control) = open(&store);
    first.search(question("Plan my week")).await.unwrap();
    assert_eq!(store.profile_reads.load(Ordering::SeqCst), 1);

    let next = turn(&store, &control)
        .search(question("Suggest a film"))
        .await
        .unwrap();
    assert_eq!(next.about_you[0].statement, "Please call me Sam");
    assert_eq!(
        store.profile_reads.load(Ordering::SeqCst),
        1,
        "a new question with nothing changed reads no profile again"
    );

    store.add("diet", "I am vegetarian", &[], true);
    store.revision.fetch_add(1, Ordering::SeqCst);
    let changed = turn(&store, &control)
        .search(question("Suggest a film"))
        .await
        .unwrap();
    assert_eq!(store.profile_reads.load(Ordering::SeqCst), 2);
    assert_eq!(changed.about_you[0].statement, "I am vegetarian");

    control.request(false);
    control.request(true);
    control.publish(true, None, false);
    turn(&store, &control)
        .search(question("Suggest a film"))
        .await
        .unwrap();
    assert_eq!(
        store.profile_reads.load(Ordering::SeqCst),
        3,
        "pausing forgets the shared read"
    );
}

/// Kitchen holds `kitchen-chat`; Garden holds `garden-chat`.
fn with_projects(control: &MemoryControl) {
    let mut book = sovra_core::projects::ProjectBook::default();
    for name in ["kitchen", "garden"] {
        book.create(name, name, Timestamp(1)).unwrap();
        book.add_chat(name, &format!("{name}-chat"), Timestamp(1))
            .unwrap();
    }
    control.projects().set(book);
}

#[tokio::test]
async fn what_was_said_in_a_project_is_recalled_only_there() {
    use crate::projects::Viewer;
    let store = Arc::new(Store::default());
    store.add("city", "I live in Porto", &["user"], false);
    // Enough project details to fill every list, were they not held back.
    for number in 0..30 {
        store.add_in(
            "kitchen-chat",
            &format!("tile{number}"),
            &format!("I chose blue tile {number}"),
            &["user"],
            number % 2 == 0,
        );
    }
    let (_, control) = open(&store);
    with_projects(&control);
    let dynamic = store.clone() as Arc<dyn MemoryStore>;
    let ask = |viewer: Viewer| {
        let reader = reader(Some(&dynamic), &control, None, viewer).unwrap();
        async move {
            reader
                .search(question("Which tile did I choose?"))
                .await
                .unwrap()
        }
    };
    for viewer in [
        Viewer::Outside,
        Viewer::Chat("ordinary".into()),
        Viewer::Chat("garden-chat".into()),
    ] {
        let context = ask(viewer.clone()).await;
        let text = serde_json::to_string(&context).unwrap();
        assert!(!text.contains("tile"), "{viewer:?} saw {text}");
        assert_eq!(
            context.about_you[0].statement, "I live in Porto",
            "held-back details do not crowd out what may be shown"
        );
        assert!(
            context.notice.is_none(),
            "nothing hints at what is held back"
        );
    }
    for viewer in [Viewer::Owner, Viewer::Chat("kitchen-chat".into())] {
        let context = ask(viewer).await;
        assert_ne!(context.memories.len(), 0);
    }
}

#[tokio::test]
async fn moving_a_chat_takes_effect_within_the_same_turn() {
    use crate::projects::Viewer;
    let store = Arc::new(Store::default());
    store.add_in(
        "kitchen-chat",
        "oven",
        "The oven is a Neff",
        &["oven"],
        false,
    );
    let (_, control) = open(&store);
    with_projects(&control);
    let dynamic = store.clone() as Arc<dyn MemoryStore>;
    let turn = reader(
        Some(&dynamic),
        &control,
        None,
        Viewer::Chat("kitchen-chat-2".into()),
    )
    .unwrap();
    let ask = question("Which oven?");
    assert_eq!(turn.search(ask.clone()).await.unwrap().memories.len(), 0);
    let mut book = (*control.projects().book().await.unwrap()).clone();
    book.add_chat("kitchen", "kitchen-chat-2", Timestamp(2))
        .unwrap();
    control.projects().set(book);
    assert_eq!(turn.search(ask).await.unwrap().memories.len(), 1);
}
