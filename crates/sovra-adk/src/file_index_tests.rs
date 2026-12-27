//! The real ADK loop discovers a skill, searches, recovers from invalid calls,
//! reads cited evidence and returns control to the parent for synthesis.

use crate::AdkHarness;
use adk_core::{Content, FinishReason, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part};
use serde_json::{Value, json};
use sovra_core::{
    AgentConfig, Event,
    file_index::{
        CatalogEntry, CatalogPage, CatalogQuery, Confidence, EvidenceBasis, EvidenceTier,
        ExtractionState, FileHistory, FileHistoryQuery, FileObservation, HistoricalPassage,
        HistoryPassageRef, IndexError, IndexPassage, IndexProgress, IndexQuery, IndexStatus,
        IndexedFiles, IndexedRoot, ObservedPresence, PassageRef, ScanActivity,
        SourceRepresentation,
    },
    skills::SkillCatalog,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Debug, Default)]
struct Reader {
    searches: AtomicUsize,
    proposals: AtomicUsize,
    queries: std::sync::Mutex<Vec<String>>,
}

fn passage() -> IndexPassage {
    IndexPassage {
        reference: PassageRef {
            root_id: "root".into(),
            file_id: "report".into(),
            version_id: "v1".into(),
            ordinal: 0,
        },
        path: "notes/budget.md".into(),
        text: "The orchid budget is 420 dollars.".into(),
        start_line: 7,
        end_line: 7,
        mime_type: "text/markdown".into(),
        note: None,
        observed_at: 100,
        modified_at: Some(90),
    }
}

fn chosen_folder() -> IndexedRoot {
    IndexedRoot {
        id: "root".into(),
        path: "/chosen/project".into(),
        status: IndexStatus::Ready,
        progress: IndexProgress::default(),
        issues: vec![],
        completed_at: Some(100),
        auto_refresh: true,
        scan_options: sovra_core::file_index::ScanOptions::default(),
        train_ok: false,
    }
}

