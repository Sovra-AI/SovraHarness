//! Training from what is marked "OK to train on", driven through the Client:
//! marks set from the UI's commands, read back, trained on and written out for
//! a computer pool.

use std::{collections::BTreeMap, path::Path, sync::Mutex};

use sovra_core::{
    Episode, EpisodeId, Fact, FactId, MemoryCandidate, MemoryClaim, MemoryError,
    MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryListQuery, MemoryPage, MemoryPolicy,
    MemoryStore, NewEpisode, NewFact, RecallQuery, RecalledFact, Timestamp,
    artifacts::{Artifact, ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind},
    chat_group::{FromGroup, SeenBy},
    file_index::{
        FileIndex, IndexChanges, IndexCommand, IndexError, IndexEvent, IndexPassage, IndexProgress,
        IndexQuery, IndexStatus, IndexWatch, IndexedRoot, PassageRef, ScanObserver, ScanOptions,
    },
    group::GroupId,
    training::{KnowledgeOrigin, POOL_SET_FOLDER, SourceKind},
};

use super::*;
use crate::training::knowledge::MarkedKnowledge;

/// Two folders with fixed text; only the mark changes.
#[derive(Debug)]
struct Folders {
    roots: Mutex<Vec<IndexedRoot>>,
    texts: BTreeMap<String, Vec<String>>,
}

impl Folders {
    fn new(folders: &[(&str, bool, &[&str])]) -> Self {
        Self {
            roots: Mutex::new(
                folders
                    .iter()
                    .map(|(name, marked, _)| IndexedRoot {
                        id: (*name).into(),
                        path: format!("/home/me/{name}").into(),
                        status: IndexStatus::Ready,
                        progress: IndexProgress::default(),
                        issues: vec![],
                        completed_at: Some(1),
                        auto_refresh: false,
                        scan_options: ScanOptions::default(),
                        train_ok: *marked,
                    })
                    .collect(),
            ),
            texts: folders
                .iter()
                .map(|(name, _, texts)| {
                    (
                        (*name).to_owned(),
                        texts.iter().map(|text| (*text).to_owned()).collect(),
                    )
                })
                .collect(),
        }
    }
}

impl FileIndex for Folders {
    fn list(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        Ok(self.roots.lock().unwrap().clone())
    }
    fn recover(&self) -> Result<(), IndexError> {
        Ok(())
    }
    fn add_root(&self, _: &Path) -> Result<IndexedRoot, IndexError> {
        Err(IndexError("Not in this test.".into()))
    }
    fn scan(&self, _: &str, _: &dyn ScanObserver) -> Result<IndexedRoot, IndexError> {
        Err(IndexError("Not in this test.".into()))
    }
    fn set_auto_refresh(&self, _: &str, _: bool) -> Result<(), IndexError> {
        Ok(())
    }
    fn set_train_ok(&self, root_id: &str, enabled: bool) -> Result<(), IndexError> {
        let mut roots = self.roots.lock().unwrap();
        let root = roots
            .iter_mut()
            .find(|root| root.id == root_id)
            .ok_or_else(|| IndexError("No such folder.".into()))?;
        root.train_ok = enabled;
        Ok(())
    }
    fn training_size(&self, root_id: &str) -> Result<u64, IndexError> {
        Ok(self
            .texts
            .get(root_id)
            .map_or(0, |texts| texts.iter().map(|text| text.len() as u64).sum()))
    }
    fn training_text(&self, root_id: &str, max_bytes: usize) -> Result<Vec<String>, IndexError> {
        let mut left = max_bytes;
        let mut out = Vec::new();
        for text in self.texts.get(root_id).into_iter().flatten() {
            if left == 0 {
                break;
            }
            let taken = &text[..text.floor_char_boundary(left)];
            left -= taken.len();
            out.push(taken.to_owned());
        }
        Ok(out)
    }
    fn watch(
        &self,
        _: &IndexedRoot,
        _: Arc<dyn IndexChanges>,
    ) -> Result<Box<dyn IndexWatch>, IndexError> {
        Err(IndexError("Not in this test.".into()))
    }
    fn remove(&self, _: &str) -> Result<(), IndexError> {
        Ok(())
    }
    fn search(&self, _: &IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        Ok(Vec::new())
    }
    fn read(&self, _: &PassageRef) -> Result<IndexPassage, IndexError> {
        Err(IndexError("Not in this test.".into()))
    }
    fn catalogue(
        &self,
        _: &sovra_core::file_index::CatalogQuery,
    ) -> Result<sovra_core::file_index::CatalogPage, IndexError> {
        Err(IndexError("Not in this test.".into()))
    }
    fn history(
        &self,
        _: &sovra_core::file_index::FileHistoryQuery,
    ) -> Result<sovra_core::file_index::FileHistory, IndexError> {
        Err(IndexError("Not in this test.".into()))
    }
    fn read_history(
        &self,
        _: &sovra_core::file_index::HistoryPassageRef,
    ) -> Result<sovra_core::file_index::HistoricalPassage, IndexError> {
        Err(IndexError("Not in this test.".into()))
    }
}

