//! Scoped, concurrent reads of the owner's connected sources.
mod map;
mod map_files;
use crate::{artifacts::ArtifactRuntime, recalling, remembering::MemoryControl};
use sovra_core::{
    Event, MemoryContext, MemorySearch, MemorySourceOrigin, MemoryStore,
    file_index::{FileIndex, IndexError, IndexPassage, IndexQuery},
    files::FileStore,
    knowledge_analysis::{Citation, Excerpt, Exploration, ExploreRequest, Language},
    projects::ProjectBook,
};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Sources {
    pub(crate) groups: crate::groups::GroupKnowledge,
    pub(crate) media: Option<Arc<dyn FileStore>>,
    pub(crate) files: Option<Arc<dyn FileIndex>>,
    pub(crate) indexed: Option<Arc<dyn sovra_core::file_index::IndexedFiles>>,
    pub(crate) memory: Option<Arc<dyn MemoryStore>>,
    pub(crate) control: MemoryControl,
    pub(crate) semantics: Option<Arc<crate::memory_semantic::SemanticMemory>>,
    pub(crate) artifacts: ArtifactRuntime,
}
pub(crate) struct Explorer {
    sources: Sources,
    events: async_channel::Sender<Event>,
    task: Option<tokio::task::JoinHandle<()>>,
    cpu: Arc<tokio::sync::Semaphore>,
    map_task: Option<tokio::task::JoinHandle<()>>,
}
/// Searches what the window's own search box searches, for somebody who is not
/// at the window. It takes its turn with the window's searches.
#[derive(Clone)]
pub(crate) struct Searcher {
    sources: Sources,
    cpu: Arc<tokio::sync::Semaphore>,
}

impl Searcher {
    pub(crate) async fn search(&self, query: &str) -> Result<Exploration, String> {
        let request = ExploreRequest {
            id: 0,
            query: query.to_owned(),
            options: sovra_core::knowledge_analysis::AnalysisOptions::default(),
        };
        self.sources.clone().read(request, self.cpu.clone()).await
    }
}

impl Explorer {
    pub(crate) fn searcher(&self) -> Searcher {
        Searcher {
            sources: self.sources.clone(),
            cpu: self.cpu.clone(),
        }
    }