#[async_trait::async_trait]
impl IndexedFiles for Reader {
    async fn propose_knowledge(
        &self,
        draft: sovra_core::file_index::graph::GraphDraft,
        origin: sovra_core::file_index::graph::GraphOrigin,
    ) -> Result<sovra_core::file_index::graph::KnowledgeProposal, IndexError> {
        draft.validate()?;
        origin.validate()?;
        assert_eq!(origin.session_id, "index-test");
        self.proposals.fetch_add(1, Ordering::SeqCst);
        Ok(sovra_core::file_index::graph::KnowledgeProposal {
            id: 1,
            state: sovra_core::file_index::graph::ProposalState::Pending,
            created_at: 100,
            reviewed_at: None,
            origin,
            draft,
            sources: vec![passage()],
            existing_entities: vec![],
            replaced_relations: vec![],
            required_roots: vec!["root".into()],
        })
    }
    async fn knowledge(
        &self,
        query: sovra_core::file_index::graph::GraphQuery,
    ) -> Result<sovra_core::file_index::graph::GraphPage, IndexError> {
        query.validate()?;
        Ok(sovra_core::file_index::graph::GraphPage {
            entities: vec![],
            relations: vec![],
            sources: vec![],
            truncated: false,
            next: None,
        })
    }
    async fn history(&self, query: FileHistoryQuery) -> Result<FileHistory, IndexError> {
        query.validate()?;
        assert_eq!(query.root_id, "root");
        assert_eq!(query.file_id.as_deref(), Some("report"));
        Ok(FileHistory {
            root_id: "root".into(),
            root_path: "/chosen/project".into(),
            file_id: "report".into(),
            current_path: passage().path,
            currently_present: true,
            coverage: sovra_core::file_index::CatalogCoverage {
                root_id: "root".into(),
                status: IndexStatus::Ready,
                completed_at: Some(100),
                visited: 1,
                skipped: 0,
                failed: 0,
            },
            next_before: None,
            versions_without_observation: 0,
            observations: vec![FileObservation {
                sequence: 1,
                path: "draft/budget.md".into(),
                physical_id: Some("physical".into()),
                presence: ObservedPresence::Present,
                byte_size: Some(37),
                modified_at: Some(80),
                created_at: None,
                extraction: ExtractionState::Text,
                note: None,
                basis: historical_basis(),
                replaces: None,
                activity: Some(ScanActivity {
                    id: 1,
                    started_at: 90,
                    finished_at: Some(90),
                    status: IndexStatus::Ready,
                    extractor_revision: "extract-v2".into(),
                }),
                representation: Some(SourceRepresentation {
                    version_id: "v0".into(),
                    content_digest: "old-digest".into(),
                    mime_type: "text/markdown".into(),
                    first_indexed_at: 90,
                    extractor_revision: Some("extract-v2".into()),
                    generated_by: Some(1),
                    extracted_passages: 1,
                    first_passage: Some(historical_reference()),
                }),
            }],
        })
    }
    async fn read_history(
        &self,
        reference: HistoryPassageRef,
    ) -> Result<HistoricalPassage, IndexError> {
        assert_eq!(reference, historical_reference());
        let mut source = passage();
        source.reference.version_id = "v0".into();
        source.path = "draft/budget.md".into();
        source.text = "The old orchid budget was 300 dollars.".into();
        source.observed_at = 90;
        source.modified_at = Some(80);
        Ok(HistoricalPassage {
            reference,
            passage: source,
            basis: historical_basis(),
            next: None,
        })
    }
    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        Ok(vec![chosen_folder()])
    }

    async fn catalogue(&self, query: CatalogQuery) -> Result<CatalogPage, IndexError> {
        query.validate()?;
        assert_eq!(query.filter.roots, vec!["root"]);
        Ok(CatalogPage {
            revision: 1,
            total_files: 1,
            total_known_bytes: 37,
            unknown_sizes: 0,
            coverage: vec![],
            files: vec![CatalogEntry {
                root_id: "root".into(),
                root_path: "/chosen/project".into(),
                file_id: "report".into(),
                path: passage().path,
                byte_size: Some(37),
                mime_type: Some("text/markdown".into()),
                content_digest: Some("digest".into()),
                observed_at: Some(100),
                modified_at: Some(90),
                created_at: None,
                extraction: ExtractionState::Text,
                note: None,
                first_passage: Some(passage().reference),
                passage_count: 1,
            }],
            groups: Vec::new(),
            next_cursor: None,
            has_more: false,
        })
    }

    async fn discoveries(
        &self,
    ) -> Result<sovra_core::file_index::automatic::DiscoveryOverview, IndexError> {
        use sovra_core::file_index::{graph::RelationKind, ontology};
        use sovra_core::knowledge_analysis::FindingKind;
        Ok(sovra_core::file_index::automatic::DiscoveryOverview {
            revision: 3,
            roots: vec!["root".into()],
            working: true,
            kinds: vec![(ontology::classify(Some("text/csv"), "garden.csv"), 2)],
            areas: vec![(ontology::LifeArea::Home, 2)],
            counts: vec![(FindingKind::Measurement, 5), (FindingKind::Relation, 1)],
            subjects: vec![],
            predicates: vec![(RelationKind::DependsOn, 1)],
            examples: vec![],
        })
    }
    async fn findings(
        &self,
        query: sovra_core::file_index::automatic::FindingQuery,
    ) -> Result<sovra_core::file_index::automatic::FindingPage, IndexError> {
        self.queries.lock().expect("query log").push(format!(
            "{}:{}",
            query.kind.id(),
            query.contains.unwrap_or_default()
        ));
        Ok(sovra_core::file_index::automatic::FindingPage {
            items: vec![sovra_core::file_index::automatic::DiscoveredFinding {
                id: 9,
                kind: query.kind,
                detail: "The orchid budget is 420 dollars.".into(),
                path: passage().path,
                line: 7,
                reference: passage().reference,
            }],
            next: Some(9),
        })
    }
    async fn search(&self, query: IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        self.queries.lock().expect("query log").push(query.text);
        self.searches.fetch_add(1, Ordering::SeqCst);
        Ok(vec![passage()])
    }
    async fn read(&self, reference: PassageRef) -> Result<IndexPassage, IndexError> {
        if reference == passage().reference {
            Ok(passage())
        } else {
            Err(IndexError(
                "This source version is no longer current.".into(),
            ))
        }
    }
}

fn historical_reference() -> HistoryPassageRef {
    HistoryPassageRef {
        root_id: "root".into(),
        file_id: "report".into(),
        observation: 1,
        ordinal: 0,
    }
}

fn historical_basis() -> EvidenceBasis {
    EvidenceBasis {
        tier: EvidenceTier::FilesystemObservation,
        confidence: Some(Confidence::new(1.0).unwrap()),
        activity_id: Some(1),
        recorded_at: 90,
        observed_at: Some(90),
        valid_time: None,
    }
}

