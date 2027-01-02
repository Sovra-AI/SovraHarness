//! Knowledge for a paired phone, through the real Client and remote actor.
//! Nothing here stands in for a window: what the computer says comes from the
//! stores alone, and what a phone changes is seen through the Client's events.
use super::*;
use sovra_core::{
    EpisodeId, Fact, FactId, MemoryConnection, MemoryConnectionReason, MemoryCorrection,
    MemoryError, MemoryEvent, MemoryListQuery, MemoryNeighborhood, MemoryNote, MemoryOverview,
    MemoryPage, MemoryReviewResult, MemorySearch, MemorySourceEvidence, MemorySourceMetadata,
    MemorySourceOrigin, MemorySourceRecord, MemorySourceScope, Timestamp,
    chat_history::ChatThread,
    connections::ConnectionsState,
    file_index::{
        CatalogPage, CatalogQuery, FileHistory, FileHistoryQuery, FileIndex, HistoricalPassage,
        HistoryPassageRef, IndexChanges, IndexError, IndexEvent, IndexPassage, IndexProgress,
        IndexQuery, IndexStatus, IndexWatch, IndexedRoot, PassageRef, ScanCancellation,
        ScanObserver, ScanOptions,
        automatic::{AutomaticIndex, DiscoveryOverview, FindingPage, FindingQuery},
        graph::{
            FileKnowledge, GraphDraft, GraphEvidence, GraphOrigin, GraphPage, GraphQuery,
            KnowledgeProposal, ProposalState,
        },
    },
    knowledge_analysis::FindingKind,
    models::ModelEvent,
    people::{Handle, PeopleBook, Person, Reach},
    projects::ProjectCommand,
    remote_control::{DataQuery, KnowledgePart, PhoneKnowledgeChange},
};
use std::{path::Path, sync::Mutex};

/// The record every detail of this computer came from.
const SAID: &str = "episode:1";

fn fact(id: &str, text: &str, at: i64) -> Fact {
    Fact {
        id: FactId(id.into()),
        content: text.into(),
        entities: vec![],
        source: Some(EpisodeId(SAID.into())),
        replaces: None,
        extraction: None,
        created_at: Timestamp(at),
        valid_at: None,
        invalid_at: None,
        expired_at: None,
        stopped_at: None,
    }
}

#[derive(Default)]
struct Details {
    facts: Mutex<Vec<Fact>>,
    broken: AtomicBool,
    chat_deleted: AtomicBool,
    no_projects: AtomicBool,
}

impl Details {
    fn one() -> Arc<Self> {
        let details = Self::default();
        details
            .facts
            .lock()
            .unwrap()
            .push(fact("fact:1", "Mia's birthday is 4 May", 1_000));
        Arc::new(details)
    }

    fn add(&self, text: &str, replaces: Option<FactId>) -> FactId {
        let mut facts = self.facts.lock().unwrap();
        let number = facts.len() + 1;
        let mut new = fact(
            &format!("fact:{number}"),
            text,
            1_000 * i64::try_from(number).unwrap(),
        );
        new.replaces = replaces;
        let id = new.id.clone();
        facts.push(new);
        id
    }
}