    pub(crate) fn new(sources: Sources, events: async_channel::Sender<Event>) -> Self {
        Self {
            sources,
            events,
            task: None,
            map_task: None,
            cpu: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }
    pub(crate) fn search(&mut self, handle: &tokio::runtime::Handle, request: ExploreRequest) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        let sources = self.sources.clone();
        let events = self.events.clone();
        let cpu = self.cpu.clone();
        self.task = Some(handle.spawn(async move {
            let request_id = request.id;
            let result = sources.read(request, cpu).await;
            let _ = events.send(Event::Explored { request_id, result }).await;
        }));
    }
}
impl Drop for Explorer {
    fn drop(&mut self) {
        if let Some(task) = self.map_task.take() {
            task.abort();
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Sources {
    async fn read(
        self,
        request: ExploreRequest,
        cpu: Arc<tokio::sync::Semaphore>,
    ) -> Result<Exploration, String> {
        request.options.validate().map_err(str::to_owned)?;
        let query = IndexQuery {
            text: request.query.clone(),
            roots: vec![],
            path_prefix: None,
            limit: 6,
        };
        query.validate().map_err(|e| e.0)?;
        let book = self.control.projects().book().await?;
        let revision = (self.control.pause_epoch(), self.control.recall_revision());
        let language = request.options.language;
        let (files, personal, artifacts) = tokio::join!(
            self.folders(query, language, book.clone()),
            self.personal(&request.query, language, &book),
            self.artifacts.excerpts(request.query.clone(), language)
        );
        let mut excerpts = Vec::new();
        let mut notices = Vec::new();
        let files = files.map(|(hits, warnings)| {
            notices.extend(warnings);
            hits
        });
        for (name, result) in [
            ("Folders", files),
            ("About you", personal),
            ("Artifacts", artifacts),
        ] {
            match result {
                Ok(hits) => excerpts.extend(hits),
                Err(message) => notices.push(format!("{name} · {message}")),
            }
        }
        let permit = cpu
            .acquire_owned()
            .await
            .map_err(|_| "Analysis stopped.".to_owned())?;
        // Read now, so readings count on the person's clock even after a move.
        let zone = crate::user_zone();
        let projects = book.clone();
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            excerpts.extend(projects.project_excerpts(&request.query));
            if let Some(media) = self.media {
                for excerpt in &mut excerpts {
                    if matches!(excerpt.citation, Citation::Artifact { .. })
                        && excerpt.wording.trim_start().starts_with("<svg")
                    {
                        excerpt.mask =
                            media.binary_mask("image/svg+xml", excerpt.wording.as_bytes());
                    }
                }
            }
            Exploration::from_excerpts(excerpts, &request.options, &zone, notices)
        })
        .await
        .map_err(|_| "Analysis was interrupted.".to_owned())?
        .map_err(str::to_owned)?;
        if !self
            .control
            .projects()
            .current()
            .is_some_and(|current| Arc::ptr_eq(&book, &current))
        {
            return Err(
                "Projects changed during this search. Search again for current wording.".into(),
            );
        }
        if revision != (self.control.pause_epoch(), self.control.recall_revision()) {
            return Err(
                "Saved details changed during this search. Search again for current wording."
                    .into(),
            );
        }
        Ok(result)
    }
    async fn folders(
        &self,
        mut query: IndexQuery,
        language: Language,
        book: Arc<ProjectBook>,
    ) -> Result<(Vec<Excerpt>, Vec<String>), String> {
        let Some(store) = self.files.clone() else {
            return Ok((vec![], vec![]));
        };
        let limit = query.limit;
        if !book.all().is_empty() {
            // Filter out deleted/disabled project folders after searching, so
            // pull a wider candidate set before capping back to `limit`.
            query.limit = sovra_core::file_index::MAX_SEARCH_RESULTS;
        }
        let report = if let Some(reader) = &self.indexed {
            Some(reader.search_report(query.clone()).await.map_err(|e| e.0)?)
        } else {
            None
        };
        tokio::task::spawn_blocking(move || {
            let mut sources = Vec::new();
            let mut complete_tables = std::collections::BTreeSet::new();
            let (hits, notices) = folder_hits(store.as_ref(), &query, language, report)?;
            let references: Vec<_> = hits.into_iter().map(|hit| hit.reference).collect();
            let roots = if book.all().is_empty() {
                None
            } else {
                Some(store.list()?)
            };
            for hit in store.read_distinct(&references)? {
                if sources.len() >= limit {
                    break;
                }
                let projects = if let Some(roots) = &roots {
                    let Some(names) = roots
                        .iter()
                        .find(|root| root.id == hit.reference.root_id)
                        .and_then(|root| book.file_projects(&root.path, &hit.path))
                    else {
                        continue;
                    };
                    names
                } else {
                    Vec::new()
                };
                let extension = hit.path.rsplit_once('.').map(|(_, ext)| ext);
                let tabular = extension
                    .is_some_and(|ext| ["csv", "tsv"].iter().any(|v| ext.eq_ignore_ascii_case(v)));
                if tabular && complete_tables.contains(&hit.reference.version_id) {
                    continue;
                }
                let mask = if hit.mime_type.starts_with("image/") {
                    store.binary_mask(&hit.reference)?
                } else {
                    None
                };
                let table = if tabular {
                    store.table_wording(&hit.reference)?
                } else {
                    None
                };
                let version = hit.reference.version_id.clone();
                let mut source = file_excerpt(hit);
                if let Some(whole) = table {
                    complete_tables.insert(version);
                    source.first_line = 1;
                    source.provenance = format!(
                        "Indexed table · extracted lines 1–{} · {}",
                        whole.lines().count(),
                        source.provenance
                    );
                    source.wording = whole;
                }
                if !projects.is_empty() {
                    source.provenance = format!("{} · {}", projects.join(", "), source.provenance);
                }
                source.mask = mask;
                sources.push(source);
            }
            Ok::<_, IndexError>((sources, notices))
        })
        .await
        .map_err(|_| "Folder search was interrupted.".to_owned())?
        .map_err(|e| e.0)
    }
    async fn personal(
        &self,
        text: &str,
        language: Language,
        book: &ProjectBook,
    ) -> Result<Vec<Excerpt>, String> {
        let Some(reader) = recalling::reader(
            self.memory.as_ref(),
            &self.control,
            self.semantics.clone(),
            crate::projects::Viewer::Owner,
        ) else {
            return Ok(vec![]);
        };
        let query = MemorySearch {
            text: text.into(),
            ..Default::default()
        };
        let recalled = if (language != Language::English
            || sovra_core::knowledge_analysis::is_identifier(text))
            && let Some(store) = &self.memory
        {
            let sources = store
                .search_source_language(query, crate::now(), language)
                .await
                .map_err(|e| e.to_string())?;
            let mut found = MemoryContext::default();
            found.sources = sources;
            found
        } else {
            reader.search(query).await.map_err(|e| e.to_string())?
        };
        if recalled.memories.is_empty()
            && recalled.sources.is_empty()
            && let Some(notice) = recalled.notice
        {
            return Err(notice);
        }
        let from = |session: &str| match book.of_chat(session) {
            None => Some(String::new()),
            Some(project) if project.is_active() => Some(format!("{} · ", project.name)),
            Some(_) => None,
        };
        let mut excerpts = Vec::new();
        for item in recalled
            .sources
            .into_iter()
            .filter(|s| s.origin == MemorySourceOrigin::UserStatement)
        {
            let Some(project) = from(&item.conversation) else {
                continue;
            };
            let standing = if item.support_changed {
                " · supporting details changed"
            } else {
                ""
            };
            let provenance = format!(
                "{project}Original statement · {} · version {} · bytes {}–{}{standing}",
                item.citation, item.version, item.start, item.end
            );
            excerpts.push(Excerpt {
                mask: None,
                citation: Citation::User {
                    source_id: item.source_id,
                    citation: item.citation,
                    recorded: item.source_time,
                },
                title: "Your statement".into(),
                provenance,
                wording: item.quote,
                first_line: 1,
            });
        }
        for item in recalled.memories {
            if excerpts.iter().any(|e| e.wording == item.quote && matches!(&e.citation, Citation::User { source_id, .. } if source_id.0 == item.source_id)) {
                continue;
            }
            let Some(project) = from(&item.conversation) else {
                continue;
            };
            let standing = if item.interpretation {
                "model interpretation"
            } else {
                "saved claim"
            };
            let provenance = format!(
                "{project}Quoted source for {} · {standing} · learned {}",
                item.citation,
                iso_time(item.learned_at)
            );
            excerpts.push(Excerpt {
                mask: None,
                citation: Citation::User {
                    source_id: sovra_core::EpisodeId(item.source_id),
                    citation: item.citation,
                    recorded: item.source_time,
                },
                title: "Saved detail".into(),
                provenance,
                wording: item.quote,
                first_line: 1,
            });
        }
        Ok(excerpts)
    }
}
/// When something was learned, on the person's clock with its offset written.
fn iso_time(at: sovra_core::Timestamp) -> String {
    crate::user_zone().rfc3339(at)
}
fn folder_hits(
    store: &dyn FileIndex,
    query: &IndexQuery,
    language: Language,
    report: Option<sovra_core::file_index::semantic::SearchReport>,
) -> Result<(Vec<IndexPassage>, Vec<String>), IndexError> {
    if let Some(report) = report {
        if language == Language::English {
            // `search_report` already fuses English word matching with meaning search.
            Ok((report.passages, report.notices))
        } else {
            // Retain language-aware word matching alongside the shared chat search.
            let words = store.search_language(query, language)?;
            Ok((
                sovra_core::file_index::semantic::fuse_passages(
                    vec![report.passages, words],
                    query.limit,
                ),
                report.notices,
            ))
        }
    } else {
        Ok((store.search_language(query, language)?, vec![]))
    }
}

fn file_excerpt(hit: IndexPassage) -> Excerpt {
    let wording = sovra_core::file_index::passage_wording(&hit.text);
    Excerpt {
        mask: None,
        citation: Citation::File {
            reference: hit.reference,
            observed: hit.observed_at,
        },
        title: hit.path,
        provenance: format!(
            "Indexed file · lines {}–{}{}",
            hit.start_line,
            hit.end_line,
            hit.note.map_or_else(String::new, |n| format!(" · {n}"))
        ),
        wording: wording.into(),
        first_line: hit.start_line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::file_index::{
        CatalogPage, CatalogQuery, FileHistory, FileHistoryQuery, HistoricalPassage,
        HistoryPassageRef, IndexChanges, IndexWatch, IndexedRoot, PassageRef, ScanObserver,
        ScanOptions, semantic::SearchReport,
    };
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Debug)]
    struct CountingStore {
        lexical_calls: AtomicUsize,
        lexical_hit: IndexPassage,
    }