struct Model {
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl Llm for Model {
    fn name(&self) -> &'static str {
        "indexed-files-test"
    }
    async fn generate_content(
        &self,
        request: LlmRequest,
        _: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        assert!(request.tools.contains_key("search_indexed_files"));
        assert!(request.tools.contains_key("read_indexed_file"));
        assert!(request.tools.contains_key("propose_file_knowledge"));
        assert!(!request.tools.contains_key("approve_file_knowledge"));
        let last = request
            .contents
            .iter()
            .rev()
            .flat_map(|content| content.parts.iter().rev())
            .find_map(|part| match part {
                Part::FunctionResponse {
                    function_response, ..
                } => Some(&function_response.response),
                _ => None,
            });
        let step = self.calls.fetch_add(1, Ordering::SeqCst);
        let part = match step {
            0 => call("load_skill", json!({"name":"search-files"}), step),
            1 => {
                assert!(
                    last.expect("skill loaded")["procedure"]
                        .as_str()
                        .expect("instructions")
                        .contains("saved snapshots")
                );
                call("list_indexed_folders", json!({}), step)
            }
            2 => {
                assert_eq!(last.expect("scope list")["folders"][0]["id"], "root");
                call(
                    "query_indexed_files",
                    json!({"filter":{"roots":["root"],"keywords":"orchid budget"}}),
                    step,
                )
            }
            3 => {
                let file = &last.expect("catalogue")["catalogue"]["files"][0];
                assert_eq!(file["first_passage"], json!(passage().reference));
                call(
                    "search_indexed_files",
                    json!({"query":"orchid budget","limit":0}),
                    step,
                )
            }
            4 => {
                assert!(last.expect("validation response").get("error").is_some());
                call(
                    "search_indexed_files",
                    json!({"query":"orchid budget","roots":["root"]}),
                    step,
                )
            }
            5 => {
                let result = last.expect("search response");
                assert_eq!(result["passages"][0]["start_line"], 7);
                assert_eq!(result["passages"][0]["text"], passage().text);
                let mut reference = passage().reference;
                reference.version_id = "stale".into();
                call("read_indexed_file", json!({"reference":reference}), step)
            }
            6 => {
                assert!(
                    last.expect("stale reference response")
                        .get("error")
                        .is_some()
                );
                call(
                    "read_indexed_file",
                    json!({"reference":passage().reference}),
                    step,
                )
            }
            7 => {
                assert_eq!(
                    last.expect("read response")["passage"]["text"],
                    passage().text
                );
                call("load_skill", json!({"name":"file-history"}), step)
            }
            8 => {
                assert!(
                    last.expect("history skill")["procedure"]
                        .as_str()
                        .unwrap()
                        .contains("legacy imports")
                );
                call(
                    "inspect_file_history",
                    json!({"root_id":"root","file_id":"report"}),
                    step,
                )
            }
            9 => {
                let observation = &last.expect("history")["history"]["observations"][0];
                assert!(observation["basis"]["valid_time"].is_null());
                let reference = observation["representation"]["first_passage"].clone();
                call("read_file_history", json!({"reference":reference}), step)
            }
            10 => {
                let result = last.expect("historical source");
                assert_eq!(result["source_kind"], "historical_snapshot");
                assert_eq!(
                    result["historical_source"]["passage"]["path"],
                    "draft/budget.md"
                );
                assert!(
                    result["historical_source"]["passage"]["text"]
                        .as_str()
                        .unwrap()
                        .contains("300 dollars")
                );
                call("load_skill", json!({"name":"map-files"}), step)
            }
            11 => {
                assert!(
                    last.expect("mapping skill")["procedure"]
                        .as_str()
                        .unwrap()
                        .contains("native review")
                );
                let mut proposal = knowledge_draft();
                proposal["approve"] = json!(true);
                call("propose_file_knowledge", proposal, step)
            }
            12 => {
                assert!(
                    last.expect("approval injection rejected")
                        .get("error")
                        .is_some()
                );
                call("propose_file_knowledge", knowledge_draft(), step)
            }
            13 => {
                let result = last.expect("pending proposal");
                assert_eq!(result["state"], "pending");
                assert!(result["notice"].as_str().unwrap().contains("Do not claim"));
                call("query_file_knowledge", json!({}), step)
            }
            14 => {
                let result = last.expect("saved knowledge");
                assert_eq!(result["source_claims_verified"], false);
                assert_eq!(result["knowledge"]["relations"], json!([]));
                Part::Text { text: "The saved report budgets 420 dollars (notes/budget.md, v1, line 7), up from 300 dollars in the historical snapshot (draft/budget.md, v0, line 7). The proposed mapping is waiting for review in Knowledge.".into() }
            }
            _ => panic!("unexpected extra model call"),
        };
        let response = LlmResponse {
            content: Some(Content {
                role: "model".into(),
                parts: vec![part],
            }),
            finish_reason: Some(FinishReason::Stop),
            partial: false,
            turn_complete: true,
            ..LlmResponse::default()
        };
        Ok(Box::pin(futures::stream::once(async move { Ok(response) })))
    }
}

fn call(name: &str, args: Value, step: usize) -> Part {
    Part::FunctionCall {
        name: name.into(),
        args,
        id: Some(format!("index-{step}")),
        thought_signature: None,
    }
}

fn knowledge_draft() -> Value {
    json!({"title":"Orchid budget knowledge","evidence":[passage().reference],
        "entities":[{"local_id":"doc","kind":"document","label":"Budget report","evidence":[0]}],
        "relations":[{"subject":{"kind":"new","id":"doc"},"relation":"grounded_in","object":{"kind":"source","id":0},"statement":"This source represents the budget report.","evidence":[0]}]})
}