/// Saved work and About you details.
#[derive(Default)]
struct Memory {
    artifacts: Mutex<Vec<Artifact>>,
    facts: Vec<Fact>,
}

fn unused() -> MemoryError {
    MemoryError::Backend("unused in the training knowledge test".into())
}

#[async_trait::async_trait]
impl MemoryStore for Memory {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: false,
            generation: 0,
        })
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }
    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        Err(unused())
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        Ok(None)
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        Ok(Vec::new())
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        Err(unused())
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        Err(unused())
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        Err(unused())
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        Err(unused())
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }
    /// Two facts a page, so paging is exercised.
    async fn list_memories(&self, query: MemoryListQuery) -> Result<MemoryPage, MemoryError> {
        let start = query
            .before
            .as_ref()
            .and_then(|cursor| self.facts.iter().position(|fact| fact.id == cursor.id))
            .map_or(0, |index| index + 1);
        let facts: Vec<Fact> = self.facts.iter().skip(start).take(2).cloned().collect();
        let next = (start + facts.len() < self.facts.len()).then(|| sovra_core::MemoryCursor {
            created_at: facts.last().expect("a full page").created_at,
            id: facts.last().expect("a full page").id.clone(),
        });
        Ok(MemoryPage {
            facts,
            next,
            ..MemoryPage::default()
        })
    }
    async fn save_artifact(&self, artifact: &Artifact) -> Result<(), MemoryError> {
        let mut saved = self.artifacts.lock().unwrap();
        saved.retain(|existing| existing.id != artifact.id);
        saved.push(artifact.clone());
        Ok(())
    }
    async fn list_artifacts(&self) -> Result<Vec<Artifact>, MemoryError> {
        Ok(self.artifacts.lock().unwrap().clone())
    }
    /// No projects.
    async fn list_records(&self, _: &str, _: usize, _: usize) -> Result<Vec<String>, MemoryError> {
        Ok(Vec::new())
    }
}

fn artifact(id: &str, title: &str, kind: ArtifactKind, content: &str, marked: bool) -> Artifact {
    let mut artifact = Artifact::from_draft(
        id.into(),
        ArtifactDraft {
            title: title.into(),
            kind,
            language: String::new(),
            content: content.into(),
            source: sovra_core::artifacts::ArtifactSource::default(),
        },
        Timestamp(i64::from(id.as_bytes()[0])),
    );
    artifact.train_ok = marked;
    artifact
}

fn fact(id: &str, content: &str, stopped: bool) -> Fact {
    Fact {
        id: FactId(id.into()),
        content: content.into(),
        entities: Vec::new(),
        source: None,
        replaces: None,
        extraction: None,
        created_at: Timestamp(1),
        valid_at: None,
        invalid_at: None,
        expired_at: None,
        stopped_at: stopped.then_some(Timestamp(2)),
    }
}