    impl FileIndex for CountingStore {
        fn list(&self) -> Result<Vec<IndexedRoot>, IndexError> {
            Ok(vec![])
        }
        fn recover(&self) -> Result<(), IndexError> {
            Ok(())
        }
        fn add_root(&self, _: &Path) -> Result<IndexedRoot, IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn set_auto_refresh(&self, _: &str, _: bool) -> Result<(), IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn set_scan_options(&self, _: &str, _: ScanOptions) -> Result<(), IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn set_train_ok(&self, _: &str, _: bool) -> Result<(), IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn watch(
            &self,
            _: &IndexedRoot,
            _: Arc<dyn IndexChanges>,
        ) -> Result<Box<dyn IndexWatch>, IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn remove(&self, _: &str) -> Result<(), IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn scan(&self, _: &str, _: &dyn ScanObserver) -> Result<IndexedRoot, IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn search(&self, _: &IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
            Ok(vec![])
        }
        fn search_language(
            &self,
            _: &IndexQuery,
            _: Language,
        ) -> Result<Vec<IndexPassage>, IndexError> {
            self.lexical_calls.fetch_add(1, Ordering::SeqCst);
            Ok(vec![self.lexical_hit.clone()])
        }
        fn read(&self, _: &PassageRef) -> Result<IndexPassage, IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn read_distinct(&self, _: &[PassageRef]) -> Result<Vec<IndexPassage>, IndexError> {
            Ok(vec![])
        }
        fn catalogue(&self, _: &CatalogQuery) -> Result<CatalogPage, IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn history(&self, _: &FileHistoryQuery) -> Result<FileHistory, IndexError> {
            Err(IndexError("unused in test".into()))
        }
        fn read_history(&self, _: &HistoryPassageRef) -> Result<HistoricalPassage, IndexError> {
            Err(IndexError("unused in test".into()))
        }
    }