#[test]
fn agent_discovers_searches_reads_and_synthesizes_without_expanding_tool_permissions() {
    tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
        let reader = Arc::new(Reader::default());
        let model = Arc::new(Model { calls: AtomicUsize::new(0) });
        let base = AdkHarness::with_llm_and_tools(&AgentConfig::default(), model.clone(), vec![]).unwrap();
        let catalog = Arc::new(SkillCatalog::default());
        let skill = catalog.find("search-files").unwrap();
        let harness = base.with_indexed_files(Some(reader.clone())).unwrap().with_skill_catalog(catalog.clone()).unwrap().with_skill(skill).unwrap();
        let (events, received) = async_channel::unbounded();
        harness.run_prompt("index-test", "What is the orchid budget and how did it change?", &events).await;
        let events: Vec<_> = std::iter::from_fn(|| received.try_recv().ok()).collect();
        assert!(events.iter().any(|event| matches!(event, Event::AgentCompleted { .. })), "{events:?}");
        assert!(events.iter().any(|event| matches!(event, Event::AgentChunk { text, .. } if text.contains("420 dollars"))));
        assert!(reader.searches.load(Ordering::SeqCst) >= 1);
        assert!(
            reader
                .queries
                .lock()
                .expect("query log")
                .iter()
                .any(|text| text == "orchid budget")
        );
        assert_eq!(model.calls.load(Ordering::SeqCst), 15);
        assert_eq!(reader.proposals.load(Ordering::SeqCst), 1);
        assert!(harness.with_skill(catalog.find("file-history").unwrap()).is_ok());
        assert!(harness.with_indexed_files(None).unwrap().with_skill(skill).is_err());
        let disabled = base.with_files(Arc::new(vec![]), false).unwrap().with_indexed_files(Some(reader)).unwrap().with_skill_catalog(catalog.clone()).unwrap();
        assert!(disabled.with_skill(skill).is_err());
        assert!(disabled.with_skill(catalog.find("file-history").unwrap()).is_err());
        assert_eq!(disabled.skill_capabilities(), [] as [String; 0]);
    });
}

struct HelperKnowledgeModel {
    check_context: bool,
}

#[async_trait::async_trait]
impl Llm for HelperKnowledgeModel {
    fn name(&self) -> &'static str {
        "helper-knowledge-test"
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        _: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let request_text = serde_json::to_string(&request).unwrap();
        assert!(request_text.contains("Standing instruction: use plain words."));
        if self.check_context {
            assert_eq!(
                request_text.contains("Parent procedure scope sentinel."),
                request.tools.contains_key("CodingAgent")
            );
            for (text, role) in [
                ("The project is an orchid greenhouse.", "user"),
                ("We chose a small greenhouse.", "model"),
            ] {
                assert_eq!(request_text.matches(text).count(), 1);
                assert!(request.contents.iter().any(|content| {
                    content.role == role
                        && content
                            .parts
                            .iter()
                            .any(|part| matches!(part, Part::Text { text: value } if value == text))
                }));
            }
            assert!(!request_text.contains("Private old reasoning"));
        }
        let response = request
            .contents
            .iter()
            .rev()
            .flat_map(|content| content.parts.iter().rev())
            .find_map(|part| {
                if let Part::FunctionResponse {
                    function_response, ..
                } = part
                {
                    Some(function_response)
                } else {
                    None
                }
            });
        let answer = "The orchid budget is 420 dollars. [notes/budget.md:7]";
        let part = if request.tools.contains_key("CodingAgent") {
            if let Some(response) = response {
                assert_eq!(response.name, "CodingAgent");
                assert!(response.response.to_string().contains("420 dollars"));
                Part::Text {
                    text: answer.into(),
                }
            } else {
                call(
                    "CodingAgent",
                    json!({"request":"Find the orchid budget in the indexed project notes and cite its source."}),
                    0,
                )
            }
        } else {
            for name in [
                "search_indexed_files",
                "read_indexed_file",
                "query_indexed_files",
                "inspect_file_history",
                "read_file_history",
                "query_file_knowledge",
                "read_file_knowledge_evidence",
                "overview_file_knowledge",
                "list_file_findings",
            ] {
                assert!(
                    request.tools.contains_key(name),
                    "helper cannot access {name}"
                );
            }
            assert!(!request.tools.contains_key("propose_file_knowledge"));
            match response {
                None => {
                    assert!(
                        request_text.contains("The orchid budget is 420 dollars."),
                        "a helper must receive the passage from the question before it searches"
                    );
                    call(
                        "search_indexed_files",
                        json!({"query":"orchid budget", "roots":["root"]}),
                        1,
                    )
                }
                Some(response) if response.name == "search_indexed_files" => {
                    assert_eq!(response.response["passages"][0]["text"], passage().text);
                    call(
                        "read_indexed_file",
                        json!({"reference":response.response["passages"][0]["reference"]}),
                        2,
                    )
                }
                Some(response) => {
                    assert_eq!(response.name, "read_indexed_file");
                    assert_eq!(response.response["passage"]["text"], passage().text);
                    Part::Text {
                        text: answer.into(),
                    }
                }
            }
        };
        let response = LlmResponse::new(Content {
            role: "model".into(),
            parts: vec![part],
        });
        Ok(Box::pin(futures::stream::once(async move { Ok(response) })))
    }
}