#[async_trait::async_trait]
impl MemoryStore for Details {
    async fn list_memories(&self, query: MemoryListQuery) -> Result<MemoryPage, MemoryError> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(MemoryError::Backend("disk image is malformed".into()));
        }
        let facts = self.facts.lock().unwrap();
        let current = facts.iter().filter(|fact| fact.is_current()).count();
        let mut found: Vec<Fact> = facts
            .iter()
            .filter(|fact| query.include_history || fact.is_current())
            .filter(|fact| {
                fact.content
                    .to_lowercase()
                    .contains(&query.search.to_lowercase())
            })
            .cloned()
            .collect();
        found.reverse();
        found.truncate(query.limit);
        Ok(MemoryPage {
            facts: found,
            overview: query.with_overview.then(|| MemoryOverview {
                current,
                history: facts.len() - current,
                ..MemoryOverview::default()
            }),
            ..MemoryPage::default()
        })
    }
    async fn memory_fact(&self, id: &FactId) -> Result<Fact, MemoryError> {
        self.facts
            .lock()
            .unwrap()
            .iter()
            .find(|fact| fact.id == *id)
            .cloned()
            .ok_or_else(|| MemoryError::NotFound(id.0.clone()))
    }
    async fn memory_connections(&self, id: &FactId) -> Result<MemoryNeighborhood, MemoryError> {
        let facts = self.facts.lock().unwrap();
        Ok(MemoryNeighborhood {
            connections: facts
                .iter()
                .filter(|fact| fact.replaces.as_ref() == Some(id))
                .map(|fact| MemoryConnection {
                    fact: fact.clone(),
                    reason: MemoryConnectionReason::NewerVersion,
                })
                .collect(),
            has_more: false,
        })
    }
    async fn correct_memory(&self, correction: MemoryCorrection) -> Result<FactId, MemoryError> {
        for fact in self.facts.lock().unwrap().iter_mut() {
            if fact.id == correction.target {
                if !fact.is_current() {
                    return Err(MemoryError::InvalidInput("no longer current".into()));
                }
                fact.expired_at = Some(Timestamp(9_000));
            }
        }
        Ok(self.add(&correction.text, Some(correction.target)))
    }
    async fn remember_note(&self, note: MemoryNote) -> Result<FactId, MemoryError> {
        Ok(self.add(&note.text, None))
    }
    async fn remove_memory(&self, _: &FactId, at: Timestamp) -> Result<(), MemoryError> {
        for fact in self.facts.lock().unwrap().iter_mut() {
            fact.stopped_at = Some(at);
        }
        Ok(())
    }
    async fn review_memory_source(
        &self,
        id: &EpisodeId,
    ) -> Result<MemorySourceRecord, MemoryError> {
        Ok(MemorySourceRecord {
            episode: self.episode(id).await?,
            metadata: MemorySourceMetadata {
                origin: MemorySourceOrigin::UserStatement,
                ..MemorySourceMetadata::default()
            },
        })
    }
    async fn search_memory_sources(
        &self,
        _: MemorySearch,
        _: Timestamp,
    ) -> Result<Vec<MemorySourceEvidence>, MemoryError> {
        let quote = "Mia turns 30 on 4 May.".to_owned();
        Ok(vec![MemorySourceEvidence {
            citation: "S1".into(),
            source_id: EpisodeId(SAID.into()),
            version: 1,
            origin: MemorySourceOrigin::UserStatement,
            scope: MemorySourceScope::Private,
            conversation: "chat-1".into(),
            source_time: Timestamp(900),
            start: 0,
            end: quote.len(),
            quote,
            support_changed: false,
        }])
    }
    async fn chat_thread(&self, session: &str) -> Result<Option<ChatThread>, MemoryError> {
        if self.chat_deleted.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let mut chat = ChatThread::new(session, Timestamp(1));
        chat.title = "Birthday plans".into();
        Ok(Some(chat))
    }
    async fn list_records(&self, _: &str, _: usize, _: usize) -> Result<Vec<String>, MemoryError> {
        if self.no_projects.load(Ordering::SeqCst) {
            return unused_memory();
        }
        Ok(vec![])
    }
    async fn save_record(
        &self,
        _: &sovra_core::records::RecordRow,
        _: u64,
    ) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn load_connections(&self) -> Result<Option<ConnectionsState>, MemoryError> {
        Ok(Some(ConnectionsState {
            people: PeopleBook {
                people: vec![Person {
                    id: "person-1".into(),
                    name: "Mia Ito".into(),
                    handles: vec![Handle {
                        reach: Reach::Email,
                        key: "mia@example.com".into(),
                        label: "mia@example.com".into(),
                    }],
                }],
                next_id: 2,
                ..PeopleBook::default()
            },
            ..ConnectionsState::default()
        }))
    }
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<sovra_core::MemoryPolicy, MemoryError> {
        Ok(sovra_core::MemoryPolicy {
            enabled: true,
            generation: 0,
        })
    }
    async fn set_memory_enabled(
        &self,
        enabled: bool,
    ) -> Result<sovra_core::MemoryPolicy, MemoryError> {
        Ok(sovra_core::MemoryPolicy {
            enabled,
            generation: 0,
        })
    }
    async fn enqueue_memory(&self, _: sovra_core::MemoryInput) -> Result<EpisodeId, MemoryError> {
        unused_memory()
    }
    async fn claim_memory(
        &self,
        _: Timestamp,
    ) -> Result<Option<sovra_core::MemoryClaim>, MemoryError> {
        Ok(None)
    }
    async fn save_memory_extraction(
        &self,
        _: &sovra_core::MemoryClaim,
        _: &sovra_core::MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        unused_memory()
    }
    async fn complete_memory(
        &self,
        _: &sovra_core::MemoryClaim,
        _: Vec<sovra_core::MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        unused_memory()
    }
    async fn fail_memory(
        &self,
        _: &sovra_core::MemoryClaim,
        _: &str,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        unused_memory()
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<sovra_core::MemoryJob, MemoryError> {
        unused_memory()
    }
    async fn record_episode(&self, _: sovra_core::NewEpisode) -> Result<EpisodeId, MemoryError> {
        unused_memory()
    }
    async fn episode(&self, id: &EpisodeId) -> Result<sovra_core::Episode, MemoryError> {
        if id.0 != SAID {
            return Err(MemoryError::NotFound(id.0.clone()));
        }
        Ok(sovra_core::Episode {
            id: id.clone(),
            session_id: "chat-1".into(),
            kind: sovra_core::EpisodeKind::UserMessage,
            content: "Mia turns 30 on 4 May.".into(),
            occurred_at: Timestamp(900),
        })
    }
    async fn recent_episodes(
        &self,
        _: &str,
        _: usize,
    ) -> Result<Vec<sovra_core::Episode>, MemoryError> {
        unused_memory()
    }
    async fn save_fact(&self, _: sovra_core::NewFact) -> Result<FactId, MemoryError> {
        unused_memory()
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        unused_memory()
    }
    async fn recall(
        &self,
        _: sovra_core::RecallQuery,
    ) -> Result<Vec<sovra_core::RecalledFact>, MemoryError> {
        Ok(vec![])
    }
}