    fn passage(id: &str) -> IndexPassage {
        IndexPassage {
            reference: PassageRef {
                root_id: "root".into(),
                file_id: id.into(),
                version_id: "v1".into(),
                ordinal: 0,
            },
            path: format!("{id}.txt"),
            text: id.into(),
            start_line: 1,
            end_line: 1,
            mime_type: "text/plain".into(),
            note: None,
            observed_at: 1,
            modified_at: None,
        }
    }

    #[test]
    fn english_folder_search_uses_search_report_without_double_counting_lexical() {
        let store = CountingStore {
            lexical_calls: AtomicUsize::new(0),
            lexical_hit: passage("lexical"),
        };
        let query = IndexQuery {
            text: "my CV".into(),
            roots: vec![],
            path_prefix: None,
            limit: 6,
        };
        let report = SearchReport {
            passages: vec![passage("semantic")],
            notices: vec!["notice".into()],
        };
        let (hits, notices) = folder_hits(&store, &query, Language::English, Some(report)).unwrap();
        assert_eq!(store.lexical_calls.load(Ordering::SeqCst), 0);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "semantic.txt");
        assert_eq!(notices, vec!["notice".to_owned()]);
    }

    #[test]
    fn non_english_folder_search_still_fuses_language_word_matching() {
        let store = CountingStore {
            lexical_calls: AtomicUsize::new(0),
            lexical_hit: passage("french"),
        };
        let query = IndexQuery {
            text: "facture".into(),
            roots: vec![],
            path_prefix: None,
            limit: 6,
        };
        let report = SearchReport {
            passages: vec![passage("semantic")],
            notices: vec![],
        };
        let (hits, _) = folder_hits(&store, &query, Language::French, Some(report)).unwrap();
        assert_eq!(store.lexical_calls.load(Ordering::SeqCst), 1);
        assert_eq!(hits.len(), 2);
    }
}