#[tokio::test]
async fn delegated_helper_reads_granted_knowledge_and_returns_cited_evidence() {
    let reader = Arc::new(Reader::default());
    let mut reply =
        sovra_core::ChatMessage::assistant("a", "We chose a small greenhouse.", "", vec![]);
    reply.thinking = "Private old reasoning".into();
    let context = sovra_core::ConversationContext::from_messages(&[
        sovra_core::ChatMessage::user("u", "The project is an orchid greenhouse.", ""),
        reply,
    ]);
    let mut skill = sovra_core::skills::builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "search-files")
        .unwrap();
    skill.instructions = "Parent procedure scope sentinel.".into();
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig {
            instruction: "Standing instruction: use plain words.".into(),
            ..AgentConfig::default()
        },
        Arc::new(HelperKnowledgeModel {
            check_context: true,
        }),
        vec![],
    )
    .unwrap()
    .with_indexed_files(Some(reader.clone()))
    .unwrap()
    .with_skill(&skill)
    .unwrap()
    .with_working_context(Some(&context))
    .unwrap();
    let (events, received) = async_channel::unbounded();
    harness
        .run_prompt(
            "delegated-knowledge",
            "Find the budget in my project notes.",
            &events,
        )
        .await;
    let output: Vec<_> = std::iter::from_fn(|| received.try_recv().ok()).collect();
    assert!(
        output
            .iter()
            .any(|event| matches!(event, Event::AgentCompleted { .. })),
        "{output:?}"
    );
    assert!(output.iter().any(|event| matches!(event, Event::AgentChunk { text, .. } if text.contains("notes/budget.md:7"))));
    assert!(reader.searches.load(Ordering::SeqCst) >= 1);
    assert!(
        reader
            .queries
            .lock()
            .expect("query log")
            .iter()
            .any(|text| text == "orchid budget")
    );
    assert_eq!(reader.proposals.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn team_member_reads_granted_knowledge_and_streams_cited_evidence() {
    let reader = Arc::new(Reader::default());
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig {
            instruction: "Standing instruction: use plain words.".into(),
            ..AgentConfig::default()
        },
        Arc::new(HelperKnowledgeModel {
            check_context: false,
        }),
        vec![],
    )
    .unwrap()
    .with_indexed_files(Some(reader.clone()))
    .unwrap();
    let member = sovra_core::teams::default_team()
        .into_iter()
        .find(|member| !member.conductor)
        .unwrap();
    let helper_id = member.id.clone();
    let turn = crate::TeamTurn {
        session_id: "team-knowledge".into(),
        run_id: "knowledge-turn".into(),
        prompt: "Find the orchid budget in my project notes.".into(),
        history: vec![],
        members: vec![member],
        room: sovra_core::teams::TeamRoom::direct(helper_id),
    };
    let (events, received) = async_channel::unbounded();
    harness.run_team(&turn, &events).await;
    let output: Vec<_> = std::iter::from_fn(|| received.try_recv().ok()).collect();
    assert!(output.iter().any(|event| matches!(event, Event::AgUi { event: sovra_core::AgUiEvent::TextMessageContent { delta, .. }, .. } if delta.contains("notes/budget.md:7"))), "{output:?}");
    assert!(reader.searches.load(Ordering::SeqCst) >= 1);
    assert!(
        reader
            .queries
            .lock()
            .expect("query log")
            .iter()
            .any(|text| text == "orchid budget")
    );
    assert_eq!(reader.proposals.load(Ordering::SeqCst), 0);
}

const GREENHOUSE_QUESTION: &str = "Please tell me what sum was reserved for the greenhouse plot. I do not remember any file name. Look through the connected notes and quote the sentence that states the amount, including the unusual reference code if one is written beside it, so I can check the source myself.";

fn levy_passage() -> IndexPassage {
    IndexPassage {
        reference: PassageRef {
            root_id: "root".into(),
            file_id: "note".into(),
            version_id: "v1".into(),
            ordinal: 0,
        },
        path: "aa-misc.txt".into(),
        text: "The allotment levy ZX-ORCHID-991 is forty-two dinars.".into(),
        start_line: 3,
        end_line: 3,
        mime_type: "text/plain".into(),
        note: None,
        observed_at: 100,
        modified_at: None,
    }
}

