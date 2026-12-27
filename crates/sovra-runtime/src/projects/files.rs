//! The folder reader a conversation gets: the same index, seen through the
//! project rules. Each call asks for the rules again, so moving a chat or
//! switching a file off takes effect in the middle of a reply.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use sovra_core::file_index::{
    CatalogGroupBy, CatalogPage, CatalogQuery, FileHistory, FileHistoryQuery, HistoricalPassage,
    HistoryPassageRef, IndexError, IndexPassage, IndexQuery, IndexedFiles, IndexedRoot,
    MAX_SEARCH_RESULTS, PassageRef,
    automatic::{DiscoveryOverview, FindingPage, FindingQuery},
    graph::{GraphDraft, GraphEvidence, GraphOrigin, GraphPage, GraphQuery, KnowledgeProposal},
    semantic::SearchReport,
};
use sovra_core::projects::FileScope;

use super::ProjectGate;

const ELSEWHERE: &str =
    "That folder or file is not available in this chat. Use the folders listed for this chat.";
/// Pages of findings read to fill one page after other projects' are left out.
const FINDING_PAGES: usize = 5;

pub(super) struct ScopedFiles {
    pub(super) inner: Arc<dyn IndexedFiles>,
    pub(super) gate: ProjectGate,
    pub(super) session: Option<String>,
}

impl std::fmt::Debug for ScopedFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScopedFiles").finish_non_exhaustive()
    }
}

pub(super) struct Allowed {
    scope: FileScope,
    /// Connected folders this chat may read something in, by index ID.
    roots: BTreeMap<String, PathBuf>,
}

impl Allowed {
    pub(super) fn one(scope: FileScope, id: String, root: PathBuf) -> Self {
        Self {
            scope,
            roots: BTreeMap::from([(id, root)]),
        }
    }

    pub(super) fn file(&self, root_id: &str, path: &str) -> bool {
        self.roots
            .get(root_id)
            .is_some_and(|root| self.scope.allows(root, path))
    }

    /// Folders inside the readable ones that this chat may not read, so a
    /// listing leaves them out of its counts as well as its names.
    pub(super) fn hidden(&self) -> Vec<(String, String)> {
        let walled: Vec<&PathBuf> = match &self.scope {
            FileScope::Ordinary { private } => private.iter().collect(),
            FileScope::Project { sources, .. } => sources
                .iter()
                // The closest thing decides, so a folder with something
                // switched on inside it is not left out whole. A file's path
                // followed by `/` matches nothing.
                .filter(|(path, on)| {
                    !*on && !sources
                        .iter()
                        .any(|(inner, on)| *on && inner != path && inner.starts_with(path))
                })
                .map(|(path, _)| path)
                .collect(),
        };
        let mut hidden = Vec::new();
        for (id, root) in &self.roots {
            for folder in &walled {
                let Ok(inside) = folder.strip_prefix(root) else {
                    continue;
                };
                let parts: Vec<_> = inside
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect();
                if !parts.is_empty() {
                    hidden.push((id.clone(), format!("{}/", parts.join("/"))));
                }
            }
        }
        hidden
    }

    fn root(&self, root_id: &str) -> Result<(), IndexError> {
        if self.roots.contains_key(root_id) {
            Ok(())
        } else {
            Err(elsewhere())
        }
    }

    /// The folders to ask for. `None` when there is nothing to read: an empty
    /// list would mean every folder to the index.
    fn narrow(&self, asked: &[String]) -> Result<Option<Vec<String>>, IndexError> {
        if asked.is_empty() {
            return Ok((!self.roots.is_empty()).then(|| self.roots.keys().cloned().collect()));
        }
        let kept: Vec<String> = asked
            .iter()
            .filter(|id| self.roots.contains_key(*id))
            .cloned()
            .collect();
        if kept.is_empty() {
            return Err(elsewhere());
        }
        Ok(Some(kept))
    }

    fn nothing(&self) -> String {
        match &self.scope {
            FileScope::Project { name, sources, .. } if sources.iter().any(|(_, on)| *on) => format!(
                "The project {name} has enabled sources but their index is unavailable or still being prepared. Check Projects for reading status. Do not report an empty project."
            ),
            FileScope::Project { name, sources, .. } if !sources.is_empty()=>format!("All file sources in {name} are switched off. Turn one on in Projects."),
            FileScope::Project { name, .. } => format!("The project {name} has no files to read yet. The person can press Add in the project. Check saved work and the board separately."),
            FileScope::Ordinary { .. } => {
                "No connected folder is available in this chat. Folders kept to a project are read only in that project's chats.".into()
            }
        }
    }
}

fn elsewhere() -> IndexError {
    IndexError(ELSEWHERE.into())
}