/// One connected folder that is read when asked, until somebody stops it.
#[derive(Debug)]
struct Disk {
    roots: Mutex<Vec<IndexedRoot>>,
    asked: Mutex<Vec<KnowledgeProposal>>,
    /// Questions whose file changed since: saying yes to them fails.
    outdated: Vec<u64>,
}

fn passage(folder: &str) -> IndexPassage {
    IndexPassage {
        reference: PassageRef {
            root_id: folder.into(),
            file_id: "f".into(),
            version_id: "v".into(),
            ordinal: 0,
        },
        path: "people/contacts.md".into(),
        text: format!("Source: people/contacts.md\n\nMia Ito, from {folder}."),
        start_line: 1,
        end_line: 2,
        mime_type: "text/markdown".into(),
        note: None,
        observed_at: 1,
        modified_at: None,
    }
}

fn question(id: u64, folder: &str) -> KnowledgeProposal {
    KnowledgeProposal {
        id,
        state: ProposalState::Pending,
        created_at: 1,
        reviewed_at: None,
        origin: GraphOrigin {
            session_id: "s".into(),
            invocation_id: "i".into(),
            agent: "helper".into(),
        },
        draft: GraphDraft {
            title: format!("Question {id} about {folder}"),
            evidence: vec![],
            entities: vec![],
            relations: vec![],
        },
        sources: vec![passage(folder)],
        existing_entities: vec![],
        replaced_relations: vec![],
        required_roots: vec![folder.into()],
    }
}

impl Disk {
    fn new(asked: Vec<KnowledgeProposal>) -> Arc<Self> {
        Arc::new(Self {
            roots: Mutex::new(vec![IndexedRoot {
                id: "root-1".into(),
                path: "/home/mia/Recipes".into(),
                status: IndexStatus::Ready,
                progress: IndexProgress {
                    indexed: 128,
                    ..IndexProgress::default()
                },
                issues: vec![],
                completed_at: Some(1_800_000_000),
                auto_refresh: false,
                scan_options: ScanOptions::default(),
                train_ok: false,
            }]),
            asked: Mutex::new(asked),
            outdated: vec![13],
        })
    }
    fn root(&self) -> IndexedRoot {
        self.roots.lock().unwrap()[0].clone()
    }
}

impl AutomaticIndex for Disk {
    fn advance(&self, _: &sovra_core::LocalZone) -> Result<bool, IndexError> {
        Ok(false)
    }
    fn search(&self, _: &FindingQuery) -> Result<FindingPage, IndexError> {
        Ok(FindingPage::default())
    }
    fn overview(&self, _: Option<u64>) -> Result<Option<DiscoveryOverview>, IndexError> {
        Ok(Some(DiscoveryOverview {
            counts: vec![(FindingKind::Relation, 41)],
            ..DiscoveryOverview::default()
        }))
    }
}

impl FileKnowledge for Disk {
    fn propose(&self, _: &GraphDraft, _: &GraphOrigin) -> Result<KnowledgeProposal, IndexError> {
        Err(IndexError("not used by this test".into()))
    }
    fn pending(&self) -> Result<Vec<KnowledgeProposal>, IndexError> {
        // The real store hands out the newest eight.
        let mut asked = self.asked.lock().unwrap().clone();
        asked.reverse();
        asked.truncate(8);
        Ok(asked)
    }
    fn decide(&self, id: u64, approve: bool) -> Result<KnowledgeProposal, IndexError> {
        if approve && self.outdated.contains(&id) {
            return Err(IndexError(
                "The file this came from has changed since.".into(),
            ));
        }
        let mut asked = self.asked.lock().unwrap();
        let index = asked
            .iter()
            .position(|asked| asked.id == id)
            .ok_or_else(|| IndexError("This was answered already.".into()))?;
        Ok(asked.remove(index))
    }
    fn query(&self, _: &GraphQuery) -> Result<GraphPage, IndexError> {
        Ok(GraphPage {
            entities: vec![],
            relations: vec![],
            sources: vec![],
            truncated: false,
            next: None,
        })
    }
    fn evidence(&self, _: u64) -> Result<GraphEvidence, IndexError> {
        Err(IndexError("not used by this test".into()))
    }
}