#[derive(Debug)]
struct Grant {
    open: bool,
    queries: std::sync::Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl IndexedFiles for Grant {
    async fn history(&self, _: FileHistoryQuery) -> Result<FileHistory, IndexError> {
        Err(IndexError("History is not used in this test.".into()))
    }
    async fn read_history(&self, _: HistoryPassageRef) -> Result<HistoricalPassage, IndexError> {
        Err(IndexError("History is not used in this test.".into()))
    }
    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        Ok(vec![chosen_folder()])
    }
    async fn catalogue(&self, _: CatalogQuery) -> Result<CatalogPage, IndexError> {
        Err(IndexError("Catalogue is not used in this test.".into()))
    }
    async fn search(&self, query: IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        self.queries.lock().expect("query log").push(query.text);
        Ok(if self.open {
            vec![levy_passage()]
        } else {
            Vec::new()
        })
    }
    async fn read(&self, reference: PassageRef) -> Result<IndexPassage, IndexError> {
        if self.open && reference == levy_passage().reference {
            Ok(levy_passage())
        } else {
            Err(IndexError(
                "This folder grant no longer includes that passage.".into(),
            ))
        }
    }
}

struct QuestionModel {
    expect_passage: bool,
    calls: AtomicUsize,
    seen: std::sync::Mutex<String>,
}

#[async_trait::async_trait]
impl Llm for QuestionModel {
    fn name(&self) -> &'static str {
        "folder-question-test"
    }
    async fn generate_content(
        &self,
        request: LlmRequest,
        _: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let text = serde_json::to_string(&request).expect("request json");
        let step = self.calls.fetch_add(1, Ordering::SeqCst);
        let part = if step == 0 {
            *self.seen.lock().expect("seen request") = text;
            if self.expect_passage {
                call(
                    "search_indexed_files",
                    json!({"query": GREENHOUSE_QUESTION}),
                    step,
                )
            } else {
                Part::Text {
                    text: "I could not find that in the connected folders.".into(),
                }
            }
        } else if self.expect_passage {
            let response = request
                .contents
                .iter()
                .rev()
                .flat_map(|content| content.parts.iter().rev())
                .find_map(|part| match part {
                    Part::FunctionResponse {
                        function_response, ..
                    } => Some(&function_response.response),
                    _ => None,
                })
                .expect("search response");
            assert!(
                response.get("error").is_none(),
                "a full question must be accepted: {response}"
            );
            assert!(
                response["passages"][0]["text"]
                    .as_str()
                    .expect("passage text")
                    .contains("forty-two dinars")
            );
            Part::Text {
                text: "The connected notes say forty-two dinars.".into(),
            }
        } else {
            panic!("a removed grant must not start another model call");
        };
        let response = LlmResponse::new(Content {
            role: "model".into(),
            parts: vec![part],
        });
        Ok(Box::pin(futures::stream::once(async move { Ok(response) })))
    }
}