impl ScopedFiles {
    /// `None` when there is nothing to hold back, which is every chat of a
    /// person without projects.
    async fn allowed(&self) -> Result<Option<Allowed>, IndexError> {
        let scope = self
            .gate
            .files(self.session.as_deref())
            .await
            .map_err(IndexError)?;
        if matches!(&scope, FileScope::Ordinary { private } if private.is_empty()) {
            return Ok(None);
        }
        let roots = self
            .inner
            .folders()
            .await?
            .into_iter()
            .filter(|root| scope.allows_root(&root.path))
            .map(|root| (root.id, root.path))
            .collect();
        Ok(Some(Allowed { scope, roots }))
    }
}

#[async_trait::async_trait]
impl IndexedFiles for ScopedFiles {
    async fn citation_path(&self, passage: &IndexPassage) -> Result<String, IndexError> {
        let Some(allowed) = self.allowed().await? else {
            return Ok(passage.path.clone());
        };
        if !allowed.file(&passage.reference.root_id, &passage.path) {
            return Err(elsewhere());
        }
        let root = allowed
            .roots
            .get(&passage.reference.root_id)
            .ok_or_else(elsewhere)?;
        if let FileScope::Project { home, .. } = &allowed.scope
            && home.as_ref() != Some(root)
            && let Some(folder) = root.file_name()
        {
            return Ok(format!("{}/{}", folder.to_string_lossy(), passage.path));
        }
        Ok(passage.path.clone())
    }

    async fn propose_knowledge(
        &self,
        draft: GraphDraft,
        origin: GraphOrigin,
    ) -> Result<KnowledgeProposal, IndexError> {
        for reference in &draft.evidence {
            self.read(reference.clone()).await?;
        }
        self.inner.propose_knowledge(draft, origin).await
    }

    async fn knowledge(&self, mut query: GraphQuery) -> Result<GraphPage, IndexError> {
        let Some(allowed) = self.allowed().await? else {
            return self.inner.knowledge(query).await;
        };
        let Some(roots) = allowed.narrow(&query.roots)? else {
            return Err(IndexError(allowed.nothing()));
        };
        query.roots = roots;
        let mut page = self.inner.knowledge(query).await?;
        let seen: BTreeSet<u64> = page
            .sources
            .iter()
            .filter(|source| allowed.file(&source.reference.root_id, &source.path))
            .map(|source| source.id)
            .collect();
        let before = page.sources.len();
        page.sources.retain(|source| seen.contains(&source.id));
        if page.sources.len() != before {
            // A statement resting on a file this chat may not read goes with it.
            let supported = |evidence: &[u64]| evidence.iter().all(|id| seen.contains(id));
            page.entities.retain(|entity| supported(&entity.evidence));
            page.relations
                .retain(|relation| supported(&relation.evidence));
        }
        Ok(page)
    }

    async fn knowledge_evidence(&self, id: u64) -> Result<GraphEvidence, IndexError> {
        let evidence = self.inner.knowledge_evidence(id).await?;
        match self.allowed().await? {
            Some(allowed)
                if !allowed.file(&evidence.source.reference.root_id, &evidence.source.path) =>
            {
                Err(elsewhere())
            }
            _ => Ok(evidence),
        }
    }

    async fn discoveries(&self) -> Result<DiscoveryOverview, IndexError> {
        let mut overview = self.inner.discoveries().await?;
        let Some(allowed) = self.allowed().await? else {
            return Ok(overview);
        };
        // The totals count every folder together, so they cannot be shown for
        // some of them. What can be placed is kept.
        overview.kinds.clear();
        overview.areas.clear();
        overview.counts.clear();
        overview.subjects.clear();
        overview.predicates.clear();
        overview.roots = allowed
            .roots
            .values()
            .map(|path| path.display().to_string())
            .collect();
        overview
            .examples
            .retain(|found| allowed.file(&found.reference.root_id, &found.path));
        Ok(overview)
    }

    async fn findings(&self, mut query: FindingQuery) -> Result<FindingPage, IndexError> {
        let Some(allowed) = self.allowed().await? else {
            return self.inner.findings(query).await;
        };
        let mut kept = FindingPage::default();
        for _ in 0..FINDING_PAGES {
            let page = self.inner.findings(query.clone()).await?;
            kept.items.extend(
                page.items
                    .into_iter()
                    .filter(|found| allowed.file(&found.reference.root_id, &found.path)),
            );
            kept.next = page.next;
            query.before = page.next;
            if !kept.items.is_empty() || kept.next.is_none() {
                break;
            }
        }
        Ok(kept)
    }