impl FileIndex for Disk {
    fn knowledge(&self) -> Option<&dyn FileKnowledge> {
        Some(self)
    }
    fn automatic(&self) -> Option<&dyn AutomaticIndex> {
        Some(self)
    }
    fn list(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        Ok(self.roots.lock().unwrap().clone())
    }
    fn recover(&self) -> Result<(), IndexError> {
        Ok(())
    }
    fn add_root(&self, _: &Path) -> Result<IndexedRoot, IndexError> {
        panic!("a phone never adds a folder")
    }
    fn remove(&self, _: &str) -> Result<(), IndexError> {
        panic!("a phone never removes a folder")
    }
    fn scan(&self, _: &str, observer: &dyn ScanObserver) -> Result<IndexedRoot, IndexError> {
        let mut root = self.root();
        root.status = IndexStatus::Scanning;
        self.roots.lock().unwrap()[0] = root.clone();
        observer.progress(&root);
        let (cancel, cancelled) = std::sync::mpsc::channel();
        let _watch = observer.watch_cancellation(Arc::new(move || {
            let _ = cancel.send(());
        }));
        cancelled
            .recv_timeout(Duration::from_secs(20))
            .expect("somebody stops this reading");
        root.status = match observer.cancellation() {
            Some(ScanCancellation::Requested) => IndexStatus::Cancelled,
            _ => IndexStatus::Interrupted,
        };
        root.auto_refresh = self.root().auto_refresh;
        self.roots.lock().unwrap()[0] = root.clone();
        observer.progress(&root);
        Ok(root)
    }
    fn set_auto_refresh(&self, _: &str, enabled: bool) -> Result<(), IndexError> {
        self.roots.lock().unwrap()[0].auto_refresh = enabled;
        Ok(())
    }
    fn watch(
        &self,
        _: &IndexedRoot,
        _: Arc<dyn IndexChanges>,
    ) -> Result<Box<dyn IndexWatch>, IndexError> {
        Err(IndexError("not watched in this test".into()))
    }
    fn search(&self, _: &IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        Ok(vec![passage("root-1")])
    }
    fn read(&self, _: &PassageRef) -> Result<IndexPassage, IndexError> {
        Ok(passage("root-1"))
    }
    fn catalogue(&self, _: &CatalogQuery) -> Result<CatalogPage, IndexError> {
        Err(IndexError("not used by this test".into()))
    }
    fn history(&self, _: &FileHistoryQuery) -> Result<FileHistory, IndexError> {
        Err(IndexError("not used by this test".into()))
    }
    fn read_history(&self, _: &HistoryPassageRef) -> Result<HistoricalPassage, IndexError> {
        Err(IndexError("not used by this test".into()))
    }
}

/// A computer with Knowledge, and a phone that is paired with it.
struct Desk {
    fixture: Fixture,
    client: crate::Client,
    phone: Phone,
    generation: DeviceId,
    session: DeviceId,
    sequence: u32,
}

impl Desk {
    async fn open(details: Option<Arc<Details>>, disk: Option<Arc<Disk>>) -> Self {
        Self::with_settings(details, disk, None).await
    }

    async fn with_settings(
        details: Option<Arc<Details>>,
        disk: Option<Arc<Disk>>,
        models: Option<crate::ModelsConfig>,
    ) -> Self {
        let fixture = Fixture::new();
        let (remote, endpoints) = fixture.config();
        let client = crate::start_with_services(
            "test",
            AgentConfig::default(),
            crate::RuntimeServices {
                memory: details.map(|details| -> crate::MemoryFactory {
                    Box::new(move || Box::pin(async move { Ok(details as Arc<dyn MemoryStore>) }))
                }),
                index: disk.map(|disk| disk as Arc<dyn FileIndex>),
                models,
                remote_control: Some(remote),
                ..crate::RuntimeServices::default()
            },
        )
        .unwrap();
        state(&client).await;
        send(&client, RemoteCommand::Start);
        let invitation = state(&client).await.invitation.unwrap();
        let phone = endpoints
            .recv()
            .await
            .unwrap()
            .phone(DeviceId([6; 32]))
            .await;
        assert_eq!(
            phone
                .call(RemoteOperation::Pair {
                    secret: invitation.secret,
                    name: "Mia's phone".into()
                })
                .await,
            RemoteResponse::Paired {}
        );
        let RemoteResponse::Ready {
            generation,
            session,
            ..
        } = phone.call(RemoteOperation::Hello {}).await
        else {
            panic!("ready")
        };
        Self {
            fixture,
            client,
            phone,
            generation,
            session,
            sequence: 0,
        }
    }