const RECIPE: &str = "Tomato soup: soften an onion, add tomatoes, simmer and blend.";
const TAXES: &str = "Tax reference 99-1234, paid in April.";
const LETTER: &str = "Dear Ann, the roses are out and the basil is doing well.";
const PICTURE: &str = "<svg xmlns='http://www.w3.org/2000/svg'></svg>";
const DRAFT: &str = "An unmarked draft that must never be used for training.";

fn memory() -> Arc<Memory> {
    Arc::new(Memory {
        artifacts: Mutex::new(vec![
            artifact(
                "a-letter",
                "Letter to Ann",
                ArtifactKind::Document,
                LETTER,
                false,
            ),
            // An older copy may carry the mark on a kind that cannot have it.
            artifact(
                "b-picture",
                "Garden picture",
                ArtifactKind::Picture,
                PICTURE,
                true,
            ),
            artifact("c-draft", "Draft", ArtifactKind::Note, DRAFT, false),
        ]),
        facts: vec![
            fact("f1", "I grow basil on the kitchen window.", false),
            fact("f2", "I used to live in Leeds.", true),
            fact("f3", "My sister Ann lives in York.", false),
        ],
    })
}

fn folders() -> Arc<Folders> {
    Arc::new(Folders::new(&[
        ("recipes", false, &[RECIPE]),
        ("taxes", false, &[TAXES]),
    ]))
}

fn reader(memory: &Arc<Memory>, folders: &Arc<Folders>, personal: bool) -> MarkedKnowledge {
    let (events, _) = async_channel::unbounded();
    MarkedKnowledge {
        index: Some(folders.clone()),
        artifacts: crate::artifacts::ArtifactRuntime::new(
            Some(memory.clone()),
            events,
            std::env::temp_dir(),
            None,
        ),
        memory: Some(memory.clone()),
        projects: crate::projects::ProjectGate::default(),
        personal: Some(Arc::new(AtomicBool::new(personal))),
    }
}

#[tokio::test]
async fn only_marked_places_are_read_and_about_you_follows_its_one_mark() {
    let memory = memory();
    let folders = folders();
    let (nothing, _) = (reader(&memory, &folders, false).read(4096, None).await).unwrap();
    assert_eq!(nothing.text, "");
    assert!(!nothing.overview.usable());

    folders.set_train_ok("recipes", true).unwrap();
    memory.artifacts.lock().unwrap()[0].train_ok = true;
    let (set, _) = (reader(&memory, &folders, false).read(4096, None).await).unwrap();
    assert!(set.text.contains(RECIPE) && set.text.contains(LETTER));
    for never in [TAXES, PICTURE, DRAFT, "basil on the kitchen"] {
        assert!(!set.text.contains(never), "{never} must not be used");
    }
    let names: Vec<_> = set
        .overview
        .sources
        .iter()
        .map(|source| (source.origin, source.name.as_str()))
        .collect();
    assert!(names.contains(&(KnowledgeOrigin::Folder, "recipes")));
    assert!(names.contains(&(KnowledgeOrigin::SavedWork, "Letter to Ann")));
    assert_eq!(names.len(), 2);

    let (with_you, _) = (reader(&memory, &folders, true).read(4096, None).await).unwrap();
    // Every current detail, across pages; a stopped one never.
    assert!(
        with_you
            .text
            .contains("I grow basil on the kitchen window.")
    );
    assert!(with_you.text.contains("My sister Ann lives in York."));
    assert!(!with_you.text.contains("Leeds"));
    assert_eq!(with_you.overview.source_count(), 3);
}