    async fn search_report(&self, mut query: IndexQuery) -> Result<SearchReport, IndexError> {
        let Some(allowed) = self.allowed().await? else {
            return self.inner.search_report(query).await;
        };
        let Some(roots) = allowed.narrow(&query.roots)? else {
            return Ok(SearchReport {
                passages: Vec::new(),
                notices: vec![allowed.nothing()],
            });
        };
        query.roots = roots;
        // Some hits may be left out below, so look for more than asked.
        let limit = std::mem::replace(&mut query.limit, MAX_SEARCH_RESULTS);
        let mut report = self.inner.search_report(query).await?;
        report
            .passages
            .retain(|passage| allowed.file(&passage.reference.root_id, &passage.path));
        report.passages.truncate(limit);
        Ok(report)
    }

    async fn history(&self, query: FileHistoryQuery) -> Result<FileHistory, IndexError> {
        let allowed = self.allowed().await?;
        if let Some(allowed) = &allowed {
            allowed.root(&query.root_id)?;
        }
        let history = self.inner.history(query).await?;
        match allowed {
            Some(allowed)
                if !allowed.file(&history.root_id, &history.current_path)
                    || history
                        .observations
                        .iter()
                        .any(|seen| !allowed.file(&history.root_id, &seen.path)) =>
            {
                Err(elsewhere())
            }
            _ => Ok(history),
        }
    }

    async fn read_history(
        &self,
        reference: HistoryPassageRef,
    ) -> Result<HistoricalPassage, IndexError> {
        let allowed = self.allowed().await?;
        if let Some(allowed) = &allowed {
            allowed.root(&reference.root_id)?;
        }
        let found = self.inner.read_history(reference).await?;
        match allowed {
            Some(allowed) if !allowed.file(&found.reference.root_id, &found.passage.path) => {
                Err(elsewhere())
            }
            _ => Ok(found),
        }
    }

    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        let mut folders = self.inner.folders().await?;
        if let Some(allowed) = self.allowed().await? {
            // A scan can include a switched-off child folder or note.
            // Its progress path and diagnostic strings are not scoped.
            for folder in &mut folders {
                folder.progress.current = None;
                folder.progress.activity = None;
                folder.issues.clear();
            }
            folders.retain(|root| allowed.roots.contains_key(&root.id));
        }
        Ok(folders)
    }

    async fn catalogue(&self, mut query: CatalogQuery) -> Result<CatalogPage, IndexError> {
        let Some(allowed) = self.allowed().await? else {
            return self.inner.catalogue(query).await;
        };
        let Some(roots) = allowed.narrow(&query.filter.roots)? else {
            return Err(IndexError(allowed.nothing()));
        };
        query.filter.roots = roots;
        query.filter.hidden = allowed.hidden();
        if let FileScope::Project {
            home: Some(home),
            sources,
            ..
        } = &allowed.scope
            && let Some((id, _)) = allowed.roots.iter().find(|(_, path)| *path == home)
        {
            let paths = sources
                .iter()
                .filter(|(_, on)| *on)
                .filter_map(|(file, _)| file.strip_prefix(home).ok())
                .filter_map(|path| path.to_str().map(str::to_owned))
                .collect();
            query.filter.only_files = Some((id.clone(), paths));
        }
        let by_directory = query.group_by == Some(CatalogGroupBy::Directory);
        let mut page = self.inner.catalogue(query).await?;
        let listed = page.files.len();
        page.files
            .retain(|file| allowed.file(&file.root_id, &file.path));
        let left_out = u64::try_from(listed - page.files.len()).unwrap_or(u64::MAX);
        page.total_files = page.total_files.saturating_sub(left_out);
        if by_directory {
            page.groups.retain(|group| {
                group.root_id.as_ref().is_none_or(|root_id| {
                    // Any name works: only the folder it would be in matters.
                    let inside = format!("{}/file", group.key);
                    allowed
                        .roots
                        .get(root_id)
                        .is_some_and(|root| match &allowed.scope {
                            FileScope::Ordinary { .. } => allowed.scope.allows(root, &inside),
                            // A folder stays listed when it can be read, or
                            // when something inside it can.
                            FileScope::Project { sources, .. } => {
                                allowed.scope.allows(root, &inside)
                                    || sources.iter().any(|(path, on)| {
                                        *on && path.starts_with(sovra_core::projects::inside(
                                            root, &group.key,
                                        ))
                                    })
                            }
                        })
                })
            });
        }
        Ok(page)
    }

    async fn search(&self, query: IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        Ok(self.search_report(query).await?.passages)
    }

    async fn read(&self, reference: PassageRef) -> Result<IndexPassage, IndexError> {
        let allowed = self.allowed().await?;
        if let Some(allowed) = &allowed {
            allowed.root(&reference.root_id)?;
        }
        let passage = self.inner.read(reference).await?;
        match allowed {
            Some(allowed) if !allowed.file(&passage.reference.root_id, &passage.path) => {
                Err(elsewhere())
            }
            _ => Ok(passage),
        }
    }
}