    async fn ask(&mut self, query: DataQuery) -> Result<serde_json::Value, (ErrorCode, String)> {
        self.sequence += 1;
        match self
            .phone
            .call(RemoteOperation::Data {
                generation: self.generation,
                session: self.session,
                sequence: self.sequence,
                query,
            })
            .await
        {
            RemoteResponse::Result { value } => Ok(value),
            RemoteResponse::Error { code, message, .. } => Err((code, message)),
            other => panic!("{other:?}"),
        }
    }

    async fn home(&mut self) -> serde_json::Value {
        self.ask(DataQuery::Knowledge {}).await.unwrap()
    }

    /// The home page once `ready` holds: the computer is still waking up when a
    /// phone first asks.
    async fn home_when(&mut self, ready: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
        for _ in 0..100 {
            let home = self.home().await;
            if ready(&home) {
                return home;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the home page never got there: {}", self.home().await)
    }

    async fn list(&mut self, part: KnowledgePart, past: bool) -> serde_json::Value {
        self.ask(DataQuery::KnowledgeList {
            part,
            query: None,
            after: None,
            past,
        })
        .await
        .unwrap()
    }

    async fn item(
        &mut self,
        part: KnowledgePart,
        id: &str,
    ) -> Result<serde_json::Value, (ErrorCode, String)> {
        self.ask(DataQuery::KnowledgeItem {
            part,
            id: id.into(),
        })
        .await
    }

    async fn change(
        &mut self,
        change: PhoneKnowledgeChange,
    ) -> Result<serde_json::Value, (ErrorCode, String)> {
        self.ask(DataQuery::KnowledgeChange { change }).await
    }

    /// Waits for what an open window would hear.
    async fn hears<T>(&self, mut wanted: impl FnMut(Event) -> Option<T>) -> T {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(found) = wanted(self.client.events().recv().await.unwrap()) {
                    return found;
                }
            }
        })
        .await
        .expect("the computer's own event")
    }

    async fn hears_saved(&self) -> FactId {
        self.hears(|event| match event {
            Event::Memory(MemoryEvent::Review(review)) => match review.result {
                Ok(MemoryReviewResult::Changed(id)) => Some(id),
                _ => None,
            },
            _ => None,
        })
        .await
    }

    async fn hears_folder(&self, status: IndexStatus) {
        self.hears(|event| match event {
            Event::FileIndex(IndexEvent::Progress(root)) if root.status == status => Some(()),
            Event::FileIndex(IndexEvent::Roots(roots))
                if roots.iter().any(|root| root.status == status) =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    }

    async fn close(self) {
        stop(&self.client, &self.fixture).await;
    }
}

fn correct(id: &str, text: &str) -> PhoneKnowledgeChange {
    PhoneKnowledgeChange::Correct {
        id: id.into(),
        text: text.into(),
    }
}

fn decide(id: &str, yes: bool) -> PhoneKnowledgeChange {
    PhoneKnowledgeChange::Decide { id: id.into(), yes }
}

#[tokio::test]
async fn a_phone_reads_knowledge_while_no_window_is_open() {
    let disk = Disk::new(vec![question(1, "root-1")]);
    let mut desk = Desk::open(Some(Details::one()), Some(disk)).await;
    let home = desk.home_when(|home| home["people"]["total"] == 1).await;
    assert_eq!(home["about_you"]["total"], 1);
    assert_eq!(
        home["about_you"]["items"][0]["text"],
        "Mia's birthday is 4 May"
    );
    assert_eq!(home["folders"]["items"][0]["name"], "Recipes");
    assert_eq!(home["folders"]["items"][0]["words"], "128 files read");
    assert_eq!(home["people"]["items"][0]["initials"], "MI");
    assert_eq!(home["links"], serde_json::json!({ "total": 41 }));
    assert_eq!(home["waiting"], 1);

    for (part, total) in [
        (KnowledgePart::AboutYou, 1),
        (KnowledgePart::Folders, 1),
        (KnowledgePart::People, 1),
        (KnowledgePart::Links, 0),
        (KnowledgePart::Waiting, 1),
    ] {
        let list = desk.list(part, false).await;
        assert_eq!(list["total"], total, "{part:?}");
        assert_eq!(list["items"].as_array().unwrap().len(), total, "{part:?}");
        assert_eq!(list["next"], serde_json::Value::Null, "{part:?}");
    }

    let detail = desk.item(KnowledgePart::AboutYou, "fact:1").await.unwrap();
    assert_eq!(detail["source"]["words"], "Mia turns 30 on 4 May.");
    assert_eq!(detail["chat"]["title"], "Birthday plans");
    assert_eq!(detail["can_change"], true);
    let folder = desk.item(KnowledgePart::Folders, "root-1").await.unwrap();
    assert_eq!(folder["files_read"], 128);
    let person = desk.item(KnowledgePart::People, "person-1").await.unwrap();
    assert_eq!(person["maybe_same"], serde_json::json!([]));
    // An id is looked up. It is never a way to a place on the disk.
    for part in [
        KnowledgePart::AboutYou,
        KnowledgePart::Folders,
        KnowledgePart::People,
    ] {
        let (code, _) = desk.item(part, "/home/mia/Recipes").await.unwrap_err();
        assert_eq!(code, ErrorCode::InvalidRequest, "{part:?}");
    }

    let found = desk
        .ask(DataQuery::KnowledgeSearch {
            query: "Mia".into(),
        })
        .await
        .unwrap();
    let items = found["items"].as_array().unwrap();
    let group = |name: &str| {
        items
            .iter()
            .find(|item| item["group"] == name)
            .unwrap_or_else(|| panic!("{name} in {found}"))
    };
    assert_eq!(
        group("about_you")["open"],
        serde_json::json!({"part": "about_you", "id": "fact:1"}),
        "the saved detail itself, not the record it came from"
    );
    assert_eq!(group("files")["open"]["id"], "root-1");
    assert_eq!(group("people")["open"]["id"], "person-1");
    desk.close().await;
}

#[tokio::test]
async fn a_search_that_cannot_be_done_says_so_before_the_phone_gives_up() {
    let details = Details::one();
    details.no_projects.store(true, Ordering::SeqCst);
    let mut desk = Desk::open(Some(details), None).await;
    let (code, words) = desk
        .ask(DataQuery::KnowledgeSearch {
            query: "Mia".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(code, ErrorCode::StorageUnavailable);
    assert_eq!(words, "Sovra could not search just now. Try again.");
    desk.close().await;
}

#[tokio::test]
async fn a_part_that_cannot_be_read_says_so_and_the_others_still_come() {
    let details = Details::one();
    let mut desk = Desk::open(Some(details.clone()), Some(Disk::new(vec![]))).await;
    details.broken.store(true, Ordering::SeqCst);
    let home = desk.home().await;
    let problem = home["about_you"]["problem"].as_str().unwrap();
    assert!(!problem.contains("malformed"), "{problem}");
    assert_eq!(home["about_you"]["total"], serde_json::Value::Null);
    assert_eq!(home["folders"]["total"], 1);
    desk.close().await;

    let mut bare = Desk::open(None, None).await;
    let home = bare.home().await;
    for part in ["about_you", "folders", "links"] {
        assert!(home[part]["problem"].is_string(), "{part}: {home}");
    }
    assert_eq!(home["people"]["total"], 0);
    assert_eq!(home["waiting"], serde_json::Value::Null, "nobody knows");
    assert_eq!(home["remembering"]["can_change"], false);
    for change in [
        PhoneKnowledgeChange::Remember {
            text: "I like tea".into(),
        },
        PhoneKnowledgeChange::Remembering { on: true },
        decide("1", true),
    ] {
        let (code, _) = bare.change(change).await.unwrap_err();
        assert_eq!(code, ErrorCode::StorageUnavailable);
    }
    bare.close().await;
}

#[tokio::test]
async fn what_a_phone_changes_about_you_shows_on_the_computer() {
    let mut desk = Desk::open(Some(Details::one()), None).await;
    let saved = desk
        .change(PhoneKnowledgeChange::Remember {
            text: "I do not eat nuts.".into(),
        })
        .await
        .unwrap();
    assert_eq!(saved["ok"], true);
    assert_eq!(saved["id"], "fact:2", "the phone can open what it saved");
    assert_eq!(desk.hears_saved().await, FactId("fact:2".into()));

    let corrected = desk
        .change(correct("fact:1", "Mia's birthday is 5 May"))
        .await
        .unwrap();
    assert_eq!(corrected["id"], "fact:3", "the new version");
    assert_eq!(desk.hears_saved().await, FactId("fact:3".into()));
    let opened = desk.item(KnowledgePart::AboutYou, "fact:3").await.unwrap();
    assert_eq!(opened["earlier"][0]["text"], "Mia's birthday is 4 May");

    // The phone still shows the detail as it was.
    for change in [
        correct("fact:1", "Mia's birthday is 6 May"),
        PhoneKnowledgeChange::Remove {
            id: "fact:1".into(),
        },
        correct("fact:gone", "Hello"),
    ] {
        let (code, _) = desk.change(change.clone()).await.unwrap_err();
        assert_eq!(code, ErrorCode::StaleObservation, "{change:?}");
    }

    let remove = PhoneKnowledgeChange::Remove {
        id: "fact:3".into(),
    };
    let once = desk.change(remove.clone()).await.unwrap();
    assert_eq!(desk.hears_saved().await, FactId("fact:3".into()));
    assert_eq!(desk.change(remove).await.unwrap(), once, "twice is no harm");
    let (code, _) = desk.change(correct("fact:3", "Hello")).await.unwrap_err();
    assert_eq!(code, ErrorCode::StaleObservation, "it was removed");
    assert_eq!(desk.list(KnowledgePart::AboutYou, false).await["total"], 0);
    let past = desk.list(KnowledgePart::AboutYou, true).await;
    assert!(
        past["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["current"] == false)
    );
    let (code, _) = desk
        .change(correct("said:episode:1", "Hello"))
        .await
        .unwrap_err();
    assert_eq!(code, ErrorCode::InvalidRequest, "a record is not a detail");
    desk.close().await;
}

#[tokio::test]
async fn the_chat_of_a_detail_names_its_project() {
    let details = Details::one();
    let mut desk = Desk::open(Some(details.clone()), None).await;
    let opened = desk.item(KnowledgePart::AboutYou, "fact:1").await.unwrap();
    assert_eq!(
        opened["chat"],
        serde_json::json!({"id": "chat-1", "title": "Birthday plans", "project": null}),
        "an ordinary chat"
    );

    for (command, project) in [
        (
            ProjectCommand::Create {
                id: "garden".into(),
                name: "Garden".into(),
                chat: Some("chat-1".into()),
            },
            serde_json::json!("garden"),
        ),
        // It was put away, so its chats cannot be opened through it.
        (
            ProjectCommand::Delete {
                id: "garden".into(),
            },
            serde_json::Value::Null,
        ),
    ] {
        desk.client.send(Command::Projects(command)).unwrap();
        let mut named = serde_json::Value::Null;
        for _ in 0..100 {
            let opened = desk.item(KnowledgePart::AboutYou, "fact:1").await.unwrap();
            named = opened["chat"]["project"].clone();
            if named == project {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(named, project);
    }

    details.chat_deleted.store(true, Ordering::SeqCst);
    let opened = desk.item(KnowledgePart::AboutYou, "fact:1").await.unwrap();
    assert_eq!(opened["chat"], serde_json::Value::Null);
    assert_eq!(opened["text"], "Mia's birthday is 4 May", "it stays");
    desk.close().await;
}

#[tokio::test]
async fn an_old_version_names_the_one_that_stands_today() {
    let details = Details::one();
    let mut desk = Desk::open(Some(details.clone()), None).await;
    for (id, text) in [
        ("fact:1", "Mia's birthday is 5 May"),
        ("fact:2", "Mia's birthday is 6 May"),
    ] {
        desk.change(correct(id, text)).await.unwrap();
    }
    for old in ["fact:1", "fact:2"] {
        let opened = desk.item(KnowledgePart::AboutYou, old).await.unwrap();
        assert_eq!(opened["id"], old, "the one that was asked for");
        assert_eq!(opened["current"], false);
        assert_eq!(opened["now"], "fact:3", "through every correction");
    }
    let opened = desk.item(KnowledgePart::AboutYou, "fact:3").await.unwrap();
    assert_eq!(opened["now"], serde_json::Value::Null, "it stands itself");
    let record = desk
        .item(KnowledgePart::AboutYou, "said:episode:1")
        .await
        .unwrap();
    assert_eq!(record["now"], serde_json::Value::Null);

    desk.change(PhoneKnowledgeChange::Remove {
        id: "fact:3".into(),
    })
    .await
    .unwrap();
    for gone in ["fact:1", "fact:2", "fact:3"] {
        let opened = desk.item(KnowledgePart::AboutYou, gone).await.unwrap();
        assert_eq!(opened["now"], serde_json::Value::Null, "{gone}");
    }
    desk.close().await;
}

#[tokio::test]
async fn a_phone_answers_what_waits_once_and_never_sees_a_removed_folder() {
    let disk = Disk::new(vec![
        question(1, "root-1"),
        question(2, "root-gone"),
        question(13, "root-1"),
    ]);
    let mut desk = Desk::open(None, Some(disk.clone())).await;
    let waiting = desk.list(KnowledgePart::Waiting, false).await;
    assert_eq!(waiting["total"], 2);
    assert!(!waiting.to_string().contains("root-gone"), "{waiting}");
    assert_eq!(desk.home().await["waiting"], 2);

    let once = desk.change(decide("1", true)).await.unwrap();
    assert_eq!(once["ok"], true);
    let told = desk
        .hears(|event| match event {
            Event::FileIndex(IndexEvent::KnowledgeReviewed {
                proposal_id,
                accepted,
            }) => Some((proposal_id, accepted)),
            _ => None,
        })
        .await;
    assert_eq!(told, (1, true));
    assert_eq!(desk.change(decide("1", true)).await.unwrap()["ok"], true);
    assert_eq!(
        desk.change(decide("2", true)).await.unwrap()["ok"],
        true,
        "nothing is said about it, and nothing is saved"
    );
    assert!(disk.asked.lock().unwrap().iter().any(|asked| asked.id == 2));

    let (code, words) = desk.change(decide("13", true)).await.unwrap_err();
    assert_eq!(code, ErrorCode::StorageUnavailable);
    assert!(words.contains("may have changed"), "{words}");
    assert_eq!(desk.change(decide("13", false)).await.unwrap()["ok"], true);
    desk.close().await;
}

#[tokio::test]
async fn an_older_question_behind_a_full_list_is_answered_too() {
    let disk = Disk::new((1..=10).map(|id| question(id, "root-1")).collect());
    let mut desk = Desk::open(None, Some(disk.clone())).await;
    assert_eq!(desk.list(KnowledgePart::Waiting, false).await["total"], 8);
    assert_eq!(desk.change(decide("1", true)).await.unwrap()["ok"], true);
    assert!(disk.asked.lock().unwrap().iter().all(|asked| asked.id != 1));
    // With a full list nobody can tell an answered one from a missing one.
    let (code, _) = desk.change(decide("1", true)).await.unwrap_err();
    assert_eq!(code, ErrorCode::StaleObservation);
    desk.close().await;
}

#[tokio::test]
async fn a_phone_has_a_folder_read_again_and_stops_it() {
    let disk = Disk::new(vec![]);
    let mut desk = Desk::open(None, Some(disk.clone())).await;
    let read = PhoneKnowledgeChange::ReadAgain {
        id: "root-1".into(),
    };
    let stop = PhoneKnowledgeChange::StopReading {
        id: "root-1".into(),
    };
    assert_eq!(
        desk.change(stop.clone()).await.unwrap()["message"],
        "This folder is not being read."
    );
    desk.change(read.clone()).await.unwrap();
    desk.hears_folder(IndexStatus::Scanning).await;
    let folder = desk.item(KnowledgePart::Folders, "root-1").await.unwrap();
    assert_eq!(folder["state"], "reading");
    assert_eq!(
        desk.change(read).await.unwrap()["message"],
        "Sovra is already reading this folder."
    );
    // As if the person had Sovra keep up with this folder.
    disk.roots.lock().unwrap()[0].auto_refresh = true;
    desk.change(stop).await.unwrap();
    desk.hears_folder(IndexStatus::Cancelled).await;
    // The choice is saved by the worker that reads folders, a moment later.
    for _ in 0..100 {
        if !disk.root().auto_refresh {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!disk.root().auto_refresh, "it is not read again by itself");
    let folder = desk.item(KnowledgePart::Folders, "root-1").await.unwrap();
    assert_eq!(folder["keeps_up"], false);

    for id in ["root-2", "/home/mia/Recipes"] {
        let (code, _) = desk
            .change(PhoneKnowledgeChange::ReadAgain { id: id.into() })
            .await
            .unwrap_err();
        assert_eq!(code, ErrorCode::StaleObservation, "{id}");
    }
    desk.close().await;
}

#[tokio::test]
async fn a_phone_switches_remembering_and_the_computer_saves_it() {
    let settings = tempfile::tempdir().unwrap();
    let repository = sovra_providers::ModelRepository::new(
        settings.path().join("models"),
        Arc::new(sovra_providers::FileCredentialStore::new(
            settings.path().join("credentials"),
        )),
        BTreeMap::new(),
    );
    let mut saved = sovra_providers::SavedModels::default();
    saved.connections.clear();
    saved.preferences.agent_settings.memory_enabled = true;
    repository.save(&saved).unwrap();
    let mut desk = Desk::with_settings(
        Some(Details::one()),
        None,
        Some(crate::ModelsConfig {
            repository: repository.clone(),
            providers: vec![],
            readiness: None,
            laya: None,
            hardware: None,
        }),
    )
    .await;
    let home = desk
        .home_when(|home| home["remembering"]["can_change"] == true)
        .await;
    assert_eq!(home["remembering"]["on"], true);

    for on in [false, false, true, true] {
        let answer = desk
            .change(PhoneKnowledgeChange::Remembering { on })
            .await
            .unwrap();
        assert_eq!(answer["ok"], true);
        assert_eq!(desk.home().await["remembering"]["on"], on);
        let saved = repository.load().unwrap();
        assert_eq!(saved.preferences.agent_settings.memory_enabled, on);
    }
    for wanted in [false, true] {
        desk.hears(|event| match event {
            Event::Models(ModelEvent::PreferencesChanged(preferences))
                if preferences.agent_settings.memory_enabled == wanted =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    }
    desk.close().await;
}
