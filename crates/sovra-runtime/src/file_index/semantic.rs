//! Owned background embedding work, explicit consent and hybrid retrieval.

use async_channel::Sender;
use sovra_core::{
    BuiltInSearchHelper, Event,
    file_index::{
        FileIndex, IndexError, IndexEvent, IndexPassage, IndexQuery,
        semantic::{
            FolderSearchHelper, PendingCursor, SearchReport, SemanticIndex, SemanticLeg,
            SemanticSetting, SemanticStatus, TextEmbedder, retrieval_report_for_query,
        },
    },
};
use sovra_providers::{HttpEmbedder, ModelRepository};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug)]
pub(super) struct Service {
    store: Arc<dyn FileIndex>,
    repository: Option<ModelRepository>,
    built_in: Option<BuiltInSearchHelper>,
    blocked: Mutex<BTreeSet<String>>,
    changed: tokio::sync::watch::Sender<u64>,
}

/// When the next round of work follows.
#[derive(Clone, Copy)]
enum Next {
    /// At once: a setting changed.
    Work,
    /// Very short yield: only local built-in folders still have backlog.
    LocalSoon,
    /// After a short pause: a remote service folder or an error needs backoff.
    Soon,
    /// When a folder's content changed.
    Rest,
}

pub(super) struct Runtime {
    pub(super) service: Arc<Service>,
    commands: Sender<(String, Option<FolderSearchHelper>)>,
    task: tokio::task::JoinHandle<()>,
}