/// A reply that Sovra wrote from a group's notes is saved with that group's mark.
#[tokio::test]
async fn saved_work_with_a_groups_words_trains_only_with_that_group() {
    const FAMILY: GroupId = GroupId([1; 32]);
    const WORK: GroupId = GroupId([2; 32]);
    const ROTA: &str = "The night rota: Priya on Monday, Omar on Tuesday, Lin on Friday.";
    let everyone = |group| FromGroup {
        group,
        seen_by: SeenBy::Everyone,
    };
    let memory = memory();
    {
        let mut saved = memory.artifacts.lock().unwrap();
        saved[0].train_ok = true;
        let mut rota = artifact("d-rota", "Rota", ArtifactKind::Document, ROTA, true);
        rota.source.mark_from(Some(everyone(WORK)));
        saved.push(rota);
    }
    let folders = folders();
    let reader = || reader(&memory, &folders, false);
    // On this computer all of it may be used, and the model keeps whose words it has.
    let (alone, marks) = reader().read(4096, None).await.unwrap();
    assert!(alone.text.contains(ROTA) && alone.text.contains(LETTER));
    assert_eq!(marks.left_out, 0);
    assert!(marks.words_of.may_go_to(WORK) && !marks.words_of.may_go_to(FAMILY));
    let (at_work, marks) = reader().read(4096, Some(WORK)).await.unwrap();
    assert!(at_work.text.contains(ROTA) && marks.left_out == 0);
    // Pieces of the text go to the family's computers.
    let (at_home, marks) = reader().read(4096, Some(FAMILY)).await.unwrap();
    assert!(!at_home.text.contains(ROTA) && at_home.text.contains(LETTER));
    assert_eq!(marks.left_out, 1);
    assert!(marks.words_of.is_empty());
    // Seen by the person alone, it goes to nobody else, not even in that group.
    memory.artifacts.lock().unwrap()[3]
        .source
        .mark_from(Some(everyone(WORK).read_by_the_person()));
    let (at_work, marks) = reader().read(4096, Some(WORK)).await.unwrap();
    assert!(!at_work.text.contains(ROTA));
    assert_eq!(marks.left_out, 1);
}

/// What a group shared with a project is a file in the project's own folder, and that
/// folder can be marked like any other.
#[tokio::test]
async fn a_projects_folder_trains_only_with_the_group_of_that_project() {
    const FAMILY: GroupId = GroupId([1; 32]);
    const WORK: GroupId = GroupId([2; 32]);
    let folders = folders();
    folders.set_train_ok("recipes", true).unwrap();
    folders.set_train_ok("taxes", true).unwrap();
    let mut projects = sovra_core::projects::ProjectBook::default();
    projects.create("tax", "Taxes", Timestamp(1)).unwrap();
    let mut projects = projects.all().to_vec();
    projects[0].home = Some("/home/me/taxes".into());
    (projects[0].shared_places).push(sovra_core::projects::SharedPlace::new(
        WORK,
        sovra_core::group::Space::Group,
        "tax",
    ));
    let reader = reader(&memory(), &folders, false);
    (reader.projects).set(sovra_core::projects::ProjectBook::new(projects));

    let (alone, marks) = reader.read(4096, None).await.unwrap();
    assert!(alone.text.contains(TAXES) && alone.text.contains(RECIPE));
    assert!(marks.words_of.may_go_to(WORK) && !marks.words_of.may_go_to(FAMILY));
    let (at_work, marks) = reader.read(4096, Some(WORK)).await.unwrap();
    assert!(at_work.text.contains(TAXES) && marks.left_out == 0);
    let (at_home, marks) = reader.read(4096, Some(FAMILY)).await.unwrap();
    assert!(!at_home.text.contains(TAXES) && at_home.text.contains(RECIPE));
    assert_eq!(marks.left_out, 1);
}

#[tokio::test]
async fn a_big_folder_is_read_only_as_far_as_its_fair_share() {
    let memory = memory();
    memory.artifacts.lock().unwrap()[0].train_ok = true;
    let big = "Bread: knead, rest, bake. ".repeat(400);
    let folders = Arc::new(Folders::new(&[("baking", true, &[big.as_str()])]));
    let (set, _) = (reader(&memory, &folders, false).read(600, None).await).unwrap();
    assert!(set.text.len() <= 600);
    assert!(
        set.text.contains(LETTER),
        "the small place keeps all of its text"
    );
    assert!(set.overview.trimmed);
}