#[tokio::test]
async fn question_without_a_filename_puts_the_answering_passage_on_the_model_turn() {
    assert!(GREENHOUSE_QUESTION.split_whitespace().count() > 32);
    assert!(!GREENHOUSE_QUESTION.contains("aa-misc"));
    assert!(!GREENHOUSE_QUESTION.contains("forty-two"));
    assert!(!GREENHOUSE_QUESTION.contains("ZX-ORCHID"));
    let reader = Arc::new(Grant {
        open: true,
        queries: std::sync::Mutex::new(Vec::new()),
    });
    let model = Arc::new(QuestionModel {
        expect_passage: true,
        calls: AtomicUsize::new(0),
        seen: std::sync::Mutex::new(String::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(&AgentConfig::default(), model.clone(), vec![])
        .unwrap()
        .with_indexed_files(Some(reader.clone()))
        .unwrap();
    let (events, received) = async_channel::unbounded();
    harness
        .run_prompt("grant-question", GREENHOUSE_QUESTION, &events)
        .await;
    let output: Vec<_> = std::iter::from_fn(|| received.try_recv().ok()).collect();
    assert!(
        output
            .iter()
            .any(|event| matches!(event, Event::AgentCompleted { .. })),
        "{output:?}"
    );
    assert!(output.iter().any(|e|matches!(e, Event::AgentChunk{text,..} if text.contains("**Document references**")&&text.contains("`aa-misc.txt` · line 3"))),"{output:?}");
    let seen = model.seen.lock().expect("seen request").clone();
    assert!(
        seen.contains("forty-two dinars"),
        "the model request must contain the answering passage"
    );
    assert!(seen.contains("aa-misc.txt"));
    assert!(
        reader
            .queries
            .lock()
            .expect("query log")
            .iter()
            .any(|text| text == GREENHOUSE_QUESTION)
    );
    let removed = Arc::new(Grant {
        open: false,
        queries: std::sync::Mutex::new(Vec::new()),
    });
    let closed = Arc::new(QuestionModel {
        expect_passage: false,
        calls: AtomicUsize::new(0),
        seen: std::sync::Mutex::new(String::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(&AgentConfig::default(), closed.clone(), vec![])
        .unwrap()
        .with_indexed_files(Some(removed))
        .unwrap();
    let (events, received) = async_channel::unbounded();
    harness
        .run_prompt("revoked-question", GREENHOUSE_QUESTION, &events)
        .await;
    let closed_output: Vec<_> = std::iter::from_fn(|| received.try_recv().ok()).collect();
    assert!(
        closed_output
            .iter()
            .any(|event| matches!(event, Event::AgentCompleted { .. })),
        "{closed_output:?}"
    );
    assert!(
        !closed_output.iter().any(
            |e| matches!(e, Event::AgentChunk{text,..} if text.contains("Document references"))
        )
    );
    let closed_seen = closed.seen.lock().expect("seen request").clone();
    assert!(!closed_seen.contains("forty-two"));
    assert!(!closed_seen.contains("ZX-ORCHID"));
    assert!(closed_seen.contains("not proof"));
}

/// A helper learns what the folders hold, narrows to one finding kind, then
/// reads the cited passage before answering.
struct FindingsModel;

#[async_trait::async_trait]
impl Llm for FindingsModel {
    fn name(&self) -> &'static str {
        "findings-test"
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        _: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let last = request
            .contents
            .iter()
            .rev()
            .flat_map(|content| content.parts.iter().rev())
            .find_map(|part| match part {
                Part::FunctionResponse {
                    function_response, ..
                } => Some(function_response.clone()),
                _ => None,
            });
        let part = match last {
            None => {
                assert!(
                    serde_json::to_string(&request)
                        .unwrap()
                        .contains("overview_file_knowledge shows what Sovra already worked out"),
                    "every turn with folders says the findings exist"
                );
                call("overview_file_knowledge", json!({}), 0)
            }
            Some(r) if r.name == "overview_file_knowledge" => {
                let o = &r.response;
                assert_eq!(o["files_sorted"], 2, "{o}");
                assert_eq!(o["still_reading"], true);
                assert_eq!(o["life_areas"][0]["area"], "home");
                assert_eq!(o["relationship_types"][0]["relation"], "depends_on");
                assert_eq!(o["findings"][0]["kind"], "measurement");
                assert!(
                    o["findings"][0]["meaning"]
                        .as_str()
                        .unwrap()
                        .contains("unit")
                );
                call(
                    "list_file_findings",
                    json!({"kind": o["findings"][0]["kind"], "contains": "Orchid"}),
                    1,
                )
            }
            Some(r) if r.name == "list_file_findings" => {
                let page = &r.response;
                assert_eq!(page["next"], 9, "{page}");
                assert_eq!(page["findings"][0]["line"], 7);
                call(
                    "read_indexed_file",
                    json!({"reference": page["findings"][0]["reference"]}),
                    2,
                )
            }
            Some(r) => {
                assert_eq!(r.name, "read_indexed_file");
                assert_eq!(r.response["passage"]["text"], passage().text);
                Part::Text {
                    text: "The orchid budget is 420 dollars. [notes/budget.md:7]".into(),
                }
            }
        };
        let response = LlmResponse::new(Content {
            role: "model".into(),
            parts: vec![part],
        });
        Ok(Box::pin(futures::stream::once(async move { Ok(response) })))
    }
}

#[tokio::test]
async fn helper_uses_the_overview_and_findings_then_reads_the_source() {
    let reader = Arc::new(Reader::default());
    let catalog = Arc::new(SkillCatalog::default());
    let skill = catalog.find("file-findings").unwrap();
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), Arc::new(FindingsModel), vec![])
            .unwrap()
            .with_indexed_files(Some(reader.clone()))
            .unwrap()
            .with_skill_catalog(catalog.clone())
            .unwrap()
            .with_skill(skill)
            .unwrap();
    let (events, received) = async_channel::unbounded();
    harness
        .run_prompt("findings-test", "What is in my garden files?", &events)
        .await;
    let output: Vec<_> = std::iter::from_fn(|| received.try_recv().ok()).collect();
    assert!(
        output.iter().any(
            |event| matches!(event, Event::AgentChunk { text, .. } if text.contains("notes/budget.md:7"))
        ),
        "{output:?}"
    );
    assert!(
        reader
            .queries
            .lock()
            .expect("query log")
            .iter()
            .any(|q| q == "measurement:orchid")
    );
    assert!(
        harness
            .with_indexed_files(None)
            .unwrap()
            .with_skill(skill)
            .is_err()
    );
}

/// No passage says "weight", but Sovra read the weight log into findings.
#[derive(Debug, Default)]
struct Logbook {
    asked: std::sync::Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl IndexedFiles for Logbook {
    async fn findings(
        &self,
        query: sovra_core::file_index::automatic::FindingQuery,
    ) -> Result<sovra_core::file_index::automatic::FindingPage, IndexError> {
        let term = query.contains.clone().unwrap_or_default();
        self.asked
            .lock()
            .expect("asked")
            .push(format!("{}:{term}", query.kind.id()));
        let hit = term == "weight"
            && query.kind == sovra_core::knowledge_analysis::FindingKind::Chronology;
        Ok(sovra_core::file_index::automatic::FindingPage {
            items: hit
                .then(|| sovra_core::file_index::automatic::DiscoveredFinding {
                    id: 6,
                    kind: query.kind,
                    detail: "value · the day of 2 February 2026 · 1 reading · average 80.2 kg"
                        .into(),
                    path: "Home/weight-log.csv".into(),
                    line: 6,
                    reference: levy_passage().reference,
                })
                .into_iter()
                .collect(),
            next: None,
        })
    }
    async fn history(&self, _: FileHistoryQuery) -> Result<FileHistory, IndexError> {
        Err(IndexError("History is not used in this test.".into()))
    }
    async fn read_history(&self, _: HistoryPassageRef) -> Result<HistoricalPassage, IndexError> {
        Err(IndexError("History is not used in this test.".into()))
    }
    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        Ok(vec![chosen_folder()])
    }
    async fn catalogue(&self, _: CatalogQuery) -> Result<CatalogPage, IndexError> {
        Err(IndexError("Catalogue is not used in this test.".into()))
    }
    async fn search(&self, _: IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        Ok(Vec::new())
    }
    async fn read(&self, _: PassageRef) -> Result<IndexPassage, IndexError> {
        Err(IndexError("Reading is not used in this test.".into()))
    }
}

#[tokio::test]
async fn when_no_passage_matches_the_model_still_sees_related_findings() {
    let reader = Arc::new(Logbook::default());
    let model = Arc::new(QuestionModel {
        expect_passage: false,
        calls: AtomicUsize::new(0),
        seen: std::sync::Mutex::new(String::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(&AgentConfig::default(), model.clone(), vec![])
        .unwrap()
        .with_indexed_files(Some(reader.clone()))
        .unwrap();
    let (events, _received) = async_channel::unbounded();
    harness
        .run_prompt("logbook", "How has Sam's weight changed lately?", &events)
        .await;
    let seen = model.seen.lock().expect("seen request").clone();
    assert!(seen.contains("average 80.2 kg"), "{seen}");
    assert!(seen.contains("Home/weight-log.csv"));
    assert!(seen.contains("findings Sovra read automatically"));
    // Beside the question, not above the instructions, where a small model skipped it.
    let evidence = seen
        .find("Indexed folder passages chosen for this message follow")
        .expect("evidence");
    let question = seen
        .rfind("How has Sam's weight changed lately?")
        .expect("question");
    assert!(
        seen.find("You are Sovra").is_some_and(|i| i < evidence),
        "{seen}"
    );
    assert!(evidence < question);
    let asked = reader.asked.lock().expect("asked").clone();
    assert!(asked.contains(&"dated_series:sam".to_owned()), "{asked:?}");
    assert!(
        asked.contains(&"dated_series:weight".to_owned()),
        "{asked:?}"
    );
    assert!(asked.len() <= 12, "{asked:?}");
}

/// A model that was given no tools: it records what it was sent and answers.
struct PlainModel {
    sent: std::sync::Mutex<Vec<(String, usize)>>,
}

#[async_trait::async_trait]
impl Llm for PlainModel {
    fn name(&self) -> &'static str {
        "plain-test"
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        _: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        self.sent.lock().expect("request log").push((
            serde_json::to_string(&request).expect("request is JSON"),
            request.tools.len(),
        ));
        let mut response = LlmResponse::new(Content {
            role: "model".into(),
            parts: vec![Part::Text {
                text: "The orchid budget is 420 dollars.".into(),
            }],
        });
        response.finish_reason = Some(FinishReason::Stop);
        Ok(Box::pin(futures::stream::once(async { Ok(response) })))
    }
}

#[tokio::test]
async fn a_model_without_tools_still_reads_passages_from_the_question() {
    let reader = Arc::new(Reader::default());
    let model = Arc::new(PlainModel {
        sent: std::sync::Mutex::new(Vec::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(&AgentConfig::default(), model.clone(), vec![])
        .unwrap()
        .with_files(Arc::new(vec![]), false)
        .unwrap()
        .with_indexed_files(Some(reader.clone()))
        .unwrap();
    let (events, received) = async_channel::unbounded();
    harness
        .run_prompt("plain", "What is the orchid budget?", &events)
        .await;
    assert!(std::iter::from_fn(||received.try_recv().ok()).any(|event| matches!(event, Event::AgentChunk{text,..} if text.contains("`notes/budget.md` · line 7"))));
    let sent = model.sent.lock().expect("request log");
    let (text, tools) = sent.first().expect("the model was asked");
    assert_eq!(*tools, 0, "it is offered no tools");
    assert!(
        text.contains("The orchid budget is 420 dollars."),
        "the passage is in what it reads"
    );
    assert!(
        !text.contains("search_indexed_files"),
        "and it is not told about tools it does not have"
    );
    assert_eq!(reader.searches.load(Ordering::SeqCst), 1);
}