impl Runtime {
    pub(super) fn start(
        store: Arc<dyn FileIndex>,
        repository: Option<ModelRepository>,
        built_in: Option<BuiltInSearchHelper>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
        wake: super::discovery::Wake,
    ) -> Self {
        let service = Arc::new(Service {
            store,
            repository,
            built_in,
            blocked: Mutex::new(BTreeSet::new()),
            changed: tokio::sync::watch::channel(0).0,
        });
        let (commands, receiver) =
            async_channel::bounded::<(String, Option<FolderSearchHelper>)>(16);
        let task = handle.spawn({
            let service = service.clone();
            async move {
                let _ = events.send(Event::FileIndex(IndexEvent::SearchHelper(service.built_in.as_ref().map(|helper| helper.model.clone())))).await;
                let mut changes = service.changed.subscribe();
                let mut errors = BTreeMap::<u64,String>::new();
                // Where each folder's look for passages to embed stopped.
                let mut places = BTreeMap::<u64, PendingCursor>::new();
                // What the page was last told, so unchanged progress is not re-sent.
                let mut told = None::<Vec<SemanticStatus>>;
                let mut next = Next::Work;
                loop {
                    let work = async {
                        match next {
                            Next::Work => {}
                            Next::LocalSoon => tokio::time::sleep(Duration::from_millis(50)).await,
                            Next::Soon => tokio::time::sleep(Duration::from_secs(2)).await,
                            // Also how a newly added folder adopts local search
                            // without a service-selection command.
                            Next::Rest => wake.rest().await,
                        }
                        cycle(service.clone(), &events, &mut errors, &mut places, &mut told).await
                    };
                    tokio::select! {
                        biased;
                        command = receiver.recv() => {
                            let Ok((root, target)) = command else { break; };
                            let result = configure(service.clone(), root.clone(), target).await;
                            if let Err(error) = result {
                                let _ = events.try_send(Event::FileIndex(IndexEvent::Error(error.to_string())));
                            } else {
                                service.blocked.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&root);
                                errors.clear();
                            }
                            changes.borrow_and_update();
                            next = Next::Work;
                        }
                        _ = changes.changed() => { next = Next::Work; }
                        after = work => { next = after; }
                    }
                }
            }
        });
        Self {
            service,
            commands,
            task,
        }
    }

    pub(super) fn revoke(&self, root: &str) {
        self.service
            .blocked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(root.to_owned());
        self.service.changed.send_modify(|v| *v = v.wrapping_add(1));
    }

    pub(super) fn configure(
        &self,
        root: String,
        target: Option<FolderSearchHelper>,
    ) -> Result<(), IndexError> {
        self.revoke(&root);
        self.commands.try_send((root, target)).map_err(|_| {
            IndexError("Too many semantic settings changes. Wait briefly and retry.".into())
        })
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn capability(store: &dyn FileIndex) -> Result<&dyn SemanticIndex, IndexError> {
    store
        .semantic()
        .ok_or_else(|| IndexError("This index does not support semantic search.".into()))
}

async fn configure(
    service: Arc<Service>,
    root: String,
    target: Option<FolderSearchHelper>,
) -> Result<(), IndexError> {
    super::retrieve(move || {
        if let Some(target) = &target {
            service.resolve_embedder(target)?;
        }
        capability(service.store.as_ref())?.configure(&root, target.as_ref())
    })
    .await
}

impl Service {
    fn resolve_embedder(
        &self,
        target: &FolderSearchHelper,
    ) -> Result<Arc<dyn TextEmbedder>, IndexError> {
        match target {
            FolderSearchHelper::BuiltIn { model } => self
                .built_in
                .as_ref()
                .filter(|helper| helper.model == *model)
                .map(|helper| helper.embedder.clone())
                .ok_or_else(|| {
                    IndexError(
                        "The built-in search helper is unavailable in this copy of Sovra.".into(),
                    )
                }),
            FolderSearchHelper::Service(target) => {
                let repository = self.repository.as_ref().ok_or_else(|| {
                    IndexError("Set up this search service in Models first.".into())
                })?;
                Ok(Arc::new(HttpEmbedder::from_repository(repository, target)?))
            }
        }
    }

    fn allowed(&self, root: &str) -> bool {
        !self
            .blocked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(root)
    }

    async fn settings(self: &Arc<Self>) -> Result<Vec<SemanticSetting>, IndexError> {
        let store = self.store.clone();
        super::retrieve(move || capability(store.as_ref())?.settings()).await
    }

    async fn embedder(
        self: &Arc<Self>,
        setting: &SemanticSetting,
    ) -> Result<Arc<dyn TextEmbedder>, IndexError> {
        let service = self.clone();
        let setting = setting.clone();
        super::retrieve(move || {
            if !service.allowed(&setting.root_id) {
                return Err(IndexError(
                    "Semantic search was disabled for this folder.".into(),
                ));
            }
            // The passages go to this service only while it is still the chosen one.
            if !capability(service.store.as_ref())?
                .settings()?
                .contains(&setting)
            {
                return Err(IndexError(
                    "Semantic search permission changed. Search again after choosing a model."
                        .into(),
                ));
            }
            service.resolve_embedder(&setting.target)
        })
        .await
    }

    pub(super) async fn search(
        self: &Arc<Self>,
        query: IndexQuery,
    ) -> Result<SearchReport, IndexError> {
        query.validate()?;
        let mut changes = self.changed.subscribe();
        let candidate_limit = query
            .limit
            .saturating_mul(4)
            .clamp(16, sovra_core::file_index::MAX_SEARCH_RESULTS);
        let candidate_query = IndexQuery {
            limit: candidate_limit,
            ..query.clone()
        };
        let store = self.store.clone();
        let keyword_query = candidate_query.clone();
        let lexical_fut = super::retrieve(move || store.search(&keyword_query));
        let semantic_fut = async {
            tokio::select! {
                biased;
                _ = changes.changed() => Err(IndexError("Semantic settings changed during this search. Word matches are still included.".into())),
                result = tokio::time::timeout(Duration::from_secs(10), self.semantic_legs(&candidate_query)) => result.unwrap_or_else(|_| Err(IndexError("Search by meaning took too long. Word matches are still included.".into()))),
            }
        };
        let (keywords_result, semantic) = tokio::join!(lexical_fut, semantic_fut);
        let keywords = keywords_result?;
        let (semantic_legs, configured) = match semantic {
            Ok(ready) => ready,
            Err(error) => (
                vec![SemanticLeg {
                    passages: Vec::new(),
                    embedded: 0,
                    total: 0,
                    unavailable: Some(error.to_string()),
                }],
                true,
            ),
        };
        let mut report = retrieval_report_for_query(
            &query.text,
            keywords,
            semantic_legs,
            sovra_core::file_index::MAX_SEARCH_RESULTS,
            configured,
        );
        let store = self.store.clone();
        let roots = match super::retrieve(move || store.list()).await {
            Ok(roots) => roots,
            Err(error) => {
                report.notices.push(format!("Folder coverage could not be checked ({error}). Available matches are included; no match is not proof a file is absent."));
                vec![]
            }
        };
        for root in roots
            .iter()
            .filter(|root| query.roots.is_empty() || query.roots.contains(&root.id))
        {
            if root.status != sovra_core::file_index::IndexStatus::Ready
                || root.progress.skipped > 0
                || root.progress.failed > 0
                || !root.issues.is_empty()
            {
                report.notices.push(format!("{}: folder reading is incomplete or has items to review. Open Knowledge → Folders to check progress and retry unread files.", root.path.display()));
            }
        }
        // Network work may outlive a scan or removal. Resolve every final citation
        // against current grants/versions immediately before returning it.
        let store = self.store.clone();
        let passages = report.passages;
        report.passages = super::retrieve(move || {
            let references: Vec<_> = passages
                .into_iter()
                .map(|passage| passage.reference)
                .collect();
            store.read_distinct(&references)
        })
        .await?;
        report.passages.truncate(query.limit);
        Ok(report)
    }

    async fn semantic_legs(
        self: &Arc<Self>,
        query: &IndexQuery,
    ) -> Result<(Vec<SemanticLeg>, bool), IndexError> {
        let settings = self.settings().await?;
        if settings.is_empty() {
            return Ok((Vec::new(), false));
        }
        let store = self.store.clone();
        let mut legs = Vec::new();
        let roots = match super::retrieve(move || store.list()).await {
            Ok(roots) => roots,
            Err(error) => {
                legs.push(SemanticLeg {
                    passages: vec![],
                    embedded: 0,
                    total: 0,
                    unavailable: Some(format!("folder coverage could not be checked: {error}")),
                });
                vec![]
            }
        };
        let mut considered = false;
        for root in roots
            .iter()
            .filter(|root| query.roots.is_empty() || query.roots.contains(&root.id))
        {
            if !settings.iter().any(|setting| setting.root_id == root.id) {
                legs.push(SemanticLeg {
                    passages: vec![],
                    embedded: 0,
                    total: 0,
                    unavailable: Some(format!(
                        "search by meaning is off for {}",
                        root.path.display()
                    )),
                });
            }
        }
        let mut query_cache: Vec<(
            FolderSearchHelper,
            Result<sovra_core::file_index::semantic::EmbeddingVector, IndexError>,
        )> = Vec::new();
        for setting in settings {
            if !self.allowed(&setting.root_id)
                || (!query.roots.is_empty() && !query.roots.contains(&setting.root_id))
            {
                continue;
            }
            considered = true;
            let cached_vector = if let Some((_, result)) = query_cache
                .iter()
                .find(|(helper, _)| *helper == setting.target)
            {
                result.clone()
            } else {
                let result = self.embed_query(&setting, &query.text).await;
                query_cache.push((setting.target.clone(), result.clone()));
                result
            };
            let leg_result = match cached_vector {
                Ok(vector) => self.semantic_leg(&setting, query, vector).await,
                Err(error) => Err(error),
            };
            match leg_result {
                Ok((passages, status)) => legs.push(SemanticLeg {
                    passages,
                    embedded: status.embedded,
                    total: status.total,
                    unavailable: None,
                }),
                Err(error) => legs.push(SemanticLeg {
                    passages: Vec::new(),
                    embedded: 0,
                    total: 0,
                    unavailable: Some(error.to_string()),
                }),
            }
        }
        Ok((legs, considered))
    }

    async fn embed_query(
        self: &Arc<Self>,
        setting: &SemanticSetting,
        text: &str,
    ) -> Result<sovra_core::file_index::semantic::EmbeddingVector, IndexError> {
        let embedder = self.embedder(setting).await?;
        let vectors = embed_with(&setting.target, embedder, vec![text.to_owned()]).await?;
        vectors
            .into_iter()
            .next()
            .ok_or_else(|| IndexError("Missing query embedding.".into()))
    }

    async fn semantic_leg(
        self: &Arc<Self>,
        setting: &SemanticSetting,
        query: &IndexQuery,
        vector: sovra_core::file_index::semantic::EmbeddingVector,
    ) -> Result<(Vec<IndexPassage>, SemanticStatus), IndexError> {
        let service = self.clone();
        let setting = setting.clone();
        let query = query.clone();
        super::retrieve(move || {
            if !service.allowed(&setting.root_id) {
                return Err(IndexError("Semantic search permission changed.".into()));
            }
            let index = capability(service.store.as_ref())?;
            Ok((
                index.nearest(&setting, &query, &vector)?,
                index.status(&setting)?,
            ))
        })
        .await
    }
}

/// Runs local built-in embedding on a blocking worker so Tokio async threads never stall
/// on `WordPiece` tokenization or pooling; remote HTTP embedders run directly on async IO.
async fn embed_with(
    target: &FolderSearchHelper,
    embedder: Arc<dyn TextEmbedder>,
    texts: Vec<String>,
) -> Result<Vec<sovra_core::file_index::semantic::EmbeddingVector>, IndexError> {
    match target {
        FolderSearchHelper::BuiltIn { .. } => {
            let handle = tokio::runtime::Handle::current();
            tokio::task::spawn_blocking(move || handle.block_on(embedder.embed(&texts)))
                .await
                .map_err(|_| IndexError("Embedding worker stopped unexpectedly.".into()))?
        }
        FolderSearchHelper::Service(_) => embedder.embed(&texts).await,
    }
}

/// Sends the statuses only when they differ from what was last sent. A send
/// that did not fit in the queue is forgotten, so the next cycle sends again.
fn tell(
    events: &Sender<Event>,
    told: &mut Option<Vec<SemanticStatus>>,
    statuses: &[SemanticStatus],
) {
    if told.as_deref() == Some(statuses) {
        return;
    }
    let sent = events.try_send(Event::FileIndex(IndexEvent::Semantic(statuses.to_vec())));
    *told = sent.is_ok().then(|| statuses.to_vec());
}

/// One round of embedding work. Returns when to look again: soon while a folder still
/// has passages to prepare or count, and otherwise not before something changed. A
/// failed read counts as "maybe", so it is tried again.
async fn cycle(
    service: Arc<Service>,
    events: &Sender<Event>,
    errors: &mut BTreeMap<u64, String>,
    places: &mut BTreeMap<u64, PendingCursor>,
    told: &mut Option<Vec<SemanticStatus>>,
) -> Next {
    if let Some(helper) = &service.built_in {
        let store = service.store.clone();
        let model = helper.model.clone();
        if super::retrieve(move || capability(store.as_ref())?.initialize_built_in(&model))
            .await
            .is_err()
        {
            return Next::Soon;
        }
    }
    let Ok(settings) = service.settings().await else {
        return Next::Soon;
    };
    let mut local_unfinished = false;
    let mut service_or_error_unfinished = false;
    errors.retain(|id, _| settings.iter().any(|s| s.id == *id));
    places.retain(|id, _| settings.iter().any(|s| s.id == *id));
    let mut statuses = vec![];
    // Publish consent and progress before the first HTTP request so Disable is
    // available even while a cold model is loading on the server.
    for setting in &settings {
        if let Ok(mut status) = status(service.clone(), setting.clone()).await {
            status.message = errors.get(&setting.id).cloned();
            if !service.allowed(&setting.root_id) {
                status.message = Some("Search by meaning is paused until you close Sovra. Choose the helper for it again, or turn it off.".into());
            }
            statuses.push(status);
        }
    }
    tell(events, told, &statuses);
    for setting in settings {
        if !service.allowed(&setting.root_id) {
            continue;
        }
        let is_built_in = matches!(setting.target, FolderSearchHelper::BuiltIn { .. });
        let counting_more = count(service.clone(), setting.clone()).await;
        if counting_more {
            if is_built_in {
                local_unfinished = true;
            } else {
                service_or_error_unfinished = true;
            }
        }
        // A local write can fail briefly while a scan is committing. Retry
        // locally on the next round; never repeat a failed paid-service batch.
        if is_built_in {
            errors.remove(&setting.id);
        }
        let mut had_error = false;
        if let std::collections::btree_map::Entry::Vacant(entry) = errors.entry(setting.id) {
            let result = tokio::time::timeout(
                Duration::from_secs(30),
                prepare(
                    service.clone(),
                    setting.clone(),
                    places.get(&setting.id).cloned(),
                ),
            )
            .await
            .unwrap_or_else(|_| {
                Err(IndexError(
                    "Embedding timed out. Re-enable semantic search to rebuild.".into(),
                ))
            });
            match result {
                // The place moves only once its passages are saved, so a batch
                // that failed is offered again.
                Ok(Some(place)) => {
                    places.insert(setting.id, place);
                }
                Ok(None) => {
                    places.remove(&setting.id);
                }
                Err(error) => {
                    had_error = true;
                    entry.insert(error.to_string());
                }
            }
        }
        if let Ok(mut current) = status(service.clone(), setting.clone()).await {
            current.message = errors.get(&setting.id).cloned();
            // A failed paid request waits for the person; anything else goes on.
            if current.message.is_none() && current.embedded < current.total {
                if is_built_in {
                    local_unfinished = true;
                } else {
                    service_or_error_unfinished = true;
                }
            }
            if let Some(previous) = statuses.iter_mut().find(|s| s.setting.id == setting.id) {
                *previous = current;
            }
            tell(events, told, &statuses);
        } else {
            service_or_error_unfinished = true;
        }
        if places.contains_key(&setting.id) {
            if is_built_in {
                local_unfinished = true;
            } else {
                service_or_error_unfinished = true;
            }
        }
        if had_error || (errors.contains_key(&setting.id) && is_built_in) {
            service_or_error_unfinished = true;
        }
    }
    if service_or_error_unfinished {
        Next::Soon
    } else if local_unfinished {
        Next::LocalSoon
    } else {
        Next::Rest
    }
}

/// Parts of a large folder counted in one round, so that the others get their turn.
const COUNT_PARTS: usize = 8;

/// Counts a folder whose files changed. Returns whether there is more to count.
async fn count(service: Arc<Service>, setting: SemanticSetting) -> bool {
    for _ in 0..COUNT_PARTS {
        let (service, setting) = (service.clone(), setting.clone());
        let part =
            super::retrieve(move || capability(service.store.as_ref())?.recount(&setting)).await;
        // Its status says when a folder cannot be read.
        if !part.unwrap_or(false) {
            return false;
        }
    }
    true
}

async fn status(
    service: Arc<Service>,
    setting: SemanticSetting,
) -> Result<SemanticStatus, IndexError> {
    super::retrieve(move || capability(service.store.as_ref())?.status(&setting)).await
}

/// Local work has no network rate limit. Process a bounded set of small batches
/// per folder before resting, yielding between them so control remains responsive.
/// Service work keeps its previous one-batch cadence and failure policy.
async fn prepare(
    service: Arc<Service>,
    setting: SemanticSetting,
    mut after: Option<PendingCursor>,
) -> Result<Option<PendingCursor>, IndexError> {
    let rounds = match &setting.target {
        FolderSearchHelper::BuiltIn { .. } => 32,
        FolderSearchHelper::Service(_) => 1,
    };
    for _ in 0..rounds {
        after = batch(service.clone(), setting.clone(), after).await?;
        if after.is_none() {
            break;
        }
        tokio::task::yield_now().await;
    }
    Ok(after)
}

/// Embeds the next few passages of one folder. Returns where to look on from
/// next time; nowhere means the folder was read to its end.
async fn batch(
    service: Arc<Service>,
    setting: SemanticSetting,
    after: Option<PendingCursor>,
) -> Result<Option<PendingCursor>, IndexError> {
    let store = service.store.clone();
    let current = setting.clone();
    let (inputs, place) = super::retrieve(move || {
        let index = capability(store.as_ref())?;
        let found = index.pending_after(&current, after.as_ref())?;
        // Past the last file with nothing found: look once from the beginning,
        // for files that changed behind the place the last look had reached.
        if found.0.is_empty() && found.1.is_none() && after.is_some() {
            return index.pending_after(&current, None);
        }
        Ok(found)
    })
    .await?;
    if inputs.is_empty() {
        // With a place: a large folder is looked through in short parts.
        return Ok(place);
    }
    let embedder = service.embedder(&setting).await?;
    // The small local model is calibrated on source wording. Index-added path
    // and section labels can overwhelm a short passage; lexical search still
    // retains that context, and explicitly chosen services keep their contract.
    let texts: Vec<_> = inputs
        .iter()
        .map(|input| match &setting.target {
            FolderSearchHelper::BuiltIn { .. } => {
                sovra_core::file_index::passage_wording(&input.text).to_owned()
            }
            FolderSearchHelper::Service(_) => input.text.clone(),
        })
        .collect();
    let vectors = embed_with(&setting.target, embedder, texts).await?;
    super::retrieve(move || {
        if !service.allowed(&setting.root_id) {
            return Err(IndexError("Semantic indexing was disabled.".into()));
        }
        capability(service.store.as_ref())?.commit(&setting, &inputs, &vectors)
    })
    .await?;
    Ok(place)
}