#[tokio::test]
async fn marks_set_from_the_page_decide_what_trains_and_what_the_pool_gets() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    let memory = memory();
    let folders = folders();
    let store = memory.clone();
    let factory: crate::MemoryFactory =
        Box::new(move || Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) }));
    let client = crate::start_with_services(
        "test",
        AgentConfig::default(),
        crate::RuntimeServices {
            training: Some(TrainingConfig {
                engine: Arc::new(Engine::new(2)),
                directory: root.clone(),
                outlets: None,
                tuner: None,
            }),
            memory: Some(factory),
            index: Some(folders.clone()),
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap();

    send(&client, TrainingCommand::CheckKnowledge);
    let empty = state(&client, |state| {
        (state.knowledge.is_some() && !state.knowledge_busy) || state.error.is_some()
    })
    .await;
    assert_eq!(empty.error, None);
    assert!(!empty.knowledge.unwrap().usable());

    // A run on nothing marked is refused in words, and nothing is created.
    let mut marked_plan = plan(20);
    marked_plan.source = TrainingSource::Knowledge;
    start(&client, marked_plan.clone());
    let refused = state(&client, |state| state.error.is_some()).await;
    assert!(refused.error.unwrap().contains("OK to train on"));
    assert!(refused.plan.is_none());

    client
        .send(Command::FileIndex(IndexCommand::SetTrainOk {
            root_id: "recipes".into(),
            enabled: true,
        }))
        .unwrap();
    client
        .send(Command::Artifacts(ArtifactCommand::SetTrainOk {
            id: "a-letter".into(),
            enabled: true,
        }))
        .unwrap();
    client
        .send(Command::Artifacts(ArtifactCommand::SetTrainOk {
            id: "b-picture".into(),
            enabled: true,
        }))
        .unwrap();
    let (mut folder_marked, mut letter_marked, mut picture_refused) = (false, false, false);
    tokio::time::timeout(DEADLINE, async {
        while !(folder_marked && letter_marked && picture_refused) {
            match client.events().recv().await.unwrap() {
                Event::FileIndex(IndexEvent::Roots(roots)) => {
                    folder_marked |= roots
                        .iter()
                        .any(|root| root.id == "recipes" && root.train_ok);
                }
                Event::Artifacts(ArtifactEvent::Saved(artifact)) => {
                    letter_marked |= artifact.id == "a-letter" && artifact.train_ok;
                }
                Event::Artifacts(ArtifactEvent::Error(message)) => {
                    picture_refused |= message.contains("Only written work");
                }
                _ => {}
            }
        }
    })
    .await
    .expect("marks deadline");
    assert!(
        memory
            .artifacts
            .lock()
            .unwrap()
            .iter()
            .any(|artifact| artifact.id == "a-letter" && artifact.train_ok)
    );

    send(&client, TrainingCommand::CheckKnowledge);
    let checked = state(&client, |state| {
        !state.knowledge_busy
            && state
                .knowledge
                .as_ref()
                .is_some_and(sovra_core::training::KnowledgeOverview::usable)
    })
    .await;
    let overview = checked.knowledge.unwrap();
    assert_eq!(overview.source_count(), 2);

    start(&client, marked_plan);
    let running = state(&client, |state| state.plan.is_some()).await;
    let source = running.plan.unwrap().source;
    assert_eq!(source.kind, SourceKind::Knowledge);
    assert_eq!(source.bytes, overview.bytes);
    send(&client, TrainingCommand::Stop);
    state(&client, |state| !state.phase.busy()).await;

    send(&client, TrainingCommand::PrepareForPool);
    let prepared = state(&client, |state| state.pool_set.is_some()).await;
    let pool = prepared.pool_set.unwrap();
    assert_eq!(pool.parts, 1);
    let folder = root.join(POOL_SET_FOLDER);
    assert_eq!(pool.folder, folder.display().to_string());
    let text = std::fs::read_to_string(folder.join("part-0001.txt")).unwrap();
    assert!(text.contains(RECIPE) && text.contains(LETTER));
    assert!(!text.contains(TAXES) && !text.contains(DRAFT) && !text.contains(PICTURE));
    stop(client).await;
}
